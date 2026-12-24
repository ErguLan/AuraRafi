//! Shared surface identity and radial deformation contract.
//!
//! Explosions and other radial effects can query meshes and terrain regions
//! through one identity type. Terrain remains a quantized height field and
//! meshes remain mesh data; this module only standardizes target identity and
//! the deformation request so owners can apply it to their own representation.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// High-level owner of a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceTargetKind {
    TerrainRegion,
    Mesh,
}

/// Stable identity shared by queries, events and deformation reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurfaceTargetId {
    pub kind: SurfaceTargetKind,
    /// Terrain root node UUID for terrain targets; owning scene node UUID for meshes.
    pub owner_uuid: Uuid,
    /// Region UUID for terrain targets; mesh node UUID for meshes.
    pub target_uuid: Uuid,
}

impl SurfaceTargetId {
    pub fn terrain(owner_uuid: Uuid, region_uuid: Uuid) -> Self {
        Self {
            kind: SurfaceTargetKind::TerrainRegion,
            owner_uuid,
            target_uuid: region_uuid,
        }
    }

    pub fn mesh(owner_uuid: Uuid, mesh_uuid: Uuid) -> Self {
        Self {
            kind: SurfaceTargetKind::Mesh,
            owner_uuid,
            target_uuid: mesh_uuid,
        }
    }
}

/// One surface hit produced by a common query.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceHit {
    pub target: SurfaceTargetId,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub distance_m: f32,
}

/// Radial deformation mode. Terrain applies `amount_m` as a signed height
/// delta; meshes may interpret it as displacement along their normals.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadialDeformKind {
    Raise,
    Lower,
    Flatten,
}

/// Renderer-agnostic radial deformation request.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RadialDeform {
    pub center: [f32; 3],
    pub radius_m: f32,
    pub amount_m: f32,
    pub falloff_power: f32,
    pub kind: RadialDeformKind,
    pub flatten_height_m: f32,
    /// Hard cap on affected samples for terrain owners.
    pub max_samples: usize,
}

impl Default for RadialDeform {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0, 0.0],
            radius_m: 1.0,
            amount_m: 0.0,
            falloff_power: 2.0,
            kind: RadialDeformKind::Raise,
            flatten_height_m: 0.0,
            max_samples: 65_536,
        }
    }
}

impl RadialDeform {
    pub fn validate(&self) -> Result<(), String> {
        if !self.center.iter().all(|value| value.is_finite())
            || self.center[0].abs() > 1_000_000.0
            || self.center[1].abs() > 1_000_000.0
            || self.center[2].abs() > 1_000_000.0
        {
            return Err("Radial deform center must be finite.".to_string());
        }
        if !self.radius_m.is_finite() || self.radius_m <= 0.0 {
            return Err("Radial deform radius must be finite and positive.".to_string());
        }
        if !self.amount_m.is_finite() || self.amount_m.abs() > 32_768.0 {
            return Err("Radial deform amount must be finite and within ±32768.".to_string());
        }
        if !self.falloff_power.is_finite() || !(0.1..=16.0).contains(&self.falloff_power) {
            return Err(
                "Radial deform falloff power must be finite and within 0.1..=16.".to_string(),
            );
        }
        if !self.flatten_height_m.is_finite() || self.flatten_height_m.abs() > 32_768.0 {
            return Err(
                "Radial deform flatten height must be finite and within ±32768.".to_string(),
            );
        }
        if self.max_samples == 0 || self.max_samples > 4_000_000 {
            return Err("Radial deform max_samples must be within 1..=4000000.".to_string());
        }
        Ok(())
    }

    pub fn weight_at(&self, x: f32, z: f32) -> f32 {
        if !x.is_finite() || !z.is_finite() {
            return 0.0;
        }
        let dx = x - self.center[0];
        let dz = z - self.center[2];
        let distance = (dx * dx + dz * dz).sqrt();
        if distance > self.radius_m {
            return 0.0;
        }
        let t = (1.0 - distance / self.radius_m).clamp(0.0, 1.0);
        t.powf(self.falloff_power)
    }

    pub fn solve_height(&self, current_height_m: f32, x: f32, z: f32) -> f32 {
        let weight = self.weight_at(x, z);
        match self.kind {
            RadialDeformKind::Raise => current_height_m + self.amount_m * weight,
            RadialDeformKind::Lower => current_height_m - self.amount_m * weight,
            RadialDeformKind::Flatten => {
                current_height_m + (self.flatten_height_m - current_height_m) * weight
            }
        }
    }
}

/// Contract implemented by every deformable surface owner.
pub trait SurfaceDeformTarget {
    fn surface_target(&self) -> SurfaceTargetId;
    fn raycast_surface(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance_m: f32,
    ) -> Option<SurfaceHit>;
    fn apply_radial_deform(&mut self, deform: &RadialDeform)
        -> Result<SurfaceDeformReport, String>;
}

/// Compact result shared by terrain and mesh owners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceDeformReport {
    pub target: SurfaceTargetId,
    pub samples_evaluated: usize,
    pub samples_changed: usize,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub warnings: Vec<String>,
}
