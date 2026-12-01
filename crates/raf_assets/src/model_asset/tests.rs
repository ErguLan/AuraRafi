use super::*;

use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("raf-model-{label}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn triangle_bin() -> Vec<u8> {
    let mut bin = Vec::with_capacity(44);
    for value in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&value.to_le_bytes());
    }
    for index in [0u16, 1, 2, 0] {
        bin.extend_from_slice(&index.to_le_bytes());
    }
    assert_eq!(bin.len(), 44);
    bin
}

fn base_document() -> serde_json::Value {
    json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "buffers": [{"byteLength": 44}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 36, "target": 34962},
            {"buffer": 0, "byteOffset": 36, "byteLength": 8, "target": 34963}
        ],
        "accessors": [
            {
                "bufferView": 0,
                "componentType": 5126,
                "count": 3,
                "type": "VEC3",
                "min": [0.0, 0.0, 0.0],
                "max": [1.0, 1.0, 0.0]
            },
            {
                "bufferView": 1,
                "componentType": 5123,
                "count": 3,
                "type": "SCALAR",
                "min": [0],
                "max": [2]
            }
        ],
        "meshes": [{"name": "Triangle", "primitives": [{
            "attributes": {"POSITION": 0},
            "indices": 1,
            "material": 0
        }]}]
    })
}

fn painted_document() -> serde_json::Value {
    let mut document = base_document();
    let object = document.as_object_mut().unwrap();
    object.insert(
        "materials".into(),
        json!([{
            "name": "Painted metal",
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.2, 0.3, 0.4, 0.9],
                "baseColorTexture": {"index": 4},
                "metallicFactor": 0.25,
                "roughnessFactor": 0.75,
                "metallicRoughnessTexture": {"index": 0}
            },
            "normalTexture": {"index": 1, "scale": 0.5},
            "emissiveFactor": [1.0, 0.5, 0.25],
            "emissiveTexture": {"index": 2},
            "occlusionTexture": {"index": 3, "strength": 0.75},
            "alphaMode": "MASK",
            "alphaCutoff": 0.35,
            "doubleSided": true
        }]),
    );
    object.insert(
        "textures".into(),
        json!([
            {"source": 0},
            {"source": 1},
            {"source": 2},
            {"source": 3},
            {"source": 4}
        ]),
    );
    object.insert(
        "images".into(),
        json!([
            {"uri": "data:image/png;base64,AAAA"},
            {"uri": "data:image/png;base64,AAAA"},
            {"uri": "data:image/png;base64,AAAA"},
            {"uri": "data:image/png;base64,AAAA"},
            {"uri": "data:image/png;base64,AAAA"}
        ]),
    );
    document
}

