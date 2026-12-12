//! Portable starter materials for an unpainted terrain.

use std::path::Path;

use raf_core::scene::MaterialAsset;
use raf_core::terrain::TerrainLayerDef;

use crate::material_document::{
    create_material_document, load_material_document, MaterialDocument,
};

const DIRECTORY: &str = "terrain-surface-v1";

struct Surface {
    id: &'static str,
    color: [u8; 4],
    tile_meters: f32,
    roughness: f32,
    texture: &'static [u8],
}

const SURFACES: [Surface; 3] = [
    Surface {
        id: "grass",
        color: [66, 88, 34, 255],
        tile_meters: 2.5,
        roughness: 0.9,
        texture: include_bytes!("textures/grass.jpg"),
    },
    Surface {
        id: "earth",
        color: [105, 76, 52, 255],
        tile_meters: 3.0,
        roughness: 0.95,
        texture: include_bytes!("textures/earth.jpg"),
    },
    Surface {
        id: "stone",
        color: [116, 112, 104, 255],
        tile_meters: 4.0,
        roughness: 0.85,
        texture: include_bytes!("textures/stone.jpg"),
    },
];

pub fn starter_layer_translation_key(material: &str) -> Option<&'static str> {
    match material.strip_prefix(DIRECTORY)?.strip_prefix('/')? {
        "grass.rafmat" => Some("terrain.paint.starter.grass"),
        "earth.rafmat" => Some("terrain.paint.starter.earth"),
        "stone.rafmat" => Some("terrain.paint.starter.stone"),
        _ => None,
    }
}

pub fn starter_layers() -> Vec<TerrainLayerDef> {
    SURFACES
        .iter()
        .map(|surface| TerrainLayerDef {
            material: format!("{DIRECTORY}/{}.rafmat", surface.id),
            tiling: surface.tile_meters,
            preview_color: surface.color,
            ..TerrainLayerDef::default()
        })
        .collect()
}

/// Install assets before publishing references. Retrying reuses already installed
/// assets, and existing material documents are never overwritten.
pub fn install_starter_surfaces(project_root: &Path) -> Result<(), String> {
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|error| error.to_string())?;
    let assets = assets.canonicalize().map_err(|error| error.to_string())?;
    if !assets.starts_with(&root) {
        return Err("Terrain materials must stay inside the project.".into());
    }
    let directory = assets.join(DIRECTORY);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let directory = directory
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !directory.starts_with(&assets) {
        return Err("Terrain materials must stay inside the assets directory.".into());
    }

    for surface in &SURFACES {
        let texture_name = format!("{}.jpg", surface.id);
        let texture_path = directory.join(&texture_name);
        match std::fs::symlink_metadata(&texture_path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(format!("Invalid starter texture: {texture_name}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                raf_core::project_store::write_atomic(&texture_path, surface.texture)?;
            }
            Err(error) => return Err(error.to_string()),
        }
        let reference = format!("{DIRECTORY}/{}.rafmat", surface.id);
        let material_path = directory.join(format!("{}.rafmat", surface.id));
        match std::fs::symlink_metadata(&material_path) {
            Ok(metadata) if metadata.is_file() => {
                load_material_document(&root, &reference)?;
            }
            Ok(_) => return Err(format!("Invalid starter material: {reference}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let asset = MaterialAsset {
                    albedo: [1.0; 4],
                    base_color_texture: Some(format!("{DIRECTORY}/{texture_name}")),
                    roughness: surface.roughness,
                    ..MaterialAsset::new(surface.id)
                };
                create_material_document(&root, &reference, &MaterialDocument::new(asset))?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}
