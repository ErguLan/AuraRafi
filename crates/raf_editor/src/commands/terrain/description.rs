use super::*;

/// Manifest-derived asset description shared by `terrain.info` and the
/// cached editor summary.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainAssetDescription {
    pub reference: String,
    pub manifest_path: PathBuf,
    pub manifest: TerrainManifest,
    pub summary: TerrainAssetSummary,
}

/// Reads the compact manifest/page summary used by terrain.info.
///
/// One manifest parse and one directory census. The previous implementation
/// statted every expected page (and every expected layer page) individually,
/// which is the crawl that made entering sculpt mode slow.
pub fn describe_asset(root: &Path, reference: &str) -> Result<TerrainAssetSummary, String> {
    describe_asset_projection(root, reference).map(|description| description.summary)
}

/// Loads the manifest and derives the full description in a single pass.
pub fn describe_asset_projection(
    root: &Path,
    reference: &str,
) -> Result<TerrainAssetDescription, String> {
    let (reference, path) = resolve_terrain_reference(root, reference)?;
    if !path.is_file() {
        return Err(format!(
            "Terrain asset '{reference}' was not found under the project assets directory."
        ));
    }
    let manifest = TerrainManifest::load(&path)
        .map_err(|error| format!("Cannot load terrain '{reference}': {error}"))?;
    let builder = TerrainPageBuilder::new(manifest.clone())
        .map_err(|error| format!("Invalid terrain '{reference}': {error}"))?;
    let chunks_dir = terrain_chunks_dir(&path);
    let census = census_pages(&chunks_dir);
    let side = builder.chunks_per_side() as i32;
    let lods = builder.max_lod() as usize + 1;
    let region_model = manifest.region_model || !manifest.regions.is_empty();
    let page_records: Vec<(Uuid, TerrainRegionPage)> = manifest
        .all_region_pages()
        .map(|(region, page)| (region, *page))
        .collect();
    let expected_height_pages = if region_model {
        page_records.len()
    } else {
        (side as usize)
            .saturating_mul(side as usize)
            .saturating_mul(lods)
    };
    let expected_layer_pages = if region_model {
        page_records
            .iter()
            .filter(|(_, page)| page.layer_checksum.is_some())
            .count()
    } else if manifest.layers.is_empty() {
        0
    } else {
        expected_height_pages
    };
    let mut missing_samples = Vec::new();
    let mut missing_height_pages = 0usize;
    let mut missing_layer_pages = 0usize;
    let note_missing = |chunk: ChunkCoord, lod: u8, layer: bool, samples: &mut Vec<String>| {
        if samples.len() < 8 {
            samples.push(format!(
                "{} {},{} lod {lod}",
                if layer { "layer" } else { "height" },
                chunk.x,
                chunk.z
            ));
        }
    };
    if region_model {
        for (_, page) in &page_records {
            let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
            if !census
                .heights
                .contains(&(page.chunk_x, page.chunk_z, page.lod))
            {
                missing_height_pages += 1;
                note_missing(chunk, page.lod, false, &mut missing_samples);
            }
            if page.layer_checksum.is_some()
                && !census
                    .layers
                    .contains(&(page.chunk_x, page.chunk_z, page.lod))
            {
                missing_layer_pages += 1;
                note_missing(chunk, page.lod, true, &mut missing_samples);
            }
        }
    } else {
        for lod in 0..=builder.max_lod() {
            for z in 0..side {
                for x in 0..side {
                    if !census.heights.contains(&(x, z, lod)) {
                        missing_height_pages += 1;
                        note_missing(ChunkCoord::new(x, z), lod, false, &mut missing_samples);
                    }
                    if !manifest.layers.is_empty() && !census.layers.contains(&(x, z, lod)) {
                        missing_layer_pages += 1;
                        note_missing(ChunkCoord::new(x, z), lod, true, &mut missing_samples);
                    }
                }
            }
        }
    }
    let effective_layers: Vec<raf_core::terrain::TerrainLayerDef> = if !manifest.layers.is_empty() {
        manifest.layers.clone()
    } else {
        manifest
            .regions
            .iter()
            .find(|region| !region.layers.is_empty())
            .map(|region| region.layer_defs())
            .unwrap_or_default()
    };
    let layer_names = effective_layers
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let name = std::path::Path::new(&layer.material)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("layer");
            format!("{index}:{name}")
        })
        .collect();
    let regions = manifest
        .regions
        .iter()
        .map(|region| TerrainRegionSummary {
            uuid: region.uuid.to_string(),
            name: region.name.clone(),
            bounds: [
                region.bounds.min_x,
                region.bounds.min_z,
                region.bounds.max_x,
                region.bounds.max_z,
            ],
            seed: region.seed,
            generator: region.generator,
            climate: region.climate,
            layers: region.layers.len(),
            pages: region.pages.len(),
            empty: region.pages.is_empty(),
            visible: region.visible,
            locked: region.locked,
            is_default: region.is_default,
            ordinal: region.ordinal,
        })
        .collect();
    let empty_region_count = manifest
        .regions
        .iter()
        .filter(|region| region.pages.is_empty())
        .count();
    let flat_canvas = !manifest.is_endless()
        && !manifest.is_legacy_world()
        && !manifest.procedural_surface;
    let summary = TerrainAssetSummary {
        reference: reference.clone(),
        name: manifest.name.clone(),
        seed: manifest.seed,
        climate: manifest.climate,
        extent: manifest.extent,
        generator: manifest.generator,
        size_m: manifest.size_m,
        base_height_m: manifest.base_height_m,
        height_resolution_m: manifest.height_resolution_m,
        height_scale_m: manifest.height_scale_m,
        chunk_size_m: manifest.chunk_size_m,
        chunks_per_side: builder.chunks_per_side(),
        samples_per_chunk: manifest.samples_per_chunk(),
        max_lod: builder.max_lod(),
        collision: manifest.collision,
        layer_count: effective_layers.len(),
        layer_names,
        auto_rules: manifest.auto_rules.len(),
        height_pages: census.heights.len(),
        layer_pages: census.layers.len(),
        page_bytes: census.bytes(),
        expected_height_pages,
        expected_layer_pages,
        missing_height_pages,
        missing_layer_pages,
        missing_samples,
        region_model,
        procedural_surface: manifest.procedural_surface,
        flat_canvas,
        region_count: manifest.regions.len(),
        empty_region_count,
        page_records: page_records.len(),
        regions,
    };
    Ok(TerrainAssetDescription {
        reference,
        manifest_path: path,
        manifest,
        summary,
    })
}

