//! Bake orchestration: soup -> BVH -> atlas -> PNG pages -> probes -> bakeset.
//!
//! All compute finishes before the manifest is written. Pages and the probe
//! file are written first; the `.raflight.ron` document is the final commit
//! marker. A validation failure never writes output.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::atlas::{plan_atlas, rasterize, ChartMode};
use super::bakeset::{
    save_bakeset, BakeSetDocument, BakedChartEntry, BakedNodeEntry, ChartProjection,
    ProbeFileReference, RadianceEncoding, RadiancePage, VisibilityPage, BAKE_SET_VERSION,
};
use super::bvh::Bvh;
use super::encode::{encode_png_gray, encode_png_rgba};
use super::probe::{bake_probes, save_probe_grid, ProbeGrid};
use super::scene_soup::{build_soup, SoupBuildOptions};
use super::{
    BakeBudgets, BakeControl, BakeError, BakePhase, BakeRegion, BakeSettings, VisibilityEncoding,
};
use crate::asset_paths;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakeConfig {
    pub scene_name: String,
    pub region: Option<BakeRegion>,
    pub settings: BakeSettings,
    pub budgets: BakeBudgets,
}

impl Default for BakeConfig {
    fn default() -> Self {
        Self {
            scene_name: "scene".to_string(),
            region: None,
            settings: BakeSettings::default(),
            budgets: BakeBudgets::default(),
        }
    }
}

