//! Terrain asset tests: manifest validation, page formats, I/O, and streaming.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use raf_core::terrain::{
    ChunkCoord, TerrainAutoRule, TerrainBrushMode, TerrainBrushStroke, TerrainLayerDef,
    TerrainNoiseKind, TerrainRegionBounds, TerrainRegionPage, TerrainRegionRecord,
    TerrainRegionShape, TERRAIN_CHUNK_SAMPLES, TERRAIN_PAGE_HALO,
};

use super::disk::{
    bake_manifest_pages, read_baked_height_page, read_baked_layer_page, terrain_chunks_dir,
    TerrainBakeOptions, TerrainDiskConfig, TerrainPageDisk,
};
use super::edit::{
    fill_layer_page, fill_layer_page_brush, paint_layer_page, paint_layer_page_to_path,
    sculpt_height_page, sculpt_height_page_to_path, TerrainSculptMode, TerrainSculptStroke,
};
use super::io::{
    height_page_path, layer_page_path, read_height_page, read_layer_page, write_height_page,
    write_layer_page,
};
use super::manifest::{TerrainManifest, TerrainManifestError, TERRAIN_MANIFEST_SCHEMA_VERSION};
use super::page::{
    checksum32, TerrainHeightPage, TerrainLayerPage, TerrainPageBuilder, TerrainPageError,
    TERRAIN_HEIGHT_PAGE_MAGIC, TERRAIN_LAYER_PAGE_MAGIC, TERRAIN_PAGE_FORMAT_VERSION,
};
use super::preview::render_and_cache_preview;
use super::regions::{
    merge_regions, move_region, resize_region, split_region_at, split_region_by_points,
};
#[cfg(not(target_arch = "wasm32"))]
use super::stream::NativeTerrainPageSource;
use super::stream::{
    lod_for_distance, lod_with_hysteresis, ChunkBounds, SyncTerrainPageSource, TerrainPageData,
    TerrainPageKey, TerrainPageLoader, TerrainPageSource, TerrainStreamEvent, TerrainStreamer,
    TerrainStreamerConfig,
};

