use super::*;

use crate::scene::graph::NodeColor;
use crate::scene::SceneNode;

fn fully_populated() -> MaterialAsset {
    MaterialAsset {
        name: "Painted metal".to_string(),
        albedo: [0.2, 0.3, 0.4, 0.9],
        base_color_texture: Some("textures/painted/base.png".to_string()),
        metallic: 0.25,
        roughness: 0.75,
        reflectance: 0.2,
        emissive_strength: 4.0,
        metallic_roughness_texture: Some("textures/painted/mr.png".to_string()),
        normal_texture: Some("textures/painted/normal.png".to_string()),
        normal_scale: 0.5,
        emissive: [1.0, 0.5, 0.25],
        emissive_texture: Some("textures/painted/emissive.png".to_string()),
        occlusion_texture: Some("textures/painted/ao.png".to_string()),
        occlusion_strength: 0.75,
        alpha_mode: MaterialAlphaMode::Mask,
        alpha_cutoff: 0.35,
        double_sided: true,
        texture_tiling: [2.0, 0.5],
        billboard_mode: Default::default(),
        highlight: Default::default(),
        content_hash: Some("0a1b2c3d".to_string()),
    }
}

#[test]
fn defaults_are_valid_and_match_the_documented_contract() {
    let material = MaterialAsset::default();
    assert_eq!(material.name, "Material");
    assert_eq!(material.albedo, [0.8, 0.8, 0.8, 1.0]);
    assert_eq!(material.metallic, 0.0);
    assert_eq!(material.roughness, 0.5);
    assert_eq!(material.normal_scale, 1.0);
    assert_eq!(material.emissive, [0.0, 0.0, 0.0]);
    assert_eq!(material.occlusion_strength, 1.0);
    assert_eq!(material.alpha_mode, MaterialAlphaMode::Opaque);
    assert_eq!(material.alpha_cutoff, 0.5);
    assert!(!material.double_sided);
    assert_eq!(material.texture_tiling, [1.0, 1.0]);
    assert!(material.texture_references().next().is_none());
    material.validate().expect("default material must validate");
}

#[test]
fn ron_roundtrip_preserves_every_material_field() {
    let material = fully_populated();
    material.validate().expect("fixture must validate");

    let encoded = ron::to_string(&material).expect("serialize material");
    let decoded: MaterialAsset = ron::from_str(&encoded).expect("deserialize material");
    assert_eq!(decoded, material);
    decoded.validate().expect("roundtrip must validate");
}

#[test]
fn unknown_fields_fall_back_to_defaults() {
    let decoded: MaterialAsset = ron::from_str("(name: \"Legacy\")").expect("partial material");
    assert_eq!(decoded.name, "Legacy");
    assert_eq!(decoded.albedo, MaterialAsset::default().albedo);
    assert_eq!(decoded.alpha_mode, MaterialAlphaMode::Opaque);
}

#[test]
fn alpha_mode_accepts_ron_and_gltf_spellings() {
    for (label, expected) in [
        ("opaque", MaterialAlphaMode::Opaque),
        ("Opaque", MaterialAlphaMode::Opaque),
        ("OPAQUE", MaterialAlphaMode::Opaque),
        ("mask", MaterialAlphaMode::Mask),
        ("MASK", MaterialAlphaMode::Mask),
        ("blend", MaterialAlphaMode::Blend),
        ("BLEND", MaterialAlphaMode::Blend),
    ] {
        let decoded: MaterialAlphaMode = ron::from_str(label).expect("alpha mode alias");
        assert_eq!(decoded, expected, "{label}");
        assert_eq!(
            MaterialAlphaMode::from_gltf_label(expected.gltf_label()),
            expected
        );
    }
}

