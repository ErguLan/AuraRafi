//! Bounded entity-light collection shared by the CPU and GPU scene paths.

use glam::{Mat4, Vec3};
use raf_core::scene::{LightKind, SceneGraph};

use crate::cluster_lighting::{
    build_cluster_frame, ClusterCandidate, ClusterTier, MAX_HERO_LIGHTS,
};

pub const MAX_ENTITY_LIGHTS: usize = MAX_HERO_LIGHTS;

/// Frame-ready local lights.
///
/// Hero lights own four vec4 words each: `[position.xyz, range]`,
/// `[color.rgb, intensity]`, `[direction.xyz, kind]` and
/// `[inner_cos, outer_cos, falloff, 0]`. Clustered candidates carry the same
/// four-vec4 record in [`Self::cluster`] and are only evaluated near the
/// cluster that contains the shaded position.
#[derive(Debug, Clone)]
pub struct EntityLightFrame {
    pub words: [[f32; 4]; MAX_ENTITY_LIGHTS * 4],
    pub count: u32,
    pub cluster: crate::cluster_lighting::ClusterLightFrame,
    /// Bounded local spot shadow atlas for this frame. Hero and clustered
    /// records carry the slot in `cone.w` (slot + 1; zero means unshadowed).
    pub local_shadows: Option<std::sync::Arc<crate::local_shadow_frame::LocalShadowFrame>>,
}

impl Default for EntityLightFrame {
    fn default() -> Self {
        Self {
            words: [[0.0; 4]; MAX_ENTITY_LIGHTS * 4],
            count: 0,
            cluster: Default::default(),
            local_shadows: None,
        }
    }
}

impl EntityLightFrame {
    pub fn is_empty(&self) -> bool {
        self.count == 0 && self.cluster.is_empty()
    }

    /// Additional diffuse contribution from local lights at a world position.
    ///
    /// Every sample evaluates the bounded hero list. When the position maps to
    /// a cluster, at most `max_per_cluster` extra candidates are evaluated, so
    /// one sample never exceeds 16 + 12 lights. A position outside the cluster
    /// grid keeps the hero lights only.
    ///
    /// CPU approximation: the cluster is selected from the sample position
    /// alone. A triangle spanning several clusters can therefore miss a
    /// clustered light whose sphere only touches the unselected region; the
    /// hero list still covers the globally strongest lights. Spot lights are
    /// culled as their full range sphere and the cone is applied per sample.
    pub fn shade(&self, normal: Vec3, position: Vec3) -> f32 {
        if self.count == 0 && self.cluster.is_empty() {
            return 0.0;
        }
        let n = normal.normalize_or_zero();
        let mut result = 0.0;
        let hero_count = (self.count as usize).min(MAX_ENTITY_LIGHTS);
        for index in 0..hero_count {
            let base = index * 4;
            result += shade_record(
                &self.words[base..base + 4],
                n,
                position,
                self.local_shadows.as_deref(),
            );
        }
        let Some(grid) = self.cluster.grid else {
            return result;
        };
        let Some(cluster) = grid.cluster_index_at(position) else {
            return result;
        };
        let max = grid.max_per_cluster as usize;
        let Some(count) = self.cluster.cluster_counts.get(cluster).copied() else {
            return result;
        };
        let start = cluster * max;
        for slot in 0..(count as usize).min(max) {
            let Some(candidate) = self.cluster.cluster_indices.get(start + slot) else {
                break;
            };
            let Some(record) = self.cluster.lights.get(*candidate as usize) else {
                continue;
            };
            result += shade_record(record, n, position, self.local_shadows.as_deref());
        }
        result
    }
}