fn sample_manifest() -> TerrainManifest {
    TerrainManifest {
        schema_version: TERRAIN_MANIFEST_SCHEMA_VERSION,
        name: "Test Terrain".to_string(),
        seed: 0xDEAD_BEEF_1234_5678,
        size_m: 128.0,
        chunk_size_m: 64.0,
        height_resolution_m: 1.0,
        height_scale_m: 16.0,
        base_height_m: 2.0,
        generator: raf_core::terrain::TerrainGeneratorParams {
            kind: TerrainNoiseKind::RidgedFbm,
            frequency: 0.035,
            octaves: 4,
            lacunarity: 2.0,
            gain: 0.5,
            warp: Some(raf_core::terrain::TerrainWarpParams {
                amplitude_m: 10.0,
                frequency: 0.02,
            }),
            terrace: Some(raf_core::terrain::TerrainTerraceParams {
                step_m: 2.0,
                strength: 0.25,
            }),
        },
        layers: vec![
            TerrainLayerDef {
                material: "materials/grass.rafmat".to_string(),
                tiling: 1.0,
                preview_color: [80, 140, 60, 255],
                friction: 0.9,
                impact_sound: Some("audio/grass.wav".to_string()),
            },
            TerrainLayerDef {
                material: "materials/rock.rafmat".to_string(),
                tiling: 2.0,
                preview_color: [120, 120, 120, 255],
                friction: 0.6,
                impact_sound: None,
            },
        ],
        auto_rules: vec![TerrainAutoRule {
            layer: 1,
            min_slope_deg: 18.0,
            max_slope_deg: 90.0,
            min_height_m: -100.0,
            max_height_m: 100.0,
            feather: 3.0,
        }],
        collision: true,
        ..TerrainManifest::default()
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("raf-terrain-{label}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&path).expect("temp directory");
    path
}

#[test]
fn manifest_json_and_ron_roundtrip() {
    let manifest = sample_manifest();
    let json = manifest.to_json_string_pretty().expect("json encode");
    let from_json = TerrainManifest::from_json_str(&json).expect("json decode");
    assert_eq!(from_json, manifest);
    let ron = manifest.to_ron_string_pretty().expect("ron encode");
    let from_ron = TerrainManifest::from_ron_str(&ron).expect("ron decode");
    assert_eq!(from_ron, manifest);
    assert_eq!(manifest.chunks_per_side(), 2);
    assert_eq!(manifest.samples_per_chunk(), 65);
    let dir = temp_dir("manifest");
    let json_path = dir.join("terrain.rterrain");
    manifest.save_json(&json_path).expect("save json");
    assert_eq!(
        TerrainManifest::load(&json_path).expect("load json"),
        manifest
    );
    let ron_path = dir.join("terrain_ron.rterrain");
    manifest.save_ron(&ron_path).expect("save ron");
    assert_eq!(
        TerrainManifest::load(&ron_path).expect("load ron"),
        manifest
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn manifest_rejects_incomplete_or_unsafe_dimensions() {
    let mut manifest = sample_manifest();
    manifest.size_m = 100.0;
    assert!(matches!(
        manifest.validate(),
        Err(TerrainManifestError::Invalid(_))
    ));

    let mut manifest = sample_manifest();
    manifest.height_resolution_m = 3.0;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.chunk_size_m = 4.0;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.height_scale_m = 0.0;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.generator.frequency = f32::NAN;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.layers[0].material = "../materials/grass.rafmat".to_string();
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.layers[0].material = "assets/materials/grass.rafmat".to_string();
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.layers[0].material = "materials/grass.png".to_string();
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.layers[0].impact_sound = Some("audio/../../escape.wav".to_string());
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.auto_rules[0].layer = 9;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.auto_rules[0].min_slope_deg = 40.0;
    manifest.auto_rules[0].max_slope_deg = 20.0;
    assert!(manifest.validate().is_err());

    let mut manifest = sample_manifest();
    manifest.generator_version = 99;
    assert!(manifest.validate().is_err());
}

#[test]
fn height_page_roundtrips_with_header_and_checksum() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    assert_eq!(builder.max_lod(), 4);
    assert_eq!(builder.chunks_per_side(), 2);
    let page = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("height page");
    assert_eq!(page.samples as usize, TERRAIN_CHUNK_SAMPLES);
    assert_eq!(page.halo as usize, TERRAIN_PAGE_HALO);
    assert_eq!(page.grid(), 67);
    assert_eq!(page.step_m, 1.0);
    assert_eq!(page.heights.len(), 67 * 67);
    assert!(page.bounds.min[1] <= page.bounds.max[1]);

    let bytes = page.to_bytes().expect("encode");
    assert_eq!(&bytes[..4], &TERRAIN_HEIGHT_PAGE_MAGIC);
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        TERRAIN_PAGE_FORMAT_VERSION
    );
    let decoded = TerrainHeightPage::from_bytes(&bytes).expect("decode");
    assert_eq!(decoded, page);

    let mut corrupted = bytes.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0x5A;
    assert!(matches!(
        TerrainHeightPage::from_bytes(&corrupted),
        Err(TerrainPageError::ChecksumMismatch { .. })
    ));
    assert!(TerrainHeightPage::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(TerrainHeightPage::from_bytes(&bytes[..16]).is_err());
}

#[test]
fn page_checksum_is_fnv1a_of_payload() {
    assert_eq!(checksum32(b""), 0x811c_9dc5);
    assert_eq!(checksum32(b"abc"), 0x1a47_e90b);
}

#[test]
fn flat_authoring_page_is_uniform_at_the_base_height() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let page = builder
        .build_flat_height_page(ChunkCoord::new(0, 0), 0)
        .expect("flat page");
    let first = *page.heights.first().expect("height");
    assert!(page.heights.iter().all(|height| *height == first));
    let field = page.to_height_field().expect("field");
    let center = field.sample_surface(20.5, 30.5);
    assert!((center.height_m - field.base_height_m()).abs() < 0.01);
    assert!(center.slope_degrees < 0.01);
}

#[test]
fn neighboring_pages_share_edge_samples() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let left = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("left");
    let right = builder
        .build_height_page(ChunkCoord::new(1, 0), 0)
        .expect("right");
    let halo = left.halo as usize;
    let last_interior = halo + left.samples as usize - 1;
    for row in halo..=last_interior {
        assert_eq!(
            left.heights[row * left.grid() + last_interior],
            right.heights[row * right.grid() + halo],
            "page east/west edge differs at row {row}"
        );
    }
}

#[test]
fn lod_pages_keep_chunk_footprint() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let expected = [
        (0u8, 65usize, 1.0f32),
        (1, 33, 2.0),
        (2, 17, 4.0),
        (3, 9, 8.0),
        (4, 5, 16.0),
    ];
    for (lod, samples, step) in expected {
        let page = builder
            .build_height_page(ChunkCoord::new(1, 1), lod)
            .expect("lod page");
        assert_eq!(page.samples as usize, samples);
        assert_eq!(page.step_m, step);
        assert_eq!(page.grid(), samples + 2);
        let span = (page.samples as f32 - 1.0) * page.step_m;
        assert!((span - 64.0).abs() < 1e-4);
    }
    assert!(builder.build_height_page(ChunkCoord::new(2, 0), 0).is_err());
    assert!(builder.build_height_page(ChunkCoord::new(0, 0), 5).is_err());
}

#[test]
fn layer_page_roundtrips_and_normalizes_weights() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let height = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("height");
    let layer = TerrainLayerPage::from_height_page(
        &height,
        &builder.manifest().layers,
        &builder.manifest().auto_rules,
    )
    .expect("layer page");
    assert_eq!(layer.layer_count, 2);
    assert_eq!(layer.weights.len(), 67 * 67 * 2);
    let weights = layer.weights_at(10, 10).expect("weights");
    assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    assert_eq!(weights.len(), 2);

    let bytes = layer.to_bytes().expect("encode layer");
    assert_eq!(&bytes[..4], &TERRAIN_LAYER_PAGE_MAGIC);
    assert_eq!(bytes.len(), 72 + 67 * 67 * 2);
    let decoded = TerrainLayerPage::from_bytes(&bytes).expect("decode layer");
    assert_eq!(decoded, layer);

    let mut corrupted = bytes.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0xFF;
    assert!(TerrainLayerPage::from_bytes(&corrupted).is_err());
    assert!(TerrainLayerPage::from_bytes(&bytes[..bytes.len() - 2]).is_err());
}