impl BakeConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.scene_name.is_empty()
            || self.scene_name.len() > 256
            || !self
                .scene_name
                .bytes()
                .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        {
            return Err("scene_name must be 1..=256 printable ASCII bytes.".to_string());
        }
        self.settings.validate()?;
        self.budgets.validate()?;
        if let Some(region) = self.region {
            region.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct BakeReport {
    pub input_hash: String,
    pub bakeset_path: String,
    pub probe_path: String,
    pub radiance_pages: Vec<String>,
    pub visibility_pages: Vec<String>,
    pub nodes: usize,
    pub pages: u32,
    pub texels: u64,
    pub rays: u64,
    pub probes: u64,
    pub triangles: usize,
    pub lights: usize,
    pub bounds: BakeRegion,
    pub document: BakeSetDocument,
}

/// Run a complete deterministic CPU bake and write it below `assets_root`.
///
/// `prefix` is project-relative to the assets root, for example
/// `lightmaps/level_01`; the writer appends `_radiance_pN.png`,
/// `_visibility_pN.png`, `.rafprobe` and `.raflight.ron`.
pub fn bake_scene(
    scene: &raf_core::scene::SceneGraph,
    asset_root: Option<&Path>,
    assets_root: &Path,
    prefix: &str,
    config: &BakeConfig,
    control: &BakeControl,
) -> Result<BakeReport, BakeError> {
    config.validate().map_err(BakeError::invalid)?;
    let prefix = asset_paths::normalize_reference(prefix)
        .map_err(|error| BakeError::invalid(format!("Invalid bake output prefix: {error}")))?;
    if prefix.len() > 200 {
        return Err(BakeError::invalid(
            "Bake output prefix must be at most 200 bytes.",
        ));
    }
    control.check()?;

    let soup = build_soup(
        scene,
        &SoupBuildOptions {
            asset_root,
            region: config.region,
            budgets: &config.budgets,
            control,
        },
    )?;
    control.check()?;
    let input_hash = soup.input_hash(&config.settings, config.region);
    let bvh = Bvh::build(&soup, control)?;
    control.check()?;
    let plan = plan_atlas(&soup, &config.settings, &config.budgets, control)?;
    control.check()?;
    let pages = rasterize(&soup, &plan, &config.settings, &bvh, &config.budgets, control)?;
    control.check()?;

    let page_total = pages.len();
    let mut encoded_pages: Vec<(String, Vec<u8>)> = Vec::with_capacity(page_total * 2);
    let mut radiance_paths = Vec::with_capacity(page_total);
    let mut visibility_paths = Vec::with_capacity(page_total);
    for (index, page) in pages.into_iter().enumerate() {
        control.check()?;
        let radiance_path = format!("{prefix}_radiance_p{index}.png");
        let visibility_path = format!("{prefix}_visibility_p{index}.png");
        let rgba = page.radiance_rgba8(config.settings.rgbm_range);
        let radiance_png = encode_png_rgba(page.width, page.height, &rgba)?;
        let visibility = page.visibility_bytes(&config.settings);
        let visibility_png = match config.settings.visibility.encoding {
            VisibilityEncoding::R8 => {
                encode_png_gray(page.width, page.height, &visibility)?
            }
            VisibilityEncoding::Rgba8 => {
                encode_png_rgba(page.width, page.height, &visibility)?
            }
        };
        encoded_pages.push((radiance_path.clone(), radiance_png));
        encoded_pages.push((visibility_path.clone(), visibility_png));
        radiance_paths.push(radiance_path);
        visibility_paths.push(visibility_path);
        control.report(
            BakePhase::Encoding,
            index as u64 + 1,
            page_total as u64,
        );
    }
    control.check()?;

    let probe_path = format!("{prefix}.rafprobe");
    let grid = bake_probes(
        &soup,
        &bvh,
        &config.settings,
        &config.budgets,
        control,
    )?;
    control.check()?;
    let bakeset_path = format!("{prefix}.raflight.ron");

    let bounds = match config.region {
        Some(region) => region,
        None => {
            let (min, max) = soup.bounds.ok_or_else(|| {
                BakeError::invalid("Bake produced no scene bounds.")
            })?;
            BakeRegion::new(min.to_array(), max.to_array())
        }
    };
    let mut document = build_document(
        config,
        &soup,
        &plan,
        &radiance_paths,
        &visibility_paths,
        &probe_path,
        &grid,
        &bounds,
        &input_hash,
    );

    let probe_rays = (grid.records.len() as u64).saturating_mul(
        u64::from(config.settings.rays) + 3 * u64::from(config.settings.bounce_rays)
            + soup.lights.len() as u64 + 3,
    );
    let mut reflection_rays = 0;
    if config.settings.bounce_rays > 0
        && probe_rays.saturating_add(super::reflection::RAYS) <= config.budgets.max_probe_rays
        && (grid.records.len() as u64 * 64 + 128 * 1024) <= config.budgets.max_memory_bytes
    {
        document.probes.reflection = super::reflection::capture(&grid, &bounds, &soup, &bvh, control)?;
        if !document.probes.reflection.is_empty() {
            reflection_rays = super::reflection::RAYS;
        }
    }
    // Validate the complete manifest before touching the output directory.
    document.validate().map_err(BakeError::invalid)?;
    let write_total = encoded_pages.len() as u64 + 2;
    control.report(BakePhase::Writing, 0, write_total);
    for (index, (path, bytes)) in encoded_pages.iter().enumerate() {
        control.check()?;
        let target = asset_paths::join_normalized(assets_root, path);
        asset_paths::write_atomic(&target, bytes)
            .map_err(|error| BakeError::io(format!("Cannot write atlas page '{path}': {error}")))?;
        control.report(
            BakePhase::Writing,
            index as u64 + 1,
            encoded_pages.len() as u64 + 2,
        );
    }
    save_probe_grid(assets_root, &probe_path, &grid)?;
    control.report(
        BakePhase::Writing,
        encoded_pages.len() as u64 + 1,
        encoded_pages.len() as u64 + 2,
    );
    let saved_reference = save_bakeset(assets_root, &bakeset_path, &document)?;
    document
        .validate_files_exist(assets_root)
        .map_err(BakeError::io)?;
    control.report(
        BakePhase::Writing,
        encoded_pages.len() as u64 + 2,
        encoded_pages.len() as u64 + 2,
    );

    let sky_rays = plan
        .covered_texels
        .saturating_mul(u64::from(config.settings.sky_rays) + 2 * u64::from(config.settings.bounce_rays));
    Ok(BakeReport {
        input_hash,
        bakeset_path: saved_reference,
        probe_path,
        radiance_pages: radiance_paths,
        visibility_pages: visibility_paths,
        nodes: plan.nodes.len(),
        pages: plan.page_count,
        texels: plan.allocated_texels,
        rays: sky_rays.saturating_add(probe_rays).saturating_add(reflection_rays),
        probes: grid.records.len() as u64,
        triangles: soup.triangles.len(),
        lights: soup.lights.len(),
        bounds,
        document,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_document(
    config: &BakeConfig,
    soup: &super::scene_soup::SceneSoup,
    plan: &super::atlas::AtlasPlan,
    radiance_paths: &[String],
    visibility_paths: &[String],
    probe_path: &str,
    grid: &ProbeGrid,
    bounds: &BakeRegion,
    input_hash: &str,
) -> BakeSetDocument {
    let page_size = plan.page_size;
    let radiance_pages = radiance_paths
        .iter()
        .map(|path| RadiancePage {
            path: path.clone(),
            width: page_size,
            height: page_size,
            encoding: RadianceEncoding::Rgbm8,
            range: config.settings.rgbm_range,
        })
        .collect();
    let visibility_pages = visibility_paths
        .iter()
        .map(|path| VisibilityPage {
            path: path.clone(),
            width: page_size,
            height: page_size,
            encoding: config.settings.visibility.encoding,
            channel: config.settings.visibility.channel,
        })
        .collect();
    let nodes = plan
        .nodes
        .iter()
        .filter_map(|placement| {
            let node = soup.nodes.get(placement.node)?;
            let inverse = 1.0 / page_size as f32;
            let [x, y, width, height] = placement.rect;
            Some(BakedNodeEntry {
                uuid: node.uuid,
                mesh_hash: node.mesh_hash.clone(),
                material_hash: node.material_hash.clone(),
                page: placement.page,
                uv_rect: [
                    x as f32 * inverse,
                    y as f32 * inverse,
                    (x + width) as f32 * inverse,
                    (y + height) as f32 * inverse,
                ],
            })
        })
        .collect();
    // The table records every chart the bake generated. Runtime consumers may
    // only sample a node with exactly one `Uv` chart; per-triangle planar
    // charts need a per-vertex chart index the command stream does not carry,
    // so those nodes use the probe fallback instead of guessing a mapping.
    let charts = plan
        .nodes
        .iter()
        .flat_map(|placement| {
            let node = soup.nodes.get(placement.node)?;
            let inverse = 1.0 / page_size as f32;
            Some(
                placement
                    .charts
                    .iter()
                    .map(|chart| {
                        let [x, y, width, height] = chart.rect;
                        let (projection, triangle_start, triangle_count) = match chart.mode {
                            ChartMode::Uv => (
                                ChartProjection::Uv,
                                0,
                                u32::try_from(node.triangle_count).unwrap_or(u32::MAX),
                            ),
                            ChartMode::Triangle { triangle } => {
                                let local = triangle.saturating_sub(node.triangle_start);
                                (ChartProjection::Triangle, local as u32, 1)
                            }
                        };
                        BakedChartEntry {
                            uuid: node.uuid,
                            page: placement.page,
                            uv_rect: [
                                x as f32 * inverse,
                                y as f32 * inverse,
                                (x + width) as f32 * inverse,
                                (y + height) as f32 * inverse,
                            ],
                            uv_origin: chart.uv_origin.to_array(),
                            uv_size: chart.uv_size.to_array(),
                            triangle_start,
                            triangle_count,
                            projection,
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .flatten()
        .collect();
    BakeSetDocument {
        version: BAKE_SET_VERSION,
        scene: config.scene_name.clone(),
        region: *bounds,
        input_hash: input_hash.to_string(),
        settings: config.settings.clone(),
        radiance_pages,
        visibility_pages,
        nodes,
        charts,
        probes: ProbeFileReference {
            reflection: Vec::new(),
            path: probe_path.to_string(),
            spacing: grid.spacing,
            dims: grid.dims,
            origin: grid.origin,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::{BakeErrorKind, VisibilityEncoding};
    use raf_core::scene::{Primitive, SceneLight};

    fn temp_root() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("raf-light-bake-test-{}", uuid::Uuid::new_v4()))
    }

    fn test_scene() -> raf_core::scene::SceneGraph {
        let mut scene = raf_core::scene::SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = glam::Vec3::new(8.0, 1.0, 8.0);
        let cube = scene.add_child_with_primitive(floor, "Cube", Primitive::Cube);
        scene.get_mut(cube).unwrap().position = glam::Vec3::new(0.0, 0.5, 0.0);
        let lamp = scene.add_root("Lamp");
        {
            let node = scene.get_mut(lamp).unwrap();
            node.position = glam::Vec3::new(0.0, 3.0, 0.0);
            node.light = Some(SceneLight {
                baked: true,
                intensity: 4.0,
                range: 10.0,
                ..SceneLight::default()
            });
        }
        scene
    }

    fn test_config() -> BakeConfig {
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 128;
        settings.texels_per_meter = 6.0;
        settings.sky_rays = 4;
        settings.rays = 4;
        settings.seam_dilation = 2;
        settings.probe_spacing = 1.0;
        settings.visibility.encoding = VisibilityEncoding::Rgba8;
        BakeConfig {
            scene_name: "test".to_string(),
            region: None,
            settings,
            budgets: BakeBudgets::default(),
        }
    }

    #[test]
    fn deterministic_small_scene_bake_is_byte_identical() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        let scene = test_scene();
        let config = test_config();
        let control = BakeControl::new();
        let first = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/deterministic",
            &config,
            &control,
        )
        .expect("first bake");
        let mut first_files = Vec::new();
        for path in first
            .radiance_pages
            .iter()
            .chain(&first.visibility_pages)
            .chain(std::iter::once(&first.probe_path))
            .chain(std::iter::once(&first.bakeset_path))
        {
            first_files.push((path.clone(), std::fs::read(root.join(path)).unwrap()));
        }
        let second = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/deterministic",
            &config,
            &control,
        )
        .expect("second bake");
        assert_eq!(first.input_hash, second.input_hash);
        assert_eq!(first.bakeset_path, second.bakeset_path);
        for (path, bytes) in first_files {
            assert_eq!(
                bytes,
                std::fs::read(root.join(&path)).unwrap(),
                "non-deterministic output at {path}"
            );
        }
        let (document, _) = crate::lighting::load_bakeset(&root, &first.bakeset_path).unwrap();
        assert_eq!(document.nodes.len(), first.nodes);
        document.validate_files_exist(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_scene_returns_a_diagnostic_and_writes_nothing() {
        let root = temp_root();
        let scene = raf_core::scene::SceneGraph::new();
        let error = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/empty",
            &test_config(),
            &BakeControl::new(),
        )
        .expect_err("empty scene");
        assert_eq!(error.kind, BakeErrorKind::InvalidInput);
        assert!(!root.join("lightmaps/empty.raflight.ron").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scene_without_lights_still_bakes_and_stores_zero_radiance() {
        let root = temp_root();
        let mut scene = raf_core::scene::SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = glam::Vec3::new(3.0, 1.0, 3.0);
        let mut config = test_config();
        config.settings.sky_rays = 0;
        config.settings.rays = 0;
        let report = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/nolights",
            &config,
            &BakeControl::new(),
        )
        .expect("bake without lights");
        assert_eq!(report.lights, 0);
        // Probe validity still traces three point-in-solid rays per probe even
        // when the hemisphere ray counts are zero.
        assert_eq!(report.rays, report.probes * 3);
        let image = image::open(root.join(&report.radiance_pages[0]))
            .unwrap()
            .to_rgba8();
        for pixel in image.pixels() {
            assert_eq!(pixel[3], 0, "zero RGBM multiplier expected");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancellation_and_budget_rejection_leave_no_manifest() {
        let root = temp_root();
        let scene = test_scene();
        let control = BakeControl::new();
        control.cancel();
        let error = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/cancelled",
            &test_config(),
            &control,
        )
        .expect_err("cancelled");
        assert_eq!(error.kind, BakeErrorKind::Cancelled);
        assert!(!root.join("lightmaps/cancelled.raflight.ron").exists());

        let mut config = test_config();
        config.budgets.max_texels = 64;
        let error = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/budget",
            &config,
            &BakeControl::new(),
        )
        .expect_err("budget");
        assert_eq!(error.kind, BakeErrorKind::BudgetExceeded);
        assert!(!root.join("lightmaps/budget.raflight.ron").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_mesh_asset_is_a_diagnostic_without_output() {
        let root = temp_root();
        let mut scene = raf_core::scene::SceneGraph::new();
        let node = scene.add_root("Imported");
        scene.get_mut(node).unwrap().mesh_asset =
            Some(raf_core::scene::MeshAssetRef::new("models/missing.glb"));
        let error = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/missing",
            &test_config(),
            &BakeControl::new(),
        )
        .expect_err("missing mesh asset");
        assert_eq!(error.kind, BakeErrorKind::InvalidInput);
        assert!(error.into_message().contains("assets root"));
        assert!(!root.join("lightmaps/missing.raflight.ron").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn editor_mesh_nodes_are_baked_without_uvs() {
        let root = temp_root();
        let mut scene = raf_core::scene::SceneGraph::new();
        let node = scene.add_root("Editable");
        let mesh = raf_core::scene::EditableMeshData::box_mesh(
            glam::Vec3::splat(-0.5),
            glam::Vec3::splat(0.5),
        )
        .unwrap();
        scene.get_mut(node).unwrap().editable_mesh = Some(mesh);
        let mut config = test_config();
        config.settings.rays = 0;
        let report = bake_scene(
            &scene,
            None,
            &root,
            "lightmaps/editable",
            &config,
            &BakeControl::new(),
        )
        .expect("editable bake");
        assert!(report.nodes >= 1);
        assert!(root.join(&report.bakeset_path).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

}
