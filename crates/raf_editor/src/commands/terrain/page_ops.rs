use super::*;

pub(super) fn collect_chunk_page_paths(manifest_path: &Path) -> Vec<PathBuf> {
    let chunks_dir = terrain_chunks_dir(manifest_path);
    let Ok(entries) = std::fs::read_dir(&chunks_dir) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        if extension.eq_ignore_ascii_case("rth") || extension.eq_ignore_ascii_case("rtw") {
            paths.push(path);
        }
    }
    paths.sort();
    paths
}

pub(super) fn chunks_dir_has_page_files(manifest_path: &Path) -> bool {
    !collect_chunk_page_paths(manifest_path).is_empty()
}

/// Clears every page record in the manifest and gathers before-bytes deltas
/// for both recorded pages and orphaned page files in the chunks directory.
/// The caller decides when to delete the files (after validation succeeds).
pub(super) fn collect_and_clear_all_pages(
    manifest: &mut TerrainManifest,
    manifest_path: &Path,
) -> Result<Vec<history::TerrainPageDelta>, String> {
    let chunks_dir = terrain_chunks_dir(manifest_path);
    let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
    for region in &mut manifest.regions {
        let pages = std::mem::take(&mut region.pages);
        for page in pages {
            let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
            paths.insert(height_page_path(&chunks_dir, chunk, page.lod));
            paths.insert(layer_page_path(&chunks_dir, chunk, page.lod));
        }
    }
    for path in collect_chunk_page_paths(manifest_path) {
        paths.insert(path);
    }
    let mut deltas = Vec::new();
    for path in paths {
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("Cannot read terrain page '{}': {error}", path.display()))?;
        deltas.push(history::TerrainPageDelta {
            path,
            before: Some(bytes),
            after: None,
        });
    }
    Ok(deltas)
}

pub(super) fn delete_delta_files(deltas: &[history::TerrainPageDelta]) -> Result<(), String> {
    for delta in deltas {
        if delta.after.is_none() && delta.path.is_file() {
            std::fs::remove_file(&delta.path).map_err(|error| {
                format!("Cannot remove terrain page '{}': {error}", delta.path.display())
            })?;
        }
    }
    Ok(())
}

/// Coalesces chronological page deltas into one entry per path: the earliest
/// non-absent `before` bytes and the latest `after` bytes win.
pub(super) fn merge_page_deltas(
    deltas: Vec<history::TerrainPageDelta>,
) -> Vec<history::TerrainPageDelta> {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut merged: std::collections::BTreeMap<PathBuf, history::TerrainPageDelta> =
        std::collections::BTreeMap::new();
    for delta in deltas {
        if let Some(existing) = merged.get_mut(&delta.path) {
            if existing.before.is_none() && delta.before.is_some() {
                existing.before = delta.before;
            }
            existing.after = delta.after;
        } else {
            order.push(delta.path.clone());
            merged.insert(delta.path.clone(), delta);
        }
    }
    let mut out = Vec::with_capacity(order.len());
    for path in order {
        if let Some(delta) = merged.remove(&path) {
            if delta.before != delta.after {
                out.push(delta);
            }
        }
    }
    out
}

pub(super) fn read_optional_file(path: &Path) -> Option<Vec<u8>> {
    if path.is_file() {
        std::fs::read(path).ok()
    } else {
        None
    }
}

/// Compares every chunk directory file between the real and shadow asset
/// directories and returns deltas pointing at the real paths.
pub(super) fn page_deltas_between_dirs(
    real_dir: &Path,
    shadow_dir: &Path,
) -> Result<Vec<history::TerrainPageDelta>, String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for dir in [real_dir, shadow_dir] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                names.insert(name.to_string());
            }
        }
    }
    let mut deltas = Vec::new();
    for name in names {
        let real_path = real_dir.join(&name);
        let shadow_path = shadow_dir.join(&name);
        let before = if real_path.is_file() {
            Some(std::fs::read(&real_path).map_err(|error| {
                format!("Cannot read terrain page '{}': {error}", real_path.display())
            })?)
        } else {
            None
        };
        let after = if shadow_path.is_file() {
            Some(std::fs::read(&shadow_path).map_err(|error| {
                format!(
                    "Cannot read shadow terrain page '{}': {error}",
                    shadow_path.display()
                )
            })?)
        } else {
            None
        };
        if before != after {
            deltas.push(history::TerrainPageDelta {
                path: real_path,
                before,
                after,
            });
        }
    }
    Ok(deltas)
}
