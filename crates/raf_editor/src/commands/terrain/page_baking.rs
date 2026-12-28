use super::*;

/// Builds and writes every page in a validated bake plan. The cancel flag and
/// progress callback are polled between pages so the editor worker stays
/// responsive.
pub fn bake_pages(
    manifest: &TerrainManifest,
    chunks_dir: &Path,
    plan: &TerrainBakePlan,
    dry_run: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<TerrainBakeApplyReport, String> {
    let builder = TerrainPageBuilder::new(manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let total = plan.page_count(manifest).max(1);
    let mut report = TerrainBakeApplyReport {
        chunks: plan.chunks.clone(),
        lods: plan.lods.clone(),
        dry_run,
        ..TerrainBakeApplyReport::default()
    };
    let mut done = 0usize;
    for lod in &plan.lods {
        for chunk in &plan.chunks {
            if cancel.load(Ordering::Acquire) {
                return Err("Terrain bake was cancelled.".to_string());
            }
            let height = builder.build_height_page(*chunk, *lod).map_err(|error| {
                format!(
                    "Cannot build height page ({}, {}) lod {lod}: {error}",
                    chunk.x, chunk.z
                )
            })?;
            let height_path = height_page_path(chunks_dir, *chunk, *lod);
            let height_bytes = height.to_bytes().map_err(|error| {
                format!(
                    "Cannot encode height page '{}': {error}",
                    height_path.display()
                )
            })?;
            if !dry_run {
                write_height_page(&height_path, &height).map_err(|error| {
                    format!(
                        "Cannot write height page '{}': {error}",
                        height_path.display()
                    )
                })?;
            }
            report.height_pages += 1;
            report.height_bytes = report
                .height_bytes
                .saturating_add(height_bytes.len() as u64);
            done += 1;
            progress(done, total);
            if cancel.load(Ordering::Acquire) {
                return Err("Terrain bake was cancelled.".to_string());
            }
            if plan.include_layers && !manifest.layers.is_empty() {
                let layer = TerrainLayerPage::from_height_page(
                    &height,
                    &manifest.layers,
                    &manifest.auto_rules,
                )
                .map_err(|error| {
                    format!(
                        "Cannot build layer page ({}, {}): {error}",
                        chunk.x, chunk.z
                    )
                })?;
                let layer_path = layer_page_path(chunks_dir, *chunk, *lod);
                let layer_bytes = layer.to_bytes().map_err(|error| {
                    format!(
                        "Cannot encode layer page '{}': {error}",
                        layer_path.display()
                    )
                })?;
                if !dry_run {
                    write_layer_page(&layer_path, &layer).map_err(|error| {
                        format!(
                            "Cannot write layer page '{}': {error}",
                            layer_path.display()
                        )
                    })?;
                }
                report.layer_pages += 1;
                report.layer_bytes = report.layer_bytes.saturating_add(layer_bytes.len() as u64);
                done += 1;
                progress(done, total);
            }
        }
    }
    Ok(report)
}
