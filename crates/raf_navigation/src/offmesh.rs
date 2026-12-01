//! Off-mesh traversals (jumps, ladders, doors) authored as data and resolved
//! to polygon pairs during bake.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::config::{NavProfileId, PolyRef};
use crate::navmesh::NavMesh;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OffMeshLinkId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OffMeshLinkKind {
    Jump,
    Ladder,
    Door,
    Custom(u16),
}

/// Authored off-mesh link. Empty `profiles` means every profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffMeshLinkSpec {
    pub start: Vec3,
    pub end: Vec3,
    pub bidirectional: bool,
    pub cost: f32,
    /// Maximum distance from each endpoint to the navmesh when resolving.
    pub radius: f32,
    pub kind: OffMeshLinkKind,
    pub profiles: Vec<NavProfileId>,
    pub enabled: bool,
}

impl OffMeshLinkSpec {
    pub fn jump(start: Vec3, end: Vec3) -> Self {
        Self {
            start,
            end,
            bidirectional: true,
            cost: 1.0,
            radius: 1.0,
            kind: OffMeshLinkKind::Jump,
            profiles: Vec::new(),
            enabled: true,
        }
    }

    pub fn ladder(start: Vec3, end: Vec3) -> Self {
        Self {
            kind: OffMeshLinkKind::Ladder,
            cost: 2.0,
            ..Self::jump(start, end)
        }
    }

    pub fn applies_to(&self, profile: NavProfileId) -> bool {
        self.profiles.is_empty() || self.profiles.contains(&profile)
    }
}

/// Resolved link stored on a navmesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavOffMeshLink {
    pub id: OffMeshLinkId,
    pub spec_index: usize,
    pub from: PolyRef,
    pub to: PolyRef,
    pub start: Vec3,
    pub end: Vec3,
    pub bidirectional: bool,
    pub cost: f32,
    pub kind: OffMeshLinkKind,
    pub enabled: bool,
}

impl NavMesh {
    /// Resolves authored links against the polygons currently loaded. Unresolved
    /// endpoints are skipped and described in `warnings`.
    pub(crate) fn resolve_offmesh_links(
        &mut self,
        specs: &[OffMeshLinkSpec],
        warnings: &mut Vec<String>,
    ) {
        self.offmesh_links.clear();
        for (spec_index, spec) in specs.iter().enumerate() {
            if !spec.enabled || !spec.applies_to(self.profile.id) {
                continue;
            }
            if !spec.cost.is_finite() || spec.cost < 0.0 {
                warnings.push(format!(
                    "off-mesh link {spec_index} has invalid cost and was skipped"
                ));
                continue;
            }
            let start = self.nearest_point(spec.start, spec.radius.max(0.0));
            let end = self.nearest_point(spec.end, spec.radius.max(0.0));
            let (Some(start), Some(end)) = (start, end) else {
                warnings.push(format!(
                    "off-mesh link {spec_index} endpoints are outside the navmesh"
                ));
                continue;
            };
            if start.poly == end.poly && start.position.distance(end.position) < 0.05 {
                warnings.push(format!(
                    "off-mesh link {spec_index} collapses onto one polygon and was skipped"
                ));
                continue;
            }
            self.offmesh_links.push(NavOffMeshLink {
                id: OffMeshLinkId(spec_index as u32),
                spec_index,
                from: start.poly,
                to: end.poly,
                start: spec.start,
                end: spec.end,
                bidirectional: spec.bidirectional,
                cost: spec.cost,
                kind: spec.kind,
                enabled: true,
            });
        }
        self.rebuild_indexes();
    }

    pub fn offmesh_link(&self, id: OffMeshLinkId) -> Option<&NavOffMeshLink> {
        self.offmesh_links.iter().find(|link| link.id == id)
    }

    /// Re-resolves links after a local tile rebuild or a streaming change.
    /// Unresolved links are disabled until geometry returns.
    pub fn refresh_offmesh_links(&mut self) {
        for index in 0..self.offmesh_links.len() {
            let (start, end) = {
                let link = &self.offmesh_links[index];
                (link.start, link.end)
            };
            // A local tile rebuild can renumber polygons even when the tile
            // still exists, so always re-resolve both endpoints.
            if let Some(point) = self.nearest_point(start, 2.0) {
                self.offmesh_links[index].from = point.poly;
            }
            if let Some(point) = self.nearest_point(end, 2.0) {
                self.offmesh_links[index].to = point.poly;
            }
            let valid = self.polygon(self.offmesh_links[index].from).is_some()
                && self.polygon(self.offmesh_links[index].to).is_some();
            self.offmesh_links[index].enabled = valid;
        }
        self.rebuild_indexes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;
    use crate::path::{PathOptions, PathPointKind, PathStatus};

    #[test]
    fn jump_link_connects_disconnected_islands() {
        let settings = BakeSettings::new(0.4, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::new(-5.0, 0.0, 0.0), 2.0, 2.0);
        geometry.add_ground_plane(Vec3::new(5.0, 0.0, 0.0), 2.0, 2.0);
        let spec = OffMeshLinkSpec {
            radius: 1.5,
            ..OffMeshLinkSpec::jump(Vec3::new(-2.5, 0.0, 0.0), Vec3::new(2.5, 0.0, 0.0))
        };
        let without = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let start = Vec3::new(-5.0, 0.0, 0.0);
        let goal = Vec3::new(5.0, 0.0, 0.0);
        let options = PathOptions {
            snap_distance: 0.8,
            ..PathOptions::default()
        };
        assert_ne!(
            without
                .mesh(profile.id)
                .unwrap()
                .find_path_with(start, goal, &options)
                .status,
            PathStatus::Complete
        );

        let data = bake(
            &settings,
            std::slice::from_ref(&profile),
            &geometry,
            &[spec],
        )
        .unwrap();
        let nav = data.mesh(profile.id).unwrap();
        assert_eq!(nav.offmesh_links.len(), 1);
        let path = nav.find_path_with(start, goal, &options);
        assert_eq!(path.status, PathStatus::Complete, "{path:?}");
        assert!(path
            .points
            .iter()
            .any(|point| point.kind == PathPointKind::OffMeshStart));
        assert!(path
            .points
            .iter()
            .any(|point| point.kind == PathPointKind::OffMeshEnd));
        let reverse = nav.find_path_with(goal, start, &options);
        assert_eq!(reverse.status, PathStatus::Complete, "{reverse:?}");
    }
}
