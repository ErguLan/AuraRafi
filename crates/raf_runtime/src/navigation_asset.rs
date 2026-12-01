//! Project-relative `.rafnav` persistence.
//!
//! Confinement and atomic writes come from `raf_assets::asset_paths`; the
//! document codec and versioning live in `raf_navigation::persist`. Every load
//! is bounded before decoding so a corrupted or huge file cannot allocate
//! without limit.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use raf_assets::asset_paths::{
    content_hash_file, normalize_reference, resolve_under_project, write_atomic,
};
use raf_navigation::persist::{
    checksum_label, decode_document, encode_document, fnv1a64, MAX_NAV_DOCUMENT_BYTES,
};
use raf_navigation::NavProjectDocument;
use serde::{Deserialize, Serialize};

pub const NAV_ASSET_EXTENSION: &str = "rafnav";
/// Deterministic auto-discovery order used by the runtime when a project has a
/// navigation asset but no explicit reference.
pub const NAV_ASSET_DISCOVERY: &[&str] = &[
    "navigation/main.rafnav",
    "navigation/nav.rafnav",
    "main.rafnav",
];

/// Cheap filesystem stat. Cache probes compare `bytes` and `modified_millis`
/// before re-reading and hashing the whole file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavAssetStat {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified_millis: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavAssetStamp {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified_millis: Option<u64>,
    /// `fnv1a64:` hash of the complete file, used as the cache key.
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavAssetRead {
    pub reference: String,
    pub stamp: NavAssetStamp,
    /// Hash of the RON payload only, independent from the envelope.
    pub document_hash: String,
    pub document: NavProjectDocument,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavAssetReport {
    pub reference: String,
    pub path: PathBuf,
    pub bytes: usize,
    pub hash: String,
    pub document_hash: String,
    pub version: u32,
    pub profiles: usize,
    pub tiles: usize,
    pub polygons: usize,
    pub revision: u64,
    pub traffic_lanes: usize,
    pub traffic_signals: usize,
    pub traffic_crossings: usize,
    pub overwritten: bool,
}

pub fn normalize_nav_reference(reference: &str) -> Result<String, String> {
    let normalized = normalize_reference(reference)?;
    if !normalized.to_ascii_lowercase().ends_with(".rafnav") {
        return Err(format!(
            "Navigation assets must use the .{NAV_ASSET_EXTENSION} extension: '{reference}'"
        ));
    }
    Ok(normalized)
}

pub fn resolve_nav_asset(project_root: &Path, reference: &str) -> Result<PathBuf, String> {
    let normalized = normalize_nav_reference(reference)?;
    resolve_under_project(project_root, &normalized)
}

/// Looks for a conventional navigation asset without scanning unbounded
/// directories. The explicit `navigation/main.rafnav` path wins, then the first
/// sorted `.rafnav` file inside `assets/navigation`.
pub fn default_persisted_reference(project_root: &Path) -> Option<String> {
    for candidate in NAV_ASSET_DISCOVERY {
        if resolve_nav_asset(project_root, candidate)
            .map(|path| path.is_file())
            .unwrap_or(false)
        {
            return Some((*candidate).to_string());
        }
    }
    let directory = project_root.join("assets").join("navigation");
    let mut names: Vec<String> = fs::read_dir(directory)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            if path.extension().and_then(|value| value.to_str())? != NAV_ASSET_EXTENSION {
                return None;
            }
            path.file_name()
                .and_then(|value| value.to_str())
                .map(|name| format!("navigation/{name}"))
        })
        .collect();
    names.sort();
    names.into_iter().next()
}

fn modified_millis(metadata: &fs::Metadata) -> Option<u64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
}

/// Reads only file metadata. This is safe to call on an explicit load without
/// re-reading a multi-megabyte asset.
pub fn stat_nav_asset(
    project_root: &Path,
    reference: &str,
) -> Result<Option<NavAssetStat>, String> {
    let path = resolve_nav_asset(project_root, reference)?;
    if !path.is_file() {
        return Ok(None);
    }
    let metadata = fs::metadata(&path)
        .map_err(|error| format!("Cannot inspect '{}': {error}", path.display()))?;
    if metadata.len() == 0 {
        return Err(format!("Navigation asset '{}' is empty", path.display()));
    }
    if metadata.len() > (MAX_NAV_DOCUMENT_BYTES as u64) + 32 {
        return Err(format!(
            "Navigation asset '{}' exceeds the {} byte limit",
            path.display(),
            MAX_NAV_DOCUMENT_BYTES
        ));
    }
    Ok(Some(NavAssetStat {
        path,
        bytes: metadata.len(),
        modified_millis: modified_millis(&metadata),
    }))
}

