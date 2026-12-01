//! Versioned `.rafnav` project document and bounded codec.
//!
//! The navigation crate stays free of file-system policy. This module only
//! defines the document shape and a deterministic, bounded byte codec. Hosts
//! (`raf_runtime`, `raf_editor`) resolve the project-relative path with
//! `raf_assets::asset_paths` and write the returned bytes atomically.
//!
//! Envelope layout (little-endian):
//!
//! ```text
//! 0..8    magic "RAFNAV1\0"
//! 8..12   format version (u32)
//! 12..16  payload length (u32)
//! 16..24  FNV-1a 64 checksum of the payload
//! 24..32  reserved (u64, must be zero)
//! 32..    RON payload
//! ```

use serde::{Deserialize, Serialize};

use crate::bake::NavDataSet;
use crate::error::{NavError, NavResult};
use crate::traffic::LaneGraph;

pub const RAFNAV_FORMAT_VERSION: u32 = 1;
pub const RAFNAV_MAGIC: [u8; 8] = *b"RAFNAV1\0";
pub const RAFNAV_HEADER_BYTES: usize = 32;
/// Hard cap for one navigation document. Larger worlds should split into
/// multiple `.rafnav` files instead of raising this limit.
pub const MAX_NAV_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_NAV_DOCUMENT_PROFILES: usize = 64;
pub const MAX_NAV_DOCUMENT_TILES: usize = 262_144;
pub const MAX_NAV_DOCUMENT_POLYGONS: usize = 4_000_000;

/// One project navigation asset: baked navmesh tiles, bake settings and the
/// authored traffic graph. Simpler than a chunked format and sufficient for
/// bounded worlds; a future version can add per-tile chunks without changing
/// the envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavProjectDocument {
    pub version: u32,
    pub data: NavDataSet,
    pub traffic: LaneGraph,
}

impl NavProjectDocument {
    pub fn new(data: NavDataSet, traffic: LaneGraph) -> Self {
        Self {
            version: RAFNAV_FORMAT_VERSION,
            data,
            traffic,
        }
    }

    pub fn tiles(&self) -> usize {
        self.data.tile_count()
    }

    pub fn polygons(&self) -> usize {
        self.data.polygon_count()
    }

    pub fn revision(&self) -> u64 {
        self.data
            .meshes
            .iter()
            .map(|mesh| mesh.revision)
            .max()
            .unwrap_or(0)
    }

    pub fn is_baked(&self) -> bool {
        !self.data.meshes.is_empty()
    }

    /// Explicit invalidation used when source geometry changes. The traffic
    /// graph is authoring data and survives navmesh invalidation.
    pub fn invalidate_bake(&mut self) {
        self.data.clear_bake();
    }

    /// Deterministic content hash over the RON payload (not the envelope).
    pub fn content_hash(&self) -> Result<String, String> {
        let payload = ron::ser::to_string(self)
            .map_err(|error| format!("Cannot serialize navigation document: {error}"))?;
        Ok(checksum_label(fnv1a64(payload.as_bytes())))
    }

    pub fn validate(&self) -> NavResult<()> {
        if self.version != RAFNAV_FORMAT_VERSION {
            return Err(NavError::InvalidRequest(format!(
                "unsupported .rafnav version {} (expected {})",
                self.version, RAFNAV_FORMAT_VERSION
            )));
        }
        if self.data.meshes.len() > MAX_NAV_DOCUMENT_PROFILES {
            return Err(NavError::InvalidRequest(format!(
                "navigation document exceeds the {MAX_NAV_DOCUMENT_PROFILES} profile budget"
            )));
        }
        let tiles = self.data.tile_count();
        if tiles > MAX_NAV_DOCUMENT_TILES {
            return Err(NavError::InvalidRequest(format!(
                "navigation document exceeds the {MAX_NAV_DOCUMENT_TILES} tile budget"
            )));
        }
        let polygons = self.data.polygon_count();
        if polygons > MAX_NAV_DOCUMENT_POLYGONS {
            return Err(NavError::InvalidRequest(format!(
                "navigation document exceeds the {MAX_NAV_DOCUMENT_POLYGONS} polygon budget"
            )));
        }
        for mesh in &self.data.meshes {
            mesh.profile.validate()?;
            mesh.settings.validate()?;
            if !mesh.bounds.min.is_finite() || !mesh.bounds.max.is_finite() {
                return Err(NavError::InvalidRequest(
                    "navigation document contains non-finite mesh bounds".into(),
                ));
            }
            if let Some(tile) = mesh.tiles.values().find(|tile| {
                !tile.bounds.min.is_finite()
                    || !tile.bounds.max.is_finite()
                    || !tile.cell_size.is_finite()
                    || tile.cells_x == 0
                    || tile.cells_z == 0
            }) {
                return Err(NavError::InvalidRequest(format!(
                    "navigation tile ({}, {}) is invalid",
                    tile.coord.x, tile.coord.z
                )));
            }
        }
        self.traffic.validate()?;
        Ok(())
    }
}

