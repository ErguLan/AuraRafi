//! Built-in billboard starter textures and asset creation helpers.
//!
//! Creating a billboard document never depends on the editor install directory:
//! the starter texture ships inside the binary and is copied into the current
//! project on demand. Existing authored textures are never overwritten.

use std::path::Path;

use raf_assets::billboard_asset::{
    create_billboard_document, normalize_billboard_document_reference, BillboardDocument,
};
use raf_core::scene::billboard::{BillboardAsset, BILLBOARD_STARTER_TEXTURE};

const STARTER_TEXTURES: &[(&str, &[u8])] = &[(
    "soft.png",
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/billboards/textures/soft.png"
    )),
)];

/// Copies bundled starter textures into `assets/billboards/textures` when
/// they are missing. Authored files are preserved.
pub(crate) fn ensure_starter_texture(project_root: &Path) -> Result<(), String> {
    let textures = project_root.join("assets/billboards/textures");
    std::fs::create_dir_all(&textures).map_err(|error| error.to_string())?;
    for (name, bytes) in STARTER_TEXTURES {
        let target = textures.join(name);
        if !target.exists() {
            std::fs::write(&target, bytes).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn sanitize_stem(value: &str) -> Result<String, String> {
    let value = value.trim();
    let valid = !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('.')
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ' '))
        && !value.chars().all(char::is_whitespace);
    if !valid {
        return Err("invalid billboard asset name".to_string());
    }
    Ok(value.replace(' ', "_"))
}

/// Human-readable entity name derived from a `.rafbillboard` reference.
pub(crate) fn billboard_display_name(asset: &str) -> String {
    let normalized = asset.replace('\\', "/");
    let stem = normalized
        .rsplit('/')
        .next()
        .unwrap_or(asset)
        .trim_end_matches(".rafbillboard");
    let spaced: String = stem
        .chars()
        .map(|character| if character == '_' { ' ' } else { character })
        .collect();
    let trimmed = spaced.trim();
    if trimmed.is_empty() {
        "Billboard".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Creates `assets/billboards/<stem>.rafbillboard` using a validated project
/// texture or the bundled starter texture. Never overwrites an existing asset.
pub(crate) fn create_billboard_asset(
    project_root: &Path,
    name: &str,
    texture: Option<&str>,
) -> Result<String, String> {
    let stem = sanitize_stem(name)?;
    let texture = match texture.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => {
            let image = raf_assets::material_document::validate_material_texture_for_slot(
                project_root,
                raf_assets::material_document::MaterialTextureSlot::BaseColor,
                raw,
            )?;
            image.path
        }
        None => {
            ensure_starter_texture(project_root)?;
            BILLBOARD_STARTER_TEXTURE.to_string()
        }
    };
    let mut asset = BillboardAsset::new(stem.clone());
    asset.texture = texture;
    let document = BillboardDocument::new(asset);
    let reference = format!("billboards/{stem}.rafbillboard");
    create_billboard_document(project_root, &reference, &document)?;
    normalize_billboard_document_reference(&reference)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_writes_asset_and_starter_texture_once() {
        let root = std::env::temp_dir().join(format!(
            "aurafi-billboard-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let row = create_billboard_asset(&root, "Shop Sign", None).unwrap();
        assert_eq!(row, "billboards/Shop_Sign.rafbillboard");
        assert!(root.join("assets").join(&row).is_file());
        assert!(root.join("assets/billboards/textures/soft.png").is_file());
        assert!(create_billboard_asset(&root, "Shop Sign", None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