/// Reads file metadata plus the whole-file content hash. Use this for explicit
/// command reporting; runtime cache probes should use [`stat_nav_asset`].
pub fn probe_nav_asset(
    project_root: &Path,
    reference: &str,
) -> Result<Option<NavAssetStamp>, String> {
    let Some(stat) = stat_nav_asset(project_root, reference)? else {
        return Ok(None);
    };
    let hash = content_hash_file(&stat.path)?;
    Ok(Some(NavAssetStamp {
        path: stat.path,
        bytes: stat.bytes,
        modified_millis: stat.modified_millis,
        hash,
    }))
}

pub fn read_nav_asset(project_root: &Path, reference: &str) -> Result<NavAssetRead, String> {
    let normalized = normalize_nav_reference(reference)?;
    let Some(stamp) = probe_nav_asset(project_root, &normalized)? else {
        return Err(format!("Navigation asset '{normalized}' was not found"));
    };
    let metadata = fs::metadata(&stamp.path)
        .map_err(|error| format!("Cannot inspect '{}': {error}", stamp.path.display()))?;
    if metadata.len() > (MAX_NAV_DOCUMENT_BYTES as u64) + 32 {
        return Err("Navigation asset exceeds the byte limit".into());
    }
    let mut file = fs::File::open(&stamp.path)
        .map_err(|error| format!("Cannot open '{}': {error}", stamp.path.display()))?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.by_ref()
        .take((MAX_NAV_DOCUMENT_BYTES as u64) + 33)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read '{}': {error}", stamp.path.display()))?;
    let document = decode_document(&bytes)?;
    let document_hash = document.content_hash()?;
    Ok(NavAssetRead {
        reference: normalized,
        stamp,
        document_hash,
        document,
    })
}

/// Encodes and atomically writes a navigation document. Existing files are
/// protected unless `overwrite` is true.
pub fn write_nav_asset(
    project_root: &Path,
    reference: &str,
    document: &NavProjectDocument,
    overwrite: bool,
) -> Result<NavAssetReport, String> {
    let normalized = normalize_nav_reference(reference)?;
    let path = resolve_nav_asset(project_root, &normalized)?;
    if path.exists() && !overwrite {
        return Err(format!(
            "Navigation asset '{normalized}' already exists; pass overwrite=true to replace it"
        ));
    }
    let bytes = encode_document(document)?;
    let hash = checksum_label(fnv1a64(&bytes));
    let document_hash = document.content_hash()?;
    let overwritten = path.exists();
    write_atomic(&path, &bytes)?;
    Ok(NavAssetReport {
        reference: normalized,
        path,
        bytes: bytes.len(),
        hash,
        document_hash,
        version: document.version,
        profiles: document.data.profile_count(),
        tiles: document.tiles(),
        polygons: document.polygons(),
        revision: document.revision(),
        traffic_lanes: document.traffic.lane_count(),
        traffic_signals: document.traffic.signal_count(),
        traffic_crossings: document.traffic.crossing_count(),
        overwritten,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use raf_navigation::{
        bake, AgentProfile, BakeSettings, LaneGraph, NavDataSet, NavProfileId, NavSourceGeometry,
        SignalPhase,
    };

    fn temp_project() -> PathBuf {
        let root = std::env::temp_dir().join(format!("rafnav-asset-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("assets/navigation")).unwrap();
        root
    }

    fn document() -> NavProjectDocument {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 4.0, 4.0);
        let data: NavDataSet =
            bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let mut traffic = LaneGraph::new();
        let lane = traffic
            .try_add_lane(vec![Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0)], 3.5, 12.0)
            .unwrap();
        traffic
            .try_add_signal(vec![SignalPhase::green("green", 5.0, vec![lane])])
            .unwrap();
        NavProjectDocument::new(data, traffic)
    }

    #[test]
    fn writes_reads_and_probes_a_confined_asset() {
        let root = temp_project();
        let document = document();
        let report = write_nav_asset(&root, "navigation/world.rafnav", &document, false).unwrap();
        assert_eq!(report.tiles, 4);
        assert!(!report.overwritten);
        assert!(write_nav_asset(&root, "navigation/world.rafnav", &document, false).is_err());
        let probe = probe_nav_asset(&root, "navigation/world.rafnav")
            .unwrap()
            .unwrap();
        assert_eq!(probe.bytes, report.bytes as u64);
        let read = read_nav_asset(&root, "navigation/world.rafnav").unwrap();
        assert_eq!(read.document, document);
        assert_eq!(read.document_hash, report.document_hash);
        assert_eq!(read.document.traffic.lane_count(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn traversal_and_absolute_paths_are_rejected() {
        let root = temp_project();
        assert!(write_nav_asset(&root, "../escape.rafnav", &document(), false).is_err());
        assert!(write_nav_asset(&root, "C:/escape.rafnav", &document(), false).is_err());
        assert!(write_nav_asset(&root, "navigation/world.ron", &document(), false).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovery_is_deterministic() {
        let root = temp_project();
        assert!(default_persisted_reference(&root).is_none());
        write_nav_asset(&root, "navigation/main.rafnav", &document(), false).unwrap();
        assert_eq!(
            default_persisted_reference(&root).as_deref(),
            Some("navigation/main.rafnav")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