fn glb_bytes(document: &serde_json::Value, bin: &[u8]) -> Vec<u8> {
    let mut json_chunk = serde_json::to_vec(document).expect("serialize gltf json");
    while json_chunk.len() % 4 != 0 {
        json_chunk.push(b' ');
    }
    let mut bin_chunk = bin.to_vec();
    while bin_chunk.len() % 4 != 0 {
        bin_chunk.push(0);
    }
    let total = 12 + 8 + json_chunk.len() + 8 + bin_chunk.len();
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(b"glTF");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(total as u32).to_le_bytes());
    bytes.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    bytes.extend_from_slice(&json_chunk);
    bytes.extend_from_slice(&(bin_chunk.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    bytes.extend_from_slice(&bin_chunk);
    bytes
}

#[test]
fn triangle_strip_winding_is_preserved() {
    assert_eq!(
        strip_to_triangles(&[0, 1, 2, 3, 4]),
        vec![0, 1, 2, 2, 1, 3, 2, 3, 4]
    );
}

#[test]
fn base64_payload_decodes() {
    assert_eq!(base64_decode("AAECAw==").unwrap(), vec![0, 1, 2, 3]);
}

#[test]
fn gltf_material_pbr_channels_are_extracted() {
    let temp = TempDir::new("material");
    let path = temp.path().join("painted.glb");
    fs::write(&path, glb_bytes(&painted_document(), &triangle_bin())).unwrap();

    let model = load_static_model(&path).expect("load painted model");
    assert_eq!(model.materials.len(), 1);
    let material = &model.materials[0];

    assert_eq!(material.name, "Painted metal");
    assert_eq!(material.base_color, [0.2, 0.3, 0.4, 0.9]);
    assert_eq!(material.metallic, 0.25);
    assert_eq!(material.roughness, 0.75);
    assert_eq!(
        material.metallic_roughness_texture.as_deref(),
        Some("embedded:image/0")
    );
    assert_eq!(
        material.base_color_texture.as_deref(),
        Some("embedded:image/4")
    );
    assert_eq!(material.normal_texture.as_deref(), Some("embedded:image/1"));
    assert_eq!(material.normal_scale, 0.5);
    assert_eq!(material.emissive, [1.0, 0.5, 0.25]);
    assert_eq!(
        material.emissive_texture.as_deref(),
        Some("embedded:image/2")
    );
    assert_eq!(
        material.occlusion_texture.as_deref(),
        Some("embedded:image/3")
    );
    assert_eq!(material.occlusion_strength, 0.75);
    assert_eq!(material.alpha_mode, "mask");
    assert_eq!(material.alpha_cutoff, 0.35);
    assert!(material.double_sided);

    let asset = material.to_material_asset("models/lamp");
    assert_eq!(asset.albedo, material.base_color);
    assert_eq!(asset.metallic, material.metallic);
    assert_eq!(asset.roughness, material.roughness);
    assert_eq!(
        asset.metallic_roughness_texture.as_deref(),
        Some("embedded:image/0"),
        "embedded markers are never package-prefixed"
    );
    assert_eq!(asset.normal_scale, material.normal_scale);
    assert_eq!(asset.occlusion_strength, material.occlusion_strength);
    assert_eq!(asset.alpha_mode, MaterialAlphaMode::Mask);
    assert_eq!(asset.alpha_cutoff, material.alpha_cutoff);
    assert!(asset.double_sided);
    asset.validate().expect("extracted material must validate");
}

#[test]
fn model_material_maps_to_portable_material_ref() {
    let imported = ModelMaterial {
        name: "Wood".to_string(),
        base_color: [0.4, 0.3, 0.2, 1.0],
        alpha_mode: "blend".to_string(),
        alpha_cutoff: 0.3,
        double_sided: true,
        base_color_texture: Some("textures/wood/base.png".to_string()),
        metallic: 0.1,
        roughness: 0.8,
        metallic_roughness_texture: Some("textures/wood/mr.png".to_string()),
        normal_texture: Some("textures/wood/normal.png".to_string()),
        normal_scale: 1.5,
        emissive: [0.0, 0.1, 0.0],
        emissive_texture: None,
        occlusion_texture: Some("textures/wood/ao.png".to_string()),
        occlusion_strength: 0.6,
    };

    let reference = imported.to_material_ref("models/tree");
    assert!(reference.path.is_none(), "imported materials are inline");
    reference.validate().expect("mapped material must validate");

    let asset = reference.material();
    assert_eq!(asset.name, "Wood");
    assert_eq!(
        asset.base_color_texture.as_deref(),
        Some("models/tree/textures/wood/base.png")
    );
    assert_eq!(
        asset.metallic_roughness_texture.as_deref(),
        Some("models/tree/textures/wood/mr.png")
    );
    assert_eq!(
        asset.normal_texture.as_deref(),
        Some("models/tree/textures/wood/normal.png")
    );
    assert_eq!(
        asset.occlusion_texture.as_deref(),
        Some("models/tree/textures/wood/ao.png")
    );
    assert_eq!(asset.alpha_mode, MaterialAlphaMode::Blend);

    let mut prefixed = imported.clone();
    prefixed.prefix_texture_references("models/tree");
    assert_eq!(
        prefixed.base_color_texture.as_deref(),
        Some("models/tree/textures/wood/base.png")
    );

    let direct = imported.to_material_asset("");
    assert_eq!(
        direct.base_color_texture.as_deref(),
        Some("textures/wood/base.png")
    );
}
