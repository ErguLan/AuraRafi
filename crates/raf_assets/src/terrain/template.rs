//! Terrain bootstrap for new projects.
//!
//! A new Game project gets one protected Terrain Root and one empty default
//! region. The region owns no pages until the first sculpt, paint or bake, so
//! creating a project stays cheap while the terrain authoring workflow is
//! available from the first frame.

use std::path::{Path, PathBuf};

use raf_core::project::{Project, ProjectType};
use raf_core::scene::SceneGraph;
use raf_core::session::ProjectSessionRegistry;
use raf_core::terrain::{TerrainAssetRef, TerrainComponent, TerrainRegionComponent};
use uuid::Uuid;

use crate::terrain::TerrainManifest;

/// Project-relative path used by the default terrain template.
pub const DEFAULT_TERRAIN_REFERENCE: &str = "terrain/terrain.rterrain";
/// Hierarchy name for the protected terrain root.
pub const DEFAULT_TERRAIN_ROOT_NAME: &str = "Terrain";
/// Hierarchy name for the initial empty region.
pub const DEFAULT_TERRAIN_REGION_NAME: &str = "Terrain Region";

/// Information about a terrain root created for a project.
#[derive(Debug, Clone)]
pub struct SeededTerrain {
    pub reference: String,
    pub path: PathBuf,
    pub root_uuid: Uuid,
    pub region_uuid: Uuid,
}

/// Add the default terrain root and region to a newly created Game project.
///
/// Returns Ok(None) for non-Game projects or when the active scene already
/// has a terrain root. The scene is saved only when a root was added.
pub fn seed_project_terrain(project: &Project) -> Result<Option<SeededTerrain>, String> {
    if project.project_type != ProjectType::Game {
        return Ok(None);
    }
    let sessions = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let session = sessions
        .active()
        .ok_or_else(|| format!("project '{}' has no active session", project.path.display()))?;
    let scene_path = session.path(&project.path, &session.scene_file);
    let mut scene = if scene_path.is_file() {
        SceneGraph::load_ron_checked(&scene_path)
            .map_err(|error| format!("cannot load scene '{}': {error}", scene_path.display()))?
    } else {
        SceneGraph::new()
    };
    if scene_has_terrain(&scene) {
        return Ok(None);
    }
    let seeded = seed_scene(&project.path, &mut scene)?;
    scene
        .save_ron(&scene_path)
        .map_err(|error| format!("cannot save scene '{}': {error}", scene_path.display()))?;
    Ok(Some(seeded))
}

/// Whether a scene already contains a Terrain Root or terrain component.
pub fn scene_has_terrain(scene: &SceneGraph) -> bool {
    scene
        .iter()
        .any(|(_, node)| node.terrain_root || node.terrain.is_some())
}