/// One directory pass over the chunk store.
///
/// Reading the directory once reports the same counts as statting every
/// expected page, without one `is_file` syscall per page/layer/LOD.
#[derive(Debug, Default)]
pub(super) struct PageCensus {
    pub(super) heights: BTreeSet<(i32, i32, u8)>,
    pub(super) layers: BTreeSet<(i32, i32, u8)>,
    pub(super) height_bytes: u64,
    pub(super) layer_bytes: u64,
}

impl PageCensus {
    fn bytes(&self) -> u64 {
        self.height_bytes.saturating_add(self.layer_bytes)
    }
}

pub(super) fn census_pages(chunks_dir: &Path) -> PageCensus {
    let mut census = PageCensus::default();
    let Ok(entries) = std::fs::read_dir(chunks_dir) else {
        return census;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let bytes = entry.metadata().map_or(0, |metadata| metadata.len());
        if let Some(key) = page_file_identity(name, ".rth") {
            census.heights.insert(key);
            census.height_bytes = census.height_bytes.saturating_add(bytes);
        } else if let Some(key) = page_file_identity(name, ".rtw") {
            census.layers.insert(key);
            census.layer_bytes = census.layer_bytes.saturating_add(bytes);
        }
    }
    census
}

/// Parse `chunk_{x}_{z}_lod{n}<extension>` without touching the filesystem.
pub(super) fn page_file_identity(name: &str, extension: &str) -> Option<(i32, i32, u8)> {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(extension) {
        return None;
    }
    let stem = &lower[..lower.len() - extension.len()];
    let rest = stem.strip_prefix("chunk_")?;
    let (x, rest) = rest.split_once('_')?;
    let (z, lod) = rest.split_once("_lod")?;
    Some((x.parse().ok()?, z.parse().ok()?, lod.parse().ok()?))
}

/// Lists every .rterrain document below the project assets directory.
pub fn terrain_assets(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let assets = root.join("assets");
    let mut pending = vec![(assets.clone(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        if depth > 6 || found.len() >= 4096 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push((path, depth + 1));
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rterrain"))
            {
                if let Ok(relative) = path.strip_prefix(&assets) {
                    found.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    found.sort();
    found
}
