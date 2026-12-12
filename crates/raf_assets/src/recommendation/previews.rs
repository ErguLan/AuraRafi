//! Disk cache shared with the existing thumbnail worker. No renderer or GPU owner here.
use raf_core::agent_context::AssetPreviewReference;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
};
const DIRECTORY: &str = ".aura_rafi/cache/asset_previews";
const MAX_ENTRIES: usize = 256;
fn reference(root: &Path, asset: &str) -> Option<String> {
    let path = crate::asset_paths::resolve_under_project(root, asset).ok()?;
    let metadata = std::fs::metadata(path).ok()?;
    let mut hash = DefaultHasher::new();
    "preview-v1".hash(&mut hash);
    asset.hash(&mut hash);
    metadata.len().hash(&mut hash);
    metadata.modified().ok()?.hash(&mut hash);
    Some(format!("{DIRECTORY}/{:016x}.png", hash.finish()))
}
pub fn valid_reference(root: &Path, path: &str) -> bool {
    if path.len() > 1024
        || path.contains(['\\', ':'])
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || !(path.starts_with("assets/") || path.starts_with(&format!("{DIRECTORY}/")))
    {
        return false;
    }
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let Ok(file) = root.join(path).canonicalize() else {
        return false;
    };
    if !file.starts_with(&root)
        || !file.is_file()
        || std::fs::metadata(&file).map_or(true, |m| m.len() > 16 * 1024 * 1024)
    {
        return false;
    }
    image::image_dimensions(file).is_ok_and(|(w, h)| w > 0 && h > 0 && w <= 8192 && h <= 8192)
}
pub fn cached_reference(root: &Path, asset: &str) -> Option<AssetPreviewReference> {
    let file = reference(root, asset)?;
    valid_reference(root, &file).then(|| AssetPreviewReference {
        file,
        view: "asset_isometric".into(),
    })
}
/// Called only by the existing isolated thumbnail worker, never while drawing.
pub fn persist(root: &Path, asset: &str, image: &crate::DecodedImage) -> Result<(), String> {
    if image.width != 128 || image.height != 128 || image.rgba8.len() != 128 * 128 * 4 {
        return Err("asset.preview.invalid_size".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let relative = reference(&root, asset).ok_or("asset.preview.source_missing")?;
    let directory = root.join(DIRECTORY);
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    if !directory.starts_with(&root) {
        return Err("asset.preview.path_escape".into());
    }
    let mut bytes = Vec::new();
    use image::ImageEncoder;
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            &image.rgba8,
            image.width,
            image.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    raf_core::project_store::write_atomic(&root.join(relative), &bytes)?;
    let mut entries = std::fs::read_dir(&directory)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|s| s == "png"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, e.path()))
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|e| e.0);
    let excess = entries.len().saturating_sub(MAX_ENTRIES);
    for (_, path) in entries.into_iter().take(excess) {
        if path.parent() == Some(directory.as_path()) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}