/// Write the default terrain asset and add its root/region nodes to a scene.
///
/// This is intentionally scene-only: callers decide when to persist the graph.
pub fn seed_scene(project_root: &Path, scene: &mut SceneGraph) -> Result<SeededTerrain, String> {
    let asset_path = project_root.join("assets").join(DEFAULT_TERRAIN_REFERENCE);
    if let Some(parent) = asset_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "cannot create terrain asset directory '{}': {error}",
                parent.display()
            )
        })?;
    }

    let mut manifest = TerrainManifest::default();
    manifest.name = DEFAULT_TERRAIN_ROOT_NAME.to_string();
    manifest.region_model = true;
    manifest.procedural_surface = false;
    manifest.layers = super::surface_palette::starter_layers();
    let region_uuid = manifest.ensure_default_region(DEFAULT_TERRAIN_REGION_NAME);
    // The manifest owns local coordinates from 0..size. Center the node so the
    // default editor camera at the origin looks into the terrain instead of
    // standing on its near corner.
    let center = -manifest.size_m * 0.5;
    manifest
        .validate()
        .map_err(|error| format!("invalid default terrain manifest: {error}"))?;
    super::surface_palette::install_starter_surfaces(project_root)?;
    manifest.save_json(&asset_path).map_err(|error| {
        format!(
            "cannot write terrain asset '{}': {error}",
            asset_path.display()
        )
    })?;

    let region = manifest
        .region(region_uuid)
        .cloned()
        .ok_or_else(|| "default terrain region was not created".to_string())?;

    let root_id = scene.add_root(DEFAULT_TERRAIN_ROOT_NAME);
    let root_uuid = {
        let root = scene
            .get_mut(root_id)
            .ok_or_else(|| "cannot create Terrain Root node".to_string())?;
        root.is_folder = true;
        root.locked = true;
        root.terrain_root = true;
        root.terrain = Some(TerrainComponent::new(TerrainAssetRef::new(
            DEFAULT_TERRAIN_REFERENCE,
        )));
        root.source_asset = Some(DEFAULT_TERRAIN_REFERENCE.to_string());
        root.semantic_role = Some("terrain.root".to_string());
        root.position = glam::Vec3::new(center, 0.0, center);
        root.uuid
    };

    let region_id = scene.add_child(root_id, &region.name);
    let region_node = scene
        .get_mut(region_id)
        .ok_or_else(|| "cannot create Terrain Region node".to_string())?;
    region_node.uuid = region.uuid;
    region_node.is_folder = true;
    region_node.visible = region.visible;
    region_node.locked = region.locked;
    region_node.terrain_region = Some(TerrainRegionComponent::new(root_uuid, region.uuid));
    region_node.semantic_role = Some("terrain.region".to_string());

    Ok(SeededTerrain {
        reference: DEFAULT_TERRAIN_REFERENCE.to_string(),
        path: asset_path,
        root_uuid,
        region_uuid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_scene_adds_root_and_empty_region() {
        let root = std::env::temp_dir().join(format!("raf-terrain-seed-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut scene = SceneGraph::new();
        let seeded = seed_scene(&root, &mut scene).expect("seed terrain");
        assert_eq!(scene.len(), 2);
        assert!(seeded.path.is_file());
        let manifest = TerrainManifest::load_json(&seeded.path).expect("load manifest");
        assert_eq!(manifest.regions.len(), 1);
        assert!(manifest.regions[0].pages.is_empty());
        assert_eq!(manifest.regions[0].uuid, seeded.region_uuid);
        assert_eq!(manifest.layers.len(), 3);
        for layer in &manifest.layers {
            let material =
                crate::material_document::load_material_document(&root, &layer.material).unwrap();
            let texture = material.asset.base_color_texture.unwrap();
            assert!(root.join("assets").join(texture).is_file());
        }
        let (_, root_node) = scene
            .iter()
            .find(|(_, node)| node.terrain_root)
            .expect("root");
        assert!(root_node.locked);
        assert_eq!(root_node.name, DEFAULT_TERRAIN_ROOT_NAME);
        assert_eq!(root_node.position, glam::Vec3::new(-256.0, 0.0, -256.0));
        let (_, region_node) = scene
            .iter()
            .find(|(_, node)| node.terrain_region.is_some())
            .expect("region");
        assert_eq!(region_node.uuid, seeded.region_uuid);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn seed_is_idempotent_for_scene_with_terrain() {
        let root = std::env::temp_dir().join(format!("raf-terrain-seed-idem-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut scene = SceneGraph::new();
        seed_scene(&root, &mut scene).expect("seed terrain");
        assert!(scene_has_terrain(&scene));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn new_game_project_gets_a_terrain_root_on_disk() {
        let parent = std::env::temp_dir().join(format!("raf-terrain-project-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&parent).unwrap();
        let project = Project::create("TerrainSeed", ProjectType::Game, &parent).expect("project");
        let seeded = seed_project_terrain(&project)
            .expect("seed project")
            .expect("game projects get terrain");
        assert!(seeded.path.is_file());
        let sessions = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
        let session = sessions.active().expect("active session");
        let scene_path = session.path(&project.path, &session.scene_file);
        let scene = SceneGraph::load_ron_checked(&scene_path).expect("saved scene");
        assert!(scene.iter().any(|(_, node)| node.terrain_root));
        assert_eq!(
            scene
                .iter()
                .filter(|(_, node)| node.terrain_region.is_some())
                .count(),
            1
        );
        assert!(seed_project_terrain(&project)
            .expect("second seed")
            .is_none());
        std::fs::remove_dir_all(&parent).ok();
    }
}