/// Serializes one document into the bounded `.rafnav` envelope.
pub fn encode_document(document: &NavProjectDocument) -> Result<Vec<u8>, String> {
    document.validate().map_err(|error| error.to_string())?;
    let payload = ron::ser::to_string(document)
        .map_err(|error| format!("Cannot serialize navigation document: {error}"))?;
    let payload = payload.into_bytes();
    if payload.len() > MAX_NAV_DOCUMENT_BYTES {
        return Err(format!(
            "navigation document is {} bytes; the limit is {} bytes",
            payload.len(),
            MAX_NAV_DOCUMENT_BYTES
        ));
    }
    let mut output = Vec::with_capacity(RAFNAV_HEADER_BYTES + payload.len());
    output.extend_from_slice(&RAFNAV_MAGIC);
    output.extend_from_slice(&RAFNAV_FORMAT_VERSION.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&fnv1a64(&payload).to_le_bytes());
    output.extend_from_slice(&0u64.to_le_bytes());
    output.extend_from_slice(&payload);
    Ok(output)
}

/// Decodes and validates one `.rafnav` document. Rejects bad magic, version,
/// length, reserved bytes, checksum, budget overruns and malformed RON.
pub fn decode_document(bytes: &[u8]) -> Result<NavProjectDocument, String> {
    if bytes.len() < RAFNAV_HEADER_BYTES {
        return Err("navigation asset is shorter than its 32-byte header".into());
    }
    if bytes.len() > RAFNAV_HEADER_BYTES + MAX_NAV_DOCUMENT_BYTES {
        return Err(format!(
            "navigation asset exceeds the {} byte limit",
            MAX_NAV_DOCUMENT_BYTES
        ));
    }
    if bytes[0..8] != RAFNAV_MAGIC {
        return Err("navigation asset magic is invalid".into());
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if version != RAFNAV_FORMAT_VERSION {
        return Err(format!(
            "navigation asset version {version} is not supported (expected {RAFNAV_FORMAT_VERSION})"
        ));
    }
    let payload_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    if payload_len > MAX_NAV_DOCUMENT_BYTES {
        return Err("navigation asset payload length exceeds the limit".into());
    }
    if bytes.len() != RAFNAV_HEADER_BYTES + payload_len {
        return Err(format!(
            "navigation asset length mismatch: header says {payload_len} payload bytes, file has {}",
            bytes.len().saturating_sub(RAFNAV_HEADER_BYTES)
        ));
    }
    let expected = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let reserved = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
    if reserved != 0 {
        return Err("navigation asset reserved header bytes must be zero".into());
    }
    let payload = &bytes[RAFNAV_HEADER_BYTES..];
    let actual = fnv1a64(payload);
    if actual != expected {
        return Err(format!(
            "navigation asset checksum mismatch: expected {}, got {}",
            checksum_label(expected),
            checksum_label(actual)
        ));
    }
    let text = std::str::from_utf8(payload)
        .map_err(|error| format!("navigation asset payload is not UTF-8: {error}"))?;
    let document: NavProjectDocument = ron::de::from_str(text)
        .map_err(|error| format!("navigation asset payload is not valid RON: {error}"))?;
    if document.version != version {
        return Err("navigation document version disagrees with its envelope".into());
    }
    document.validate().map_err(|error| error.to_string())?;
    Ok(document)
}

/// Envelope checksum for a byte payload.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn checksum_label(checksum: u64) -> String {
    format!("fnv1a64:{checksum:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;
    use crate::traffic::{CrossingId, LaneId, RightOfWay, SignalId, SignalPhase};
    use glam::Vec3;

    fn sample_document() -> NavProjectDocument {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let mut traffic = LaneGraph::new();
        let lane = traffic
            .try_add_lane(
                vec![Vec3::new(-6.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0)],
                3.5,
                12.0,
            )
            .unwrap();
        let crossing = traffic
            .try_add_crossing(Vec3::ZERO, 4.0, 6.0, None)
            .unwrap();
        let signal = traffic
            .try_add_signal(vec![
                SignalPhase::green("green", 8.0, vec![lane]),
                SignalPhase::yellow("yellow", 2.0, vec![lane]),
                SignalPhase::all_red("red", 1.0),
                SignalPhase::pedestrian("walk", 6.0, crossing),
            ])
            .unwrap();
        traffic
            .try_set_crossing_signal(crossing, Some(signal))
            .unwrap();
        let intersection = traffic
            .try_add_intersection(Vec3::ZERO, 4.0, RightOfWay::Signal)
            .unwrap();
        traffic
            .try_connect(lane, lane, Some(intersection), 4.0)
            .unwrap();
        NavProjectDocument::new(data, traffic)
    }

    #[test]
    fn document_roundtrip_is_deterministic_and_preserves_traffic() {
        let document = sample_document();
        let first = encode_document(&document).unwrap();
        let second = encode_document(&document).unwrap();
        assert_eq!(first, second);
        let decoded = decode_document(&first).unwrap();
        assert_eq!(decoded, document);
        assert_eq!(decoded.data.mesh(NavProfileId(0)).unwrap().tile_count(), 16);
        assert_eq!(decoded.traffic.lane_count(), 1);
        assert_eq!(decoded.traffic.signal_count(), 1);
        assert_eq!(decoded.traffic.crossing_count(), 1);
        assert_eq!(decoded.traffic.intersection_count(), 1);
        assert_eq!(decoded.traffic.lane(LaneId(1)).unwrap().speed_limit, 12.0);
        assert_eq!(decoded.traffic.signal(SignalId(1)).unwrap().phases.len(), 4);
        assert_eq!(
            decoded.traffic.crossing(CrossingId(1)).unwrap().signal,
            Some(SignalId(1))
        );
        assert_eq!(
            decoded.content_hash().unwrap(),
            document.content_hash().unwrap()
        );
    }

    #[test]
    fn tampered_or_truncated_assets_are_rejected() {
        let document = sample_document();
        let mut bytes = encode_document(&document).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        assert!(decode_document(&bytes).unwrap_err().contains("checksum"));
        let truncated = &bytes[..bytes.len() - 4];
        assert!(decode_document(truncated).unwrap_err().contains("length"));
        assert!(decode_document(b"not a nav asset").is_err());
    }

    #[test]
    fn invalidated_bake_keeps_traffic_authoring() {
        let mut document = sample_document();
        document.invalidate_bake();
        assert!(!document.is_baked());
        assert_eq!(document.traffic.lane_count(), 1);
        assert_eq!(document.traffic.signal_count(), 1);
        assert_eq!(document.traffic.crossing_count(), 1);
    }

    #[test]
    fn signal_and_lane_validation_rejects_invalid_authoring() {
        let mut graph = LaneGraph::new();
        assert!(graph
            .try_add_lane(vec![Vec3::ZERO, Vec3::ZERO], 3.5, 12.0)
            .is_err());
        assert!(graph
            .try_add_lane(vec![Vec3::ZERO, Vec3::X], 0.0, 12.0)
            .is_err());
        assert!(graph
            .try_add_lane(vec![Vec3::ZERO, Vec3::X], 3.5, 0.0)
            .is_err());
        let lane = graph
            .try_add_lane(vec![Vec3::ZERO, Vec3::X * 10.0], 3.5, 12.0)
            .unwrap();
        assert!(graph
            .try_add_signal(vec![SignalPhase::green("bad", 0.01, vec![lane])])
            .is_err());
        assert!(graph
            .try_add_signal(vec![SignalPhase::green("missing", 5.0, vec![LaneId(99)])])
            .is_err());
        assert!(graph.try_add_crossing(Vec3::ZERO, 0.0, 4.0, None).is_err());
    }
}