#[test]
fn neighboring_layer_pages_share_edge_weights() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let left = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("left layers");
    let right = builder
        .build_layer_page(ChunkCoord::new(1, 0), 0)
        .expect("right layers");
    let halo = left.halo as usize;
    let last_interior = halo + left.samples as usize - 1;
    for row in halo..=last_interior {
        assert_eq!(
            left.raw_weights_at(last_interior, row),
            right.raw_weights_at(halo, row),
            "layer page edge differs at row {row}"
        );
    }
}

#[test]
fn page_files_roundtrip_through_disk() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let height = builder
        .build_height_page(ChunkCoord::new(1, 0), 1)
        .expect("height");
    let layer = builder
        .build_layer_page(ChunkCoord::new(1, 0), 1)
        .expect("layer");
    let dir = temp_dir("pages");
    let height_path = height_page_path(&dir, height.chunk, height.lod);
    let layer_path = layer_page_path(&dir, layer.chunk, layer.lod);
    write_height_page(&height_path, &height).expect("write height");
    write_layer_page(&layer_path, &layer).expect("write layer");
    assert_eq!(read_height_page(&height_path).expect("read height"), height);
    assert_eq!(read_layer_page(&layer_path).expect("read layer"), layer);
    assert!(read_height_page(dir.join("missing.rth")).is_err());
    let _ = fs::remove_dir_all(dir);
}

#[derive(Debug, Clone, PartialEq)]
struct TestPage {
    bytes: usize,
    key: TerrainPageKey,
}

impl TerrainPageData for TestPage {
    fn resident_bytes(&self) -> usize {
        self.bytes
    }
}

struct TestLoader;

impl TerrainPageLoader for TestLoader {
    type Page = TestPage;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        Ok(TestPage { bytes: 1024, key })
    }
}

struct FailingLoader;

impl TerrainPageLoader for FailingLoader {
    type Page = TestPage;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        Err(format!("missing page {}:{}", key.chunk.x, key.chunk.z))
    }
}

fn test_config() -> TerrainStreamerConfig {
    TerrainStreamerConfig {
        view_distance_m: 400.0,
        lod_distances_m: [40.0, 80.0, 160.0, 320.0],
        hysteresis_m: 8.0,
        max_in_flight: 16,
        max_loads_per_update: 16,
        max_unloads_per_update: 16,
        max_resident_pages: 64,
        max_resident_bytes: 1024 * 1024,
        max_ring_radius: 16,
        failed_retry_updates: 2,
        ..TerrainStreamerConfig::default()
    }
}

fn drain_streamer<S: TerrainPageSource>(
    streamer: &mut TerrainStreamer<S>,
    camera: [f32; 2],
    updates: usize,
) -> Vec<TerrainStreamEvent<S::Page>> {
    let mut events = Vec::new();
    for _ in 0..updates {
        events.extend(streamer.update(camera[0], camera[1]));
    }
    events
}

#[test]
fn streamer_loads_ring_and_tracks_stats() {
    let mut config = test_config();
    config.view_distance_m = 80.0;
    let source = SyncTerrainPageSource::new(TestLoader, 32);
    let mut streamer = TerrainStreamer::new(source, config, 64.0)
        .expect("streamer")
        .with_chunk_bounds(ChunkBounds::square(4));
    let events = drain_streamer(&mut streamer, [32.0, 32.0], 6);
    let loaded = events
        .iter()
        .filter(|event| matches!(event, TerrainStreamEvent::Loaded { .. }))
        .count();
    assert!(loaded > 0);
    assert_eq!(streamer.stats().resident_pages, 4);
    assert_eq!(streamer.stats().desired_pages, 4);
    assert_eq!(streamer.stats().in_flight, 0);
    assert!(!streamer.stats().over_budget);
    for chunk in [
        ChunkCoord::new(0, 0),
        ChunkCoord::new(1, 0),
        ChunkCoord::new(0, 1),
        ChunkCoord::new(1, 1),
    ] {
        assert!(
            streamer.resident_page_key(chunk).is_some(),
            "chunk {chunk:?}"
        );
    }
}

#[test]
fn streamer_respects_page_budget() {
    let mut config = test_config();
    config.max_resident_pages = 2;
    config.max_resident_bytes = 4096;
    let source = SyncTerrainPageSource::new(TestLoader, 32);
    let mut streamer = TerrainStreamer::new(source, config, 64.0)
        .expect("streamer")
        .with_chunk_bounds(ChunkBounds::square(8));
    drain_streamer(&mut streamer, [32.0, 32.0], 8);
    assert!(streamer.stats().resident_pages <= 2);
    assert!(!streamer.stats().over_budget);
}

#[test]
fn lod_hysteresis_avoids_demotion_inside_band() {
    let config = TerrainStreamerConfig {
        lod_distances_m: [100.0, 200.0, 400.0, 800.0],
        hysteresis_m: 20.0,
        ..TerrainStreamerConfig::default()
    };
    assert_eq!(lod_for_distance(&config, 99.0), 0);
    assert_eq!(lod_for_distance(&config, 100.5), 1);
    assert_eq!(lod_for_distance(&config, 900.0), 4);
    // A LOD 0 page survives until the camera passes its band plus hysteresis.
    assert_eq!(lod_with_hysteresis(&config, 110.0, Some(0)), 0);
    assert_eq!(lod_with_hysteresis(&config, 125.0, Some(0)), 1);
    // Upgrades happen immediately.
    assert_eq!(lod_with_hysteresis(&config, 95.0, Some(1)), 0);
    assert_eq!(lod_with_hysteresis(&config, 150.0, None), 1);
}

