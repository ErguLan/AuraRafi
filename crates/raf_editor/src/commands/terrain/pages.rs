use super::*;

/// Deletes physical terrain pages and page records while preserving the
/// Terrain Root, region nodes, manifest, layers and region layout.
pub(super) fn run_pages_clear(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    if !dry_run && !confirm_arg(command)? {
        return Err(
            "terrain.pages.clear requires confirm=true. Use dry_run=true to preview first."
                .to_string(),
        );
    }
    if !dry_run {
        // Persist any open interactive stroke first so its queued writes cannot
        // resurrect a page after this command deletes the files.
        let pending = stroke::commit_all();
        for commit in pending.commits {
            let (_, error) = stroke::write_commit(&commit);
            if let Some(error) = error {
                return Err(error);
            }
        }
        if let Some(error) = pending.errors.into_iter().next() {
            return Err(error);
        }
    }
    let scene_ref = scene.map(|scene| &*scene);
    let mut world = load_world(command, project_root, scene_ref, false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let region_filter = if let Some(reference) = region_reference(command) {
        Some(find_region_record(&world.manifest, reference)?.clone())
    } else {
        None
    };
    let target_regions: Vec<Uuid> = match &region_filter {
        Some(region) => vec![region.uuid],
        None => world
            .manifest
            .regions
            .iter()
            .map(|region| region.uuid)
            .collect(),
    };
    let scope = if region_filter.is_some() {
        "region"
    } else {
        "asset"
    };
    let mut removed_page_records = 0usize;
    let mut candidate_paths: BTreeSet<PathBuf> = BTreeSet::new();
    for uuid in &target_regions {
        let pages = world.manifest.remove_region_pages(*uuid);
        removed_page_records += pages.len();
        for page in &pages {
            // A boundary page still owned by another region stays on disk.
            let shared = world
                .manifest
                .regions
                .iter()
                .any(|entry| entry.page(page.chunk_x, page.chunk_z, page.lod).is_some());
            if shared {
                continue;
            }
            let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
            candidate_paths.insert(height_page_path(&chunks_dir, chunk, page.lod));
            candidate_paths.insert(layer_page_path(&chunks_dir, chunk, page.lod));
        }
    }
    if region_filter.is_none() {
        // A whole-asset clear also sweeps orphaned height/layer files that no
        // longer have a manifest record.
        if let Ok(entries) = std::fs::read_dir(&chunks_dir) {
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
                    candidate_paths.insert(path);
                }
            }
        }
    }
    let mut page_deltas = Vec::new();
    let mut removed_height_pages = 0usize;
    let mut removed_layer_pages = 0usize;
    let mut removed_bytes = 0u64;
    for path in candidate_paths {
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("Cannot read terrain page '{}': {error}", path.display()))?;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        if extension.eq_ignore_ascii_case("rth") {
            removed_height_pages += 1;
        } else if extension.eq_ignore_ascii_case("rtw") {
            removed_layer_pages += 1;
        }
        removed_bytes = removed_bytes.saturating_add(bytes.len() as u64);
        page_deltas.push(history::TerrainPageDelta {
            path,
            before: Some(bytes),
            after: None,
        });
    }
    let removed_files = page_deltas.len();
    let mut warnings = Vec::new();
    if world.manifest.is_legacy_world() || world.manifest.procedural_surface {
        warnings.push(
            "This terrain still uses a procedural surface; clearing pages removed only authored physical files and records."
                .to_string(),
        );
    }
    let root_uuid = world.root_uuid.map(|uuid| uuid.to_string());
    if removed_page_records == 0 && removed_files == 0 {
        let lines = vec![
            "No physical terrain pages to clear; the Terrain Root, regions, layers and manifest were preserved."
                .to_string(),
        ];
        let data = json!({
            "ok": true,
            "dry_run": dry_run,
            "path": world.reference,
            "scope": scope,
            "region": region_filter.as_ref().map(region_json),
            "cleared_regions": target_regions.len(),
            "removed_page_records": 0,
            "removed_height_pages": 0,
            "removed_layer_pages": 0,
            "removed_files": 0,
            "removed_bytes": 0,
            "asset_preserved": true,
            "root_preserved": true,
            "regions_preserved": true,
            "root_uuid": root_uuid,
            "manifest_changed": false,
            "scene_changed": false,
            "already_empty": true,
            "regions": region_rows(&world.manifest),
            "warnings": warnings.clone(),
            "undo_token": Value::Null,
        });
        let mut lines = lines;
        lines.extend(warnings.iter().cloned());
        return Ok(CommandOutput::info(command.name.clone(), lines, data));
    }
    world
        .manifest
        .validate()
        .map_err(|error| format!("Clearing terrain pages produced an invalid manifest: {error}"))?;
    let after_manifest = manifest_string(&world.manifest)?;
    let manifest_changed = before_manifest != after_manifest;
    let undo_token = if dry_run {
        None
    } else {
        if manifest_changed {
            world.save()?;
        }
        delete_journaled_pages(&page_deltas);
        stroke::forget_pages(&world.manifest_path);
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            None,
            None,
            page_deltas,
            "terrain.pages.clear",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "scope": scope,
        "region": region_filter.as_ref().map(region_json),
        "cleared_regions": target_regions.len(),
        "removed_page_records": removed_page_records,
        "removed_height_pages": removed_height_pages,
        "removed_layer_pages": removed_layer_pages,
        "removed_files": removed_files,
        "removed_bytes": removed_bytes,
        "asset_preserved": true,
        "root_preserved": true,
        "regions_preserved": true,
        "root_uuid": root_uuid,
        "manifest_changed": manifest_changed,
        "scene_changed": false,
        "already_empty": false,
        "regions": region_rows(&world.manifest),
        "warnings": warnings.clone(),
        "undo_token": undo_token,
    });
    let mut lines = vec![
        format!(
            "{} physical terrain only: {} page record(s) and {} page file(s) ({} bytes).",
            if dry_run { "Would clear" } else { "Cleared" },
            removed_page_records,
            removed_files,
            removed_bytes
        ),
        "The Terrain Root, region nodes, .rterrain manifest, layers and region layout were preserved."
            .to_string(),
    ];
    lines.extend(warnings);
    if dry_run {
        Ok(CommandOutput::info(command.name.clone(), lines, data))
    } else {
        Ok(CommandOutput::changed(command.name.clone(), lines, data))
    }
}