#[test]
fn validation_rejects_non_finite_and_out_of_range_values() {
    let mut material = MaterialAsset::default();
    material.metallic = f32::NAN;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.roughness = 1.5;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.albedo[3] = -0.1;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.emissive[1] = 2.0;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.normal_scale = MAX_MATERIAL_NORMAL_SCALE + 1.0;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.alpha_cutoff = f32::INFINITY;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.occlusion_strength = -0.5;
    assert!(material.validate().is_err());

    let mut material = MaterialAsset::default();
    material.texture_tiling = [0.0, 1.0];
    assert!(material.validate().is_err());
}

#[test]
fn validation_confines_texture_references_and_honors_the_budget() {
    for invalid in [
        "",
        "../escape.png",
        "textures/../../escape.png",
        "/absolute.png",
        "C:/absolute.png",
        "textures\\windows.png",
        "textures//empty.png",
        "embedded:image/not-a-number",
        "embedded:buffer/0",
    ] {
        let mut material = MaterialAsset::default();
        material.base_color_texture = Some(invalid.to_string());
        assert!(material.validate().is_err(), "{invalid} must be rejected");
    }

    let mut material = MaterialAsset::default();
    material.occlusion_texture = Some("embedded:image/12".to_string());
    material
        .validate()
        .expect("embedded markers are portable metadata");

    let mut material = fully_populated();
    material.normal_texture = Some("textures/painted/normal-2.png".to_string());
    assert!(
        material.validate().is_ok(),
        "five slots fit the documented budget"
    );

    let mut material = MaterialAsset::default();
    material.content_hash = Some(String::new());
    assert!(material.validate().is_err());
    material.content_hash = Some("hash with spaces".to_string());
    assert!(material.validate().is_err());
}

#[test]
fn material_ref_roundtrip_and_document_path_rules() {
    let inline = MaterialRef::inline(fully_populated());
    let encoded = ron::to_string(&inline).expect("serialize inline material ref");
    let decoded: MaterialRef = ron::from_str(&encoded).expect("deserialize inline material ref");
    assert_eq!(decoded, inline);
    assert!(inline.path.is_none());
    inline
        .validate()
        .expect("inline material ref must validate");

    let shared = MaterialRef::at_path("assets/materials/painted.rafmat");
    assert_eq!(
        shared.path.as_deref(),
        Some("materials/painted.rafmat"),
        "asset prefix is normalized away"
    );
    shared
        .validate()
        .expect("shared material ref must validate");

    let mut wrong_extension = shared.clone();
    wrong_extension.path = Some("materials/painted.png".to_string());
    assert!(wrong_extension.validate().is_err());

    let mut escaping = shared.clone();
    escaping.path = Some("../painted.rafmat".to_string());
    assert!(escaping.validate().is_err());

    let mut invalid_asset = shared;
    invalid_asset.asset.metallic = 4.0;
    assert!(invalid_asset.validate().is_err());
}

#[test]
fn scene_node_serde_keeps_legacy_color_and_skips_absent_material() {
    let mut legacy = SceneNode::new("Legacy");
    legacy.color = NodeColor::rgb(12, 34, 56);
    legacy.base_color_texture = Some("textures/legacy.png".to_string());

    let encoded = ron::to_string(&legacy).expect("serialize legacy node");
    assert!(
        !encoded.contains("material:"),
        "None material must be skipped"
    );
    let decoded: SceneNode = ron::from_str(&encoded).expect("deserialize legacy node");
    assert!(decoded.material.is_none());
    assert_eq!(decoded.color, legacy.color);
    assert_eq!(decoded.base_color_texture, legacy.base_color_texture);

    let mut painted = SceneNode::with_primitive("Painted", crate::scene::graph::Primitive::Cube);
    painted.material = Some(MaterialRef::inline(fully_populated()));
    let encoded = ron::to_string(&painted).expect("serialize material node");
    assert!(encoded.contains("material:"));
    let decoded: SceneNode = ron::from_str(&encoded).expect("deserialize material node");
    assert_eq!(decoded.material, painted.material);
    decoded
        .material
        .as_ref()
        .expect("material survives roundtrip")
        .validate()
        .expect("roundtripped material must validate");
}
