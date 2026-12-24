use super::*;
use raf_core::scene::MaterialBillboardMode;
use std::path::{Path, PathBuf};

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("raf-billboard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets/textures")).unwrap();
        std::fs::write(root.join("assets/textures/sign.png"), b"not-decoded-here").unwrap();
        Self(root)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn billboard_documents_roundtrip_and_refresh_content_hash() {
    let project = TempProject::new();
    let mut asset = BillboardAsset::new("Town Sign");
    asset.texture = "assets/textures/sign.png".to_string();
    asset.facing = MaterialBillboardMode::Camera;
    asset.size = [2.4, 1.2];
    let document = BillboardDocument::new(asset);
    let saved = create_billboard_document(project.path(), "billboards/sign.rafbillboard", &document)
        .expect("create billboard document");
    assert_eq!(saved.asset.texture, "textures/sign.png");
    assert!(saved
        .asset
        .content_hash
        .as_deref()
        .is_some_and(|hash| hash.starts_with("fnv1a64:")));
    assert!(create_billboard_document(project.path(), "billboards/sign.rafbillboard", &document).is_err());

    let loaded = load_billboard_document(project.path(), "billboards/sign.rafbillboard")
        .expect("load billboard document");
    assert_eq!(loaded.asset.size, [2.4, 1.2]);
    assert_eq!(loaded.asset.facing, MaterialBillboardMode::Camera);

    let json_path = project.path().join("assets/billboards/sign.rafbillboard");
    std::fs::write(&json_path, serde_json::to_vec_pretty(&saved).unwrap()).unwrap();
    let loaded_json = load_billboard_document(project.path(), "billboards/sign.rafbillboard")
        .expect("load JSON billboard document");
    assert_eq!(loaded_json.asset, saved.asset);
}

#[test]
fn billboard_document_rejects_escapes_and_bad_fields() {
    let project = TempProject::new();
    let _ = project;
    for invalid in [
        "../escape.rafbillboard",
        "billboards/../../escape.rafbillboard",
        "/absolute.rafbillboard",
        "C:/billboard.rafbillboard",
        "billboards//empty.rafbillboard",
    ] {
        assert!(
            normalize_billboard_document_reference(invalid).is_err(),
            "{invalid} must be rejected"
        );
    }
    let mut asset = BillboardAsset::new("Bad Sign");
    asset.texture = "textures/sign.png".to_string();
    asset.facing = MaterialBillboardMode::None;
    let mut document = BillboardDocument::new(asset);
    assert!(canonicalize_billboard_document(&mut document).is_err());
    assert_eq!(BillboardAsset::default().facing, MaterialBillboardMode::CameraYaw);

    let mut asset = BillboardAsset::new("Oversized");
    asset.texture = "textures/sign.png".to_string();
    asset.size = [0.0, 1.0];
    assert!(asset.validate().is_err());
}

#[test]
fn billboard_asset_material_conversion_reuses_material_contract() {
    let mut asset = BillboardAsset::new("Card");
    asset.texture = "textures/sign.png".to_string();
    asset.tint = [0.5, 0.75, 1.0, 1.0];
    let material = asset.to_material([255, 0, 255, 255]);
    assert_eq!(material.base_color_texture.as_deref(), Some("textures/sign.png"));
    assert_eq!(material.billboard_mode, MaterialBillboardMode::CameraYaw);
    assert_eq!(material.albedo, [0.5, 0.0, 1.0, 1.0]);
    material.validate().expect("converted material validates");
}