#[test]
fn streamer_upgrades_a_resident_chunk_without_rebuild() {
    let source = SyncTerrainPageSource::new(TestLoader, 64);
    let mut streamer = TerrainStreamer::new(source, test_config(), 64.0)
        .expect("streamer")
        .with_chunk_bounds(ChunkBounds::square(8));
    drain_streamer(&mut streamer, [32.0, 32.0], 8);
    let original = streamer
        .resident_page_key(ChunkCoord::new(0, 0))
        .expect("chunk 0 loaded");
    assert_eq!(original.lod, 0);
    let events = drain_streamer(&mut streamer, [200.0, 32.0], 24);
    let upgraded = streamer
        .resident_page_key(ChunkCoord::new(0, 0))
        .expect("chunk 0 still resident");
    assert!(upgraded.lod > 0, "expected a coarser LOD, got {upgraded:?}");
    assert!(events
        .iter()
        .any(|event| matches!(event, TerrainStreamEvent::Upgraded { .. })));
    assert!(streamer.stats().upgrades_total > 0);
}

#[test]
fn streamer_survives_missing_pages_and_retries() {
    let source = SyncTerrainPageSource::new(FailingLoader, 16);
    let mut streamer = TerrainStreamer::new(source, test_config(), 64.0)
        .expect("streamer")
        .with_chunk_bounds(ChunkBounds::square(2));
    let events = drain_streamer(&mut streamer, [32.0, 32.0], 8);
    assert!(events
        .iter()
        .any(|event| matches!(event, TerrainStreamEvent::Failed { .. })));
    assert!(streamer.stats().failures_total > 0);
    assert_eq!(streamer.stats().resident_pages, 0);
    assert!(streamer.stats().requests_total > 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_worker_source_delivers_pages() {
    let source = NativeTerrainPageSource::new(TestLoader, 2);
    let mut config = test_config();
    config.view_distance_m = 32.0;
    let mut streamer = TerrainStreamer::new(source, config, 64.0)
        .expect("streamer")
        .with_chunk_bounds(ChunkBounds::square(1));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut loaded = 0usize;
    while Instant::now() < deadline && loaded == 0 {
        let events = streamer.update(32.0, 32.0);
        loaded += events
            .iter()
            .filter(|event| matches!(event, TerrainStreamEvent::Loaded { .. }))
            .count();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(loaded, 1);
    assert_eq!(streamer.stats().resident_pages, 1);
    assert_eq!(
        streamer
            .resident_page_key(ChunkCoord::new(0, 0))
            .unwrap()
            .lod,
        0
    );
}

#[test]
fn streamer_configuration_is_validated() {
    let mut config = test_config();
    config.lod_distances_m = [100.0, 90.0, 200.0, 300.0];
    assert!(config.validate().is_err());
    let mut config = test_config();
    config.max_resident_pages = 0;
    assert!(config.validate().is_err());
    let mut config = test_config();
    config.lod_bias = 9.0;
    assert!(config.validate().is_err());
}

#[test]
fn disk_cache_roundtrips_height_and_layer_pages_with_checksums() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let key = TerrainPageKey::new(ChunkCoord::new(0, 0), 0);
    let height = builder
        .build_height_page(key.chunk, key.lod)
        .expect("height");
    let layer = builder.build_layer_page(key.chunk, key.lod).expect("layer");
    let dir = temp_dir("disk-cache");
    let disk = TerrainPageDisk::new(&dir, TerrainDiskConfig::default());

    assert!(disk.try_read_height(key).expect("miss").is_none());
    let stored = disk.store_height(&height).expect("store height");
    assert!(stored > 0);
    assert_eq!(&*disk.try_read_height(key).expect("hit").unwrap(), &height);
    assert_eq!(disk.stats().hits, 1);
    assert_eq!(disk.stats().misses, 1);

    let stored = disk.store_layer(&layer).expect("store layer");
    assert!(stored > 0);
    assert_eq!(
        &*disk.try_read_layer(key).expect("layer hit").unwrap(),
        &layer
    );
    assert!(disk.stats().cached_pages() >= 2);
    assert!(disk.stats().bytes_written > 0);

    let fresh = TerrainPageDisk::new(&dir, TerrainDiskConfig::default());
    assert_eq!(
        &*fresh.try_read_height(key).expect("fresh").unwrap(),
        &height
    );
    assert_eq!(&*fresh.try_read_layer(key).expect("fresh").unwrap(), &layer);
    assert!(fresh.stats().bytes_read > 0);
    assert_eq!(
        read_baked_height_page(&dir, key.chunk, key.lod).unwrap(),
        height
    );
    assert_eq!(
        read_baked_layer_page(&dir, key.chunk, key.lod).unwrap(),
        layer
    );

    let height_path = disk.height_path(key);
    let mut bytes = fs::read(&height_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x5A;
    fs::write(&height_path, &bytes).unwrap();
    let corrupt = TerrainPageDisk::new(&dir, TerrainDiskConfig::default());
    assert!(corrupt.try_read_height(key).is_err());
    assert!(corrupt.stats().errors >= 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bake_writes_all_height_and_layer_pages_atomically() {
    let manifest = sample_manifest();
    let dir = temp_dir("bake");
    let chunks = terrain_chunks_dir(dir.join("terrain.rterrain"));
    let report = bake_manifest_pages(
        &manifest,
        &chunks,
        TerrainBakeOptions {
            max_lod: Some(0),
            include_layers: true,
            max_pages: 64,
        },
    )
    .expect("bake");
    assert_eq!(report.height_pages, 4);
    assert_eq!(report.layer_pages, 4);
    assert!(report.height_bytes > 0 && report.layer_bytes > 0);
    let height = read_baked_height_page(&chunks, ChunkCoord::new(1, 1), 0).expect("height");
    let layer = read_baked_layer_page(&chunks, ChunkCoord::new(1, 1), 0).expect("layer");
    assert_eq!(height.chunk, ChunkCoord::new(1, 1));
    assert_eq!(layer.layer_count as usize, manifest.layers.len());
    assert_eq!(
        layer.weights.len(),
        height.grid() * height.grid() * manifest.layers.len()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn sculpt_operations_are_bounded_and_deterministic() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let mut page = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("page");
    let center = [32.0f32, 32.0f32];
    let raise = TerrainSculptStroke::raise(center[0], center[1], 8.0, 2.0);
    let mut a = page.clone();
    let mut b = page.clone();
    assert_eq!(
        sculpt_height_page(&mut a, &raise).expect("raise"),
        sculpt_height_page(&mut b, &raise).expect("raise")
    );
    assert_eq!(a, b, "sculpt must be deterministic");
    let index = (page.halo as usize + 32) * page.grid() + page.halo as usize + 32;
    assert!(a.heights[index] > page.heights[index]);
    let before = a
        .height_m_at(page.halo as usize + 32, page.halo as usize + 32)
        .unwrap();
    let lower = TerrainSculptStroke::lower(center[0], center[1], 8.0, 1.0);
    sculpt_height_page(&mut a, &lower).expect("lower");
    let after = a
        .height_m_at(page.halo as usize + 32, page.halo as usize + 32)
        .unwrap();
    assert!((before - after - 1.0).abs() < 0.02);

    let smooth = TerrainSculptStroke::smooth(center[0], center[1], 16.0, 0.5);
    let mut c = page.clone();
    let mut d = page.clone();
    sculpt_height_page(&mut c, &smooth).expect("smooth");
    sculpt_height_page(&mut d, &smooth).expect("smooth");
    assert_eq!(c, d);
    let flatten = TerrainSculptStroke::flatten(center[0], center[1], 16.0, 4.0, 0.75);
    sculpt_height_page(&mut c, &flatten).expect("flatten");
    assert!(
        c.height_m_at(page.halo as usize + 32, page.halo as usize + 32)
            .unwrap()
            > 0.0
    );

    let mut invalid = raise;
    invalid.radius_m = 0.0;
    assert!(sculpt_height_page(&mut page, &invalid).is_err());
    let mut invalid = raise;
    invalid.strength = f32::NAN;
    assert!(sculpt_height_page(&mut page, &invalid).is_err());
    assert!(matches!(raise.mode, TerrainSculptMode::Raise));
}

#[test]
fn paint_weights_are_normalized_and_persist_atomically() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let mut page = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer");
    let before = page
        .weights_at(page.halo as usize + 32, page.halo as usize + 32)
        .unwrap();
    let mut a = page.clone();
    let mut b = page.clone();
    assert!(paint_layer_page(&mut a, 32.0, 32.0, 8.0, 1, 0.8).expect("paint") > 0);
    assert!(paint_layer_page(&mut b, 32.0, 32.0, 8.0, 1, 0.8).expect("paint") > 0);
    assert_eq!(a, b, "paint must be deterministic");
    let after = a
        .weights_at(page.halo as usize + 32, page.halo as usize + 32)
        .unwrap();
    assert!(after[1] > before[1]);
    assert!((after.iter().sum::<f32>() - 1.0).abs() < 1.0e-4);
    let raw = a
        .raw_weights_at(page.halo as usize + 32, page.halo as usize + 32)
        .unwrap();
    assert_eq!(raw.iter().map(|value| *value as u32).sum::<u32>(), 255);

    assert!(paint_layer_page(&mut a, 32.0, 32.0, 8.0, 9, 0.5).is_err());
    assert!(paint_layer_page(&mut a, 32.0, 32.0, 8.0, 0, 2.0).is_err());

    let dir = temp_dir("paint-persist");
    let height = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("height");
    let mut sculpted = height.clone();
    let stroke = TerrainSculptStroke::raise(16.0, 16.0, 4.0, 1.0);
    let height_path = dir.join("sculpt.rth");
    let layer_path = dir.join("paint.rtw");
    sculpt_height_page_to_path(&height_path, &mut sculpted, &stroke).expect("sculpt write");
    assert_eq!(read_height_page(&height_path).unwrap(), sculpted);
    paint_layer_page_to_path(&layer_path, &mut page, 16.0, 16.0, 4.0, 1, 0.5).expect("paint write");
    assert_eq!(read_layer_page(&layer_path).unwrap(), page);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn disk_sculpt_and_paint_update_the_cache() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let key = TerrainPageKey::new(ChunkCoord::new(0, 0), 0);
    let height = builder
        .build_height_page(key.chunk, key.lod)
        .expect("height");
    let layer = builder.build_layer_page(key.chunk, key.lod).expect("layer");
    let dir = temp_dir("disk-edit");
    let disk = TerrainPageDisk::new(&dir, TerrainDiskConfig::default());
    disk.store_height(&height).unwrap();
    disk.store_layer(&layer).unwrap();
    let stroke = TerrainSculptStroke::raise(20.0, 20.0, 6.0, 1.5);
    assert!(disk.sculpt_height(key, &stroke).unwrap() > 0);
    let sculpted = disk.try_read_height(key).unwrap().unwrap();
    assert_ne!(&*sculpted, &height);
    assert!(disk.paint_layer(key, 20.0, 20.0, 6.0, 1, 0.7).unwrap() > 0);
    let painted = disk.try_read_layer(key).unwrap().unwrap();
    assert_ne!(&*painted, &layer);
    let _ = fs::remove_dir_all(dir);
}

struct PanicLoader;

impl TerrainPageLoader for PanicLoader {
    type Page = TestPage;

    fn load(&self, _key: TerrainPageKey) -> Result<Self::Page, String> {
        panic!("worker boom")
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_worker_survives_loader_panics_and_errors() {
    use std::sync::mpsc;

    let source = NativeTerrainPageSource::new(PanicLoader, 2);
    let mut source = source;
    assert!(source.request(TerrainPageKey::new(ChunkCoord::new(0, 0), 0)));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut message = None;
    while Instant::now() < deadline {
        for load in source.poll() {
            message = Some(load.result.err().unwrap_or_default());
        }
        if message.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(message.unwrap_or_default().contains("panicked"));
    assert_eq!(source.in_flight(), 0);
    drop(source);

    let (tx, rx) = mpsc::channel();
    let failing = NativeTerrainPageSource::new(FailingLoader, 2);
    let _ = tx.send(failing);
    drop(rx);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_worker_generation_order_is_deterministic() {
    let run = || {
        let source = NativeTerrainPageSource::new(TestLoader, 4);
        let mut source = source;
        let keys: Vec<TerrainPageKey> = (0..16)
            .map(|index| TerrainPageKey::new(ChunkCoord::new(index % 4, index / 4), 0))
            .collect();
        for key in &keys {
            assert!(source.request(*key));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut results = std::collections::BTreeMap::new();
        while results.len() < keys.len() && Instant::now() < deadline {
            for load in source.poll() {
                results.insert(load.key, load.result.expect("page"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(source);
        results
    };
    let first = run();
    let second = run();
    assert_eq!(first, second);
    assert_eq!(first.len(), 16);
}

#[test]
fn page_builder_seed_changes_surface_and_matches_core_generator() {
    let manifest = sample_manifest();
    let builder = TerrainPageBuilder::new(manifest.clone()).expect("builder");
    let other = TerrainPageBuilder::new_with_seed(manifest, 123).expect("other builder");
    let a = builder
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("a");
    let b = other
        .build_height_page(ChunkCoord::new(0, 0), 0)
        .expect("b");
    assert_ne!(a.heights, b.heights);
    let field = a.to_height_field().expect("field");
    let sample = field.sample_surface(20.5, 30.5);
    assert!(sample.height_m.is_finite());
    assert!(sample.normal[1] > 0.0);
}

#[test]
fn version1_manifest_migrates_to_root_region_model() {
    let mut json = serde_json::to_value(sample_manifest()).unwrap();
    json["schema_version"] = serde_json::json!(1);
    json["regions"] = serde_json::json!([]);
    json["procedural_surface"] = serde_json::json!(false);
    json["region_model"] = serde_json::json!(false);
    let migrated = TerrainManifest::from_json_str(&serde_json::to_string(&json).unwrap()).unwrap();
    assert_eq!(migrated.schema_version, TERRAIN_MANIFEST_SCHEMA_VERSION);
    assert!(migrated.procedural_surface);
    assert!(migrated.region_model);
    assert_eq!(migrated.regions.len(), 1);
    assert!(migrated.regions[0].is_default);
    assert_eq!(migrated.regions[0].bounds.max_x, migrated.size_m);
    assert_eq!(migrated.authored_chunks().len(), 4);
}

#[test]
fn empty_region_owns_no_pages_and_split_moves_ownership_without_duplication() {
    let mut manifest = sample_manifest();
    manifest.region_model = true;
    manifest.procedural_surface = false;
    let region = manifest.ensure_default_region("Main");
    manifest.regions[0].pages.push(TerrainRegionPage {
        chunk_x: 0,
        chunk_z: 0,
        lod: 0,
        height_checksum: 1,
        layer_checksum: None,
        height_bytes: 100,
        layer_bytes: 0,
        revision: 1,
    });
    manifest.validate().unwrap();
    assert_eq!(manifest.authored_chunks().len(), 1);

    let split = split_region_at(&mut manifest, region, 'x', 64.0, "East").unwrap();
    manifest.validate().unwrap();
    assert_eq!(split.created.bounds.min_x, 64.0);
    assert_eq!(manifest.region(region).unwrap().pages.len(), 1);
    assert!(manifest
        .region(split.created.uuid)
        .unwrap()
        .pages
        .is_empty());
    assert_eq!(manifest.all_region_pages().count(), 1);

    let merge = merge_regions(&mut manifest, region, &[split.created.uuid]).unwrap();
    manifest.validate().unwrap();
    assert_eq!(merge.removed.len(), 1);
    assert_eq!(manifest.all_region_pages().count(), 1);
    assert_eq!(manifest.regions.len(), 1);
}

#[test]
fn empty_region_has_no_canvas_and_authored_pages_cover_only_their_chunks() {
    let mut manifest = sample_manifest();
    // A legacy world keeps streaming the whole grid.
    assert_eq!(manifest.canvas_chunks().len(), 4);

    manifest.region_model = true;
    manifest.procedural_surface = false;
    let region = manifest.ensure_default_region("Main");
    assert!(manifest.regions[0].pages.is_empty());
    assert!(
        manifest.canvas_chunks().is_empty(),
        "an empty region costs zero pages, render work and collision"
    );

    // A region covering one chunk renders only that chunk once authored.
    manifest.region_mut(region).unwrap().bounds =
        TerrainRegionBounds::new(64.0, 64.0, 128.0, 128.0);
    manifest.validate().unwrap();
    assert!(manifest.canvas_chunks().is_empty());
    assert!(manifest
        .region_canvas_chunks(manifest.region(region).unwrap())
        .contains(&ChunkCoord::new(1, 1)));
    manifest
        .region_mut(region)
        .unwrap()
        .pages
        .push(TerrainRegionPage {
            chunk_x: 1,
            chunk_z: 1,
            lod: 0,
            ..TerrainRegionPage::default()
        });
    let canvas = manifest.canvas_chunks();
    assert_eq!(canvas.len(), 1);
    assert!(canvas.contains(&ChunkCoord::new(1, 1)));

    // Hidden regions do not render their canvas.
    manifest.region_mut(region).unwrap().visible = false;
    assert!(manifest.canvas_chunks().is_empty());
}

#[test]
fn region_resize_and_move_reassign_or_orphan_pages_deterministically() {
    let mut manifest = sample_manifest();
    manifest.region_model = true;
    let left = manifest.ensure_default_region("Left");
    manifest.regions[0].bounds = TerrainRegionBounds::new(0.0, 0.0, 64.0, 128.0);
    manifest.regions.push(TerrainRegionRecord {
        uuid: uuid::Uuid::from_u128(7),
        name: "Right".to_string(),
        bounds: TerrainRegionBounds::new(64.0, 0.0, 128.0, 128.0),
        ordinal: 1,
        ..TerrainRegionRecord::default()
    });
    manifest.regions[0].pages.push(TerrainRegionPage {
        chunk_x: 0,
        chunk_z: 0,
        lod: 0,
        ..TerrainRegionPage::default()
    });
    manifest.validate().unwrap();
    let change = resize_region(
        &mut manifest,
        left,
        TerrainRegionBounds::new(0.0, 0.0, 16.0, 128.0),
    )
    .unwrap();
    assert!(
        change.orphaned_pages.is_empty(),
        "a chunk overlapping the resized region keeps its page"
    );
    assert!(manifest.region(left).unwrap().page(0, 0, 0).is_some());

    let moved = move_region(&mut manifest, left, 56.0, 0.0);
    assert!(moved.is_err(), "overlap with Right must be rejected");
}

#[test]
fn preset_previews_are_real_png_files_and_deterministic() {
    let dir = temp_dir("preview");
    let first = render_and_cache_preview(&dir, "crater", 128).unwrap();
    let second = render_and_cache_preview(&dir, "crater", 128).unwrap();
    assert_eq!(first.preview.hash, second.preview.hash);
    assert!(first.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(first.png_path.is_file());
    assert_eq!(first.png_path, second.png_path);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn fill_layer_page_sets_normalized_weights_inside_bounds_only() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let mut page = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer page");
    let untouched_index = (3 * page.grid() + 3) * page.layer_count as usize;
    let untouched_before =
        page.weights[untouched_index..untouched_index + page.layer_count as usize].to_vec();
    let bounds = TerrainRegionBounds::new(16.0, 16.0, 48.0, 32.0);
    let outcome = fill_layer_page(&mut page, 1, 1.0, Some(&bounds)).expect("fill");
    assert!(outcome.samples_evaluated > 0);
    assert_eq!(outcome.samples_evaluated, 33 * 17);
    assert!(outcome.samples_changed > 0);

    let inside_x = ((32.0 - page.origin_x) / page.step_m).round() as usize;
    let inside_z = ((24.0 - page.origin_z) / page.step_m).round() as usize;
    let weights = page.weights_at(inside_x, inside_z).expect("inside weights");
    assert!((weights[0]).abs() <= 1.0e-4, "{weights:?}");
    assert!((weights[1] - 1.0).abs() <= 1.0e-4, "{weights:?}");
    assert!((weights.iter().sum::<f32>() - 1.0).abs() <= 1.0e-5);

    let untouched_after =
        page.weights[untouched_index..untouched_index + page.layer_count as usize].to_vec();
    assert_eq!(
        untouched_before, untouched_after,
        "samples outside the fill bounds must not change"
    );

    let mut repeated = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer page");
    fill_layer_page(&mut repeated, 1, 1.0, Some(&bounds)).expect("repeated fill");
    assert_eq!(page.to_bytes().unwrap(), repeated.to_bytes().unwrap());
    assert!(fill_layer_page(&mut page, 2, 1.0, None).is_err());
    assert!(fill_layer_page(&mut page, 0, f32::NAN, None).is_err());
}

#[test]
fn fill_layer_page_brush_uses_a_hard_radius_and_stays_deterministic() {
    let builder = TerrainPageBuilder::new(sample_manifest()).expect("builder");
    let mut page = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer page");
    let stroke = TerrainBrushStroke {
        center_x: 32.0,
        center_z: 32.0,
        radius_m: 8.0,
        strength: 1.0,
        mode: TerrainBrushMode::Raise,
        ..TerrainBrushStroke::default()
    };
    let far_x = ((2.0 - page.origin_x) / page.step_m).round() as usize;
    let far_z = ((2.0 - page.origin_z) / page.step_m).round() as usize;
    let far_before = page.weights_at(far_x, far_z).unwrap();
    let outcome = fill_layer_page_brush(&mut page, &stroke, 0, 1.0).expect("fill brush");
    assert!(outcome.samples_evaluated > 0);
    assert!(outcome.samples_changed > 0);
    let center_x = ((32.0 - page.origin_x) / page.step_m).round() as usize;
    let center_z = ((32.0 - page.origin_z) / page.step_m).round() as usize;
    let center = page.weights_at(center_x, center_z).unwrap();
    assert!((center[0] - 1.0).abs() <= 1.0e-4, "{center:?}");
    assert_eq!(far_before, page.weights_at(far_x, far_z).unwrap());

    let mut repeated = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer page");
    fill_layer_page_brush(&mut repeated, &stroke, 0, 1.0).expect("repeated fill");
    assert_eq!(page.to_bytes().unwrap(), repeated.to_bytes().unwrap());

    let mut half = builder
        .build_layer_page(ChunkCoord::new(0, 0), 0)
        .expect("layer page");
    fill_layer_page_brush(&mut half, &stroke, 0, 0.25).expect("partial fill");
    let partial = half.weights_at(center_x, center_z).unwrap();
    assert!(
        (partial.iter().sum::<f32>() - 1.0).abs() <= 1.0e-5,
        "{partial:?}"
    );
    assert!(partial[0] < 1.0, "{partial:?}");
}

#[test]
fn region_split_by_points_accepts_terrain_local_polygon_and_lasso() {
    let mut manifest = sample_manifest();
    manifest.region_model = true;
    let region = manifest.ensure_default_region("West");
    let points = vec![[8.0, 8.0], [40.0, 8.0], [40.0, 24.0], [8.0, 24.0]];
    let split = split_region_by_points(&mut manifest, region, points.clone(), false, "Selected")
        .expect("polygon split");
    manifest.validate().expect("valid polygon split");
    assert_eq!(
        split.created.bounds,
        TerrainRegionBounds::new(8.0, 0.0, 128.0, 128.0)
    );
    assert_eq!(
        &split.created.shape,
        &TerrainRegionShape::Polygon {
            points: points.clone()
        }
    );
    assert_eq!(
        manifest.region(split.remainder).unwrap().bounds,
        TerrainRegionBounds::new(0.0, 0.0, 8.0, 128.0)
    );
    assert!(split.created.is_empty());

    let mut lasso_manifest = sample_manifest();
    lasso_manifest.region_model = true;
    let lasso_region = lasso_manifest.ensure_default_region("Field");
    let lasso_points = vec![[4.0, 4.0], [30.0, 6.0], [26.0, 44.0], [6.0, 40.0]];
    let lasso = split_region_by_points(
        &mut lasso_manifest,
        lasso_region,
        lasso_points.clone(),
        true,
        "Lasso",
    )
    .expect("lasso split");
    assert!(matches!(
        lasso.created.shape,
        TerrainRegionShape::Lasso { ref points } if *points == lasso_points
    ));

    let mut edge = sample_manifest();
    edge.region_model = true;
    let edge_region = edge.ensure_default_region("Edge");
    let edge_split = split_region_by_points(
        &mut edge,
        edge_region,
        vec![[0.0, 8.0], [40.0, 8.0], [40.0, 24.0], [0.0, 24.0]],
        true,
        "Edge Lasso",
    )
    .expect("edge-touching lasso split");
    assert_eq!(
        edge_split.created.bounds,
        TerrainRegionBounds::new(0.0, 8.0, 128.0, 128.0),
        "the blocked X edge must fall back to the interior Z axis"
    );

    let mut invalid = sample_manifest();
    invalid.region_model = true;
    let invalid_region = invalid.ensure_default_region("Bounds");
    assert!(split_region_by_points(
        &mut invalid,
        invalid_region,
        vec![[-1.0, 4.0], [20.0, 4.0], [20.0, 20.0]],
        false,
        "Outside",
    )
    .is_err());
}