fn shade_record(
    record: &[[f32; 4]],
    n: Vec3,
    position: Vec3,
    local_shadows: Option<&crate::local_shadow_frame::LocalShadowFrame>,
) -> f32 {
    let [px, py, pz, range] = record[0];
    let [r, g, b, intensity] = record[1];
    let [dx, dy, dz, kind] = record[2];
    let [inner_cos, outer_cos, falloff, _] = record[3];
    let to_light = Vec3::new(px, py, pz) - position;
    let distance_sq = to_light.length_squared();
    if distance_sq <= 1e-8 || range <= 0.0 {
        return 0.0;
    }
    let distance = distance_sq.sqrt();
    if distance > range {
        return 0.0;
    }
    let attenuation = (1.0 - distance / range).clamp(0.0, 1.0).powf(falloff.max(1.0));
    let direction = to_light / distance;
    let mut diffuse = n.dot(direction).max(0.0);
    if kind > 0.5 {
        let spot_cos = (-direction).dot(Vec3::new(dx, dy, dz).normalize_or_zero());
        diffuse *= smoothstep(outer_cos, inner_cos, spot_cos);
    }
    if let Some(atlas) = local_shadows.filter(|_| record[3][3] >= 1.0 && diffuse > 0.) {
        let slot = if kind > 0.5 {
            (record[3][3] as u32).saturating_sub(1)
        } else {
            crate::local_shadow_frame::point_face(-direction)
        };
        diffuse *= atlas.visibility(slot, position, n);
    }
    let luminance = r * 0.2126 + g * 0.7152 + b * 0.0722;
    diffuse * attenuation * intensity * luminance
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if (edge1 - edge0).abs() <= f32::EPSILON {
        return f32::from(value >= edge1);
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

struct PendingLight {
    uuid: uuid::Uuid,
    influence: f32,
    center: Vec3,
    record: [[f32; 4]; 4],
    radius: f32,
}

/// Shadow slot carried in `cone.w` (slot + 1, zero for unshadowed lights).
fn shadow_slot_for(
    local_shadows: Option<&crate::local_shadow_frame::LocalShadowFrame>,
    uuid: uuid::Uuid,
) -> Option<u32> {
    let atlas = local_shadows?;
    atlas
        .lights
        .iter()
        .find(|light| light.uuid == uuid)
        .map(|light| light.slot)
}

fn light_record(
    position: Vec3,
    world: Mat4,
    light: &raf_core::scene::SceneLight,
    shadow_slot: Option<u32>,
) -> [[f32; 4]; 4] {
    let color = light.color_linear();
    let direction = -world.z_axis.truncate().normalize_or_zero();
    let (kind, inner_cos, outer_cos) = if light.kind == LightKind::Spot {
        (
            1.0,
            light.inner_cone_degrees.to_radians().cos(),
            light.outer_cone_degrees.to_radians().cos(),
        )
    } else {
        // Point lights ignore the cone words; keep them valid for the
        // shared uniform validator.
        (0.0, 1.0, 1.0)
    };
    [
        [position.x, position.y, position.z, light.range],
        [color[0], color[1], color[2], light.intensity],
        [direction.x, direction.y, direction.z, kind],
        [
            inner_cos,
            outer_cos,
            2.0,
            shadow_slot.map_or(0.0, |slot| slot as f32 + 1.0),
        ],
    ]
}

/// Choose at most [`MAX_ENTITY_LIGHTS`] hero lights, then split the remaining
/// candidates into the bounded cluster grid.
///
/// Ordering is influence descending with a stable node-UUID tie-break, so two
/// frames with the same authored lights select the same heroes regardless of
/// scene iteration order. Baked lights are owned by the future lightmap/probe
/// pass and never enter the dynamic frame.
pub fn collect_entity_lights(
    scene: &SceneGraph,
    view: Mat4,
    projection: Mat4,
    focus: Vec3,
    tier: ClusterTier,
    local_shadows: Option<&crate::local_shadow_frame::LocalShadowFrame>,
) -> EntityLightFrame {
    let mut pending = Vec::new();
    for (id, node) in scene.iter() {
        let Some(light) = node.light.as_ref() else {
            continue;
        };
        if !light.enabled || light.baked || light.intensity <= 0.0 || light.range <= 0.0 {
            continue;
        }
        let world = scene.world_matrix(id);
        let position = world.transform_point3(Vec3::ZERO);
        if !position.is_finite() {
            continue;
        }
        let distance = position.distance(focus);
        let influence = light.intensity * light.range / (1.0 + distance * distance);
        if !influence.is_finite() {
            continue;
        }
        pending.push(PendingLight {
            uuid: node.uuid,
            influence,
            center: position,
            record: light_record(
                position,
                world,
                light,
                shadow_slot_for(local_shadows, node.uuid),
            ),
            radius: light.range,
        });
    }
    pending.sort_by(|a, b| {
        b.influence
            .total_cmp(&a.influence)
            .then_with(|| a.uuid.cmp(&b.uuid))
    });

    let mut frame = EntityLightFrame::default();
    let hero_count = pending.len().min(MAX_ENTITY_LIGHTS);
    for (index, light) in pending.iter().take(hero_count).enumerate() {
        let base = index * 4;
        frame.words[base..base + 4].copy_from_slice(&light.record);
        frame.count += 1;
    }

    let remaining = &pending[hero_count..];
    if !remaining.is_empty() && view.is_finite() && projection.is_finite() {
        let candidates: Vec<ClusterCandidate> = remaining
            .iter()
            .map(|light| ClusterCandidate {
                record: light.record,
                center: light.center,
                radius: light.radius,
            })
            .collect();
        frame.cluster = build_cluster_frame(tier, view, projection, &candidates);
    }
    frame
}

#[cfg(test)]
mod lighting_tests {
    use super::*;
    use crate::cluster_lighting::{ClusterTier, MAX_CLUSTER_CANDIDATES};
    use raf_core::scene::{SceneGraph, SceneLight};
    use uuid::Uuid;

    fn camera() -> (Mat4, Mat4, Vec3) {
        let eye = Vec3::new(0.0, 0.0, 4.0);
        (
            Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y),
            Mat4::perspective_rh(60f32.to_radians(), 16.0 / 9.0, 0.1, 1000.0),
            eye,
        )
    }

    fn point_light(color: [u8; 3], range: f32) -> SceneLight {
        SceneLight {
            color,
            range,
            ..SceneLight::default()
        }
    }

    fn scene_with_lights(count: usize, baked_at: Option<usize>) -> SceneGraph {
        let mut scene = SceneGraph::new();
        for index in 0..count {
            let id = scene.add_root(&format!("Light {index}"));
            let node = scene.get_mut(id).expect("light node");
            node.uuid = Uuid::from_u128(0x100 + index as u128);
            let mut light = point_light([index as u8, 0, 0], 12.0);
            light.baked = baked_at == Some(index);
            node.light = Some(light);
        }
        scene
    }

    fn srgb(channel: u8) -> f32 {
        let value = f32::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    #[test]
    fn lighting_contract_accepts_sixteen_and_rejects_seventeen() {
        use raf_agb::product::FrameUniforms;
        let record = [
            [1.0, 2.0, 3.0, 12.0],
            [0.9, 0.7, 0.4, 2.5],
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 2.0, 0.0],
        ];
        let mut uniforms = FrameUniforms::default();
        for index in 0..MAX_ENTITY_LIGHTS {
            let base = index * 4;
            uniforms.entity_lights[base..base + 4].copy_from_slice(&record);
        }
        uniforms.entity_light_counts[0] = MAX_ENTITY_LIGHTS as f32;
        assert!(uniforms.validate_entity_lights().is_ok());
        uniforms.entity_light_counts[0] = MAX_ENTITY_LIGHTS as f32 + 1.0;
        assert!(matches!(
            uniforms.validate_entity_lights(),
            Err(raf_agb::Error::Invalid(_))
        ));
    }

    #[test]
    fn hero_and_cluster_split_keeps_sixteen_heroes() {
        let (view, projection, eye) = camera();
        let scene = scene_with_lights(20, None);
        let frame = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);

        assert_eq!(frame.count as usize, MAX_ENTITY_LIGHTS);
        assert_eq!(frame.cluster.lights.len(), 4);
        assert_eq!(frame.cluster.stats.candidate_count, 4);
        assert!(frame.cluster.stats.candidate_overflow == 0);
        assert!(!frame.cluster.cluster_counts.is_empty());
    }

    #[test]
    fn seventeen_lights_never_exceed_the_hero_table() {
        let (view, projection, eye) = camera();
        let scene = scene_with_lights(17, None);
        let frame = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);

        assert_eq!(frame.count as usize, MAX_ENTITY_LIGHTS);
        assert_eq!(frame.cluster.lights.len(), 1);
        assert_eq!(frame.words.len(), MAX_ENTITY_LIGHTS * 4);
    }

    #[test]
    fn baked_lights_are_excluded_from_the_runtime_frame() {
        let (view, projection, eye) = camera();
        let scene = scene_with_lights(2, Some(0));
        let frame = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);

        assert_eq!(frame.count, 1);
        assert!(frame.cluster.is_empty());
        assert_eq!(frame.words[1][0], srgb(1));
    }

    #[test]
    fn uuid_tie_break_is_stable_and_ordered() {
        let (view, projection, eye) = camera();
        let scene = scene_with_lights(17, None);
        let first = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);
        let second = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);

        assert_eq!(first.words, second.words);
        assert_eq!(first.cluster.lights, second.cluster.lights);
        // Equal influence, so the lowest UUIDs become heroes in UUID order.
        for index in 0..MAX_ENTITY_LIGHTS {
            assert!((first.words[index * 4 + 1][0] - srgb(index as u8)).abs() <= 1e-6);
        }
        assert_eq!(first.cluster.lights.len(), 1);
        assert!((first.cluster.lights[0][1][0] - srgb(16)).abs() <= 1e-6);
    }

    #[test]
    fn clustered_shading_never_exceeds_hero_plus_cluster_bounds() {
        let (view, projection, eye) = camera();
        let scene = scene_with_lights(MAX_CLUSTER_CANDIDATES + MAX_ENTITY_LIGHTS, None);
        let frame = collect_entity_lights(&scene, view, projection, eye, ClusterTier::High, None);

        assert_eq!(frame.count as usize, MAX_ENTITY_LIGHTS);
        assert_eq!(frame.cluster.lights.len(), MAX_CLUSTER_CANDIDATES);
        assert!(frame.cluster.stats.candidate_overflow == 0);
        let max = frame.cluster.grid.unwrap().max_per_cluster as usize;
        assert!(frame
            .cluster
            .cluster_counts
            .iter()
            .all(|count| *count as usize <= max));
        // A sample at the grid centre must still produce a finite bounded sum.
        let shade = frame.shade(Vec3::Y, Vec3::ZERO);
        assert!(shade.is_finite());
    }
}
