//! Conservative visibility for retained world packets. The camera can move
//! without rebuilding geometry. Shadows and screen-space paints never use it.
use super::{Batch, ResourcePatch, Workload};
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::cell::Cell;
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Bounds {
    center: Vec3,
    half: Vec3,
}

impl Bounds {
    fn from_extents(min: Vec3, max: Vec3) -> Self {
        Self {
            center: (min + max) * 0.5,
            half: (max - min) * 0.5,
        }
    }

    fn outside(self, planes: &[Vec4; 6]) -> bool {
        planes.iter().any(|p| {
            let normal = p.truncate();
            let radius = normal.abs().dot(self.half);
            let error = (normal.abs().dot(self.center.abs()) + p.w.abs() + radius + 1.0) * 1e-5;
            normal.dot(self.center) + p.w + radius < -error
        })
    }
}

struct Entry {
    world: Option<Bounds>,
    hidden: Cell<bool>,
}

pub(super) struct Visibility(Vec<Entry>, Vec<[Vec3; 3]>);

/// Only solid, double-sided triangles can prove coverage independently of
/// face winding. Keep a bounded set for dense packets, never UI or masks.
fn blockers(work: &Workload) -> Vec<[Vec3; 3]> {
    if work.batches.len() < 64 {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for batch in &work.batches {
        if batch.mode != crate::DrawMode::SceneTwoSided {
            continue;
        }
        let Some(instance) = work.instances.get(batch.instances.start as usize) else {
            continue;
        };
        if instance.raster_kind & 255 != 0 {
            continue;
        }
        let material = ((instance.raster_kind >> 16) & 255) as usize;
        if material > 0
            && work
                .materials
                .get(material)
                .is_none_or(|m| m.params[3] != 0.)
        {
            continue;
        }
        let matrix = Mat4::from_cols_array_2d(&instance.transform);
        if matrix.row(3) != Vec4::W {
            continue;
        }
        let count = batch
            .indices
            .as_ref()
            .map_or(batch.vertices.len(), |r| r.len());
        for base in (0..count / 3).take(12) {
            let tri = std::array::from_fn(|i| {
                let offset = base * 3 + i;
                let index = batch.indices.as_ref().map_or_else(
                    || batch.vertices.start as usize + offset,
                    |r| work.indices[r.start as usize + offset] as usize,
                );
                let v = work.vertices[index];
                matrix.transform_point3(Vec3::from_array(v.position))
            });
            candidates.push(tri);
            if candidates.len() == 48 {
                return candidates;
            }
        }
    }
    candidates
}

fn occlusion_planes(triangle: [Vec3; 3], camera: Mat4, inset: f32) -> Option<[Vec4; 4]> {
    let clip = triangle.map(|p| camera * p.extend(1.));
    if clip
        .iter()
        .any(|p| !p.is_finite() || p.w <= 0.001 || p.z <= 0. || p.z >= p.w)
    {
        return None;
    }
    let [a, b, c] = clip.map(|p| p.truncate() / p.w);
    let area = (b - a).truncate().perp_dot((c - a).truncate());
    if area.abs() < 0.15 {
        return None;
    }
    let edge = |u: Vec2, v: Vec2| {
        let n = (v - u).perp().normalize_or_zero() * area.signum();
        camera.transpose() * Vec4::new(n.x, n.y, 0., -n.dot(u) - inset)
    };
    Some([
        edge(a.truncate(), b.truncate()),
        edge(b.truncate(), c.truncate()),
        edge(c.truncate(), a.truncate()),
        camera.row(2) - camera.row(3) * (a.z.max(b.z).max(c.z) + 0.0001),
    ])
}

fn covered(bounds: Bounds, planes: &[Vec4; 4]) -> bool {
    planes.iter().rev().all(|p| {
        let n = p.truncate();
        let radius = n.abs().dot(bounds.half);
        let error = (n.abs().dot(bounds.center.abs()) + p.w.abs() + radius + 1.) * 1e-5;
        n.dot(bounds.center) + p.w - radius > error
    })
}

impl Visibility {
    pub fn new(work: &Workload) -> Self {
        let mut meshes = HashMap::new();
        let entries = work
            .batches
            .iter()
            .take_while(|b| b.mode.is_scene())
            .map(|batch| {
                let world = (|| {
                    if !matches!(
                        batch.mode,
                        crate::DrawMode::Scene
                            | crate::DrawMode::SceneTwoSided
                            | crate::DrawMode::SceneTransparent
                            | crate::DrawMode::SceneTransparentTwoSided
                    ) {
                        return None;
                    }
                    let instances = &work.instances
                        [batch.instances.start as usize..batch.instances.end as usize];
                    if instances.iter().any(|i| i.raster_kind & 255 != 0) {
                        return None;
                    }
                    let local = *meshes.entry(batch.vertices.clone()).or_insert_with(|| {
                        let mut min = Vec3::splat(f32::INFINITY);
                        let mut max = -min;
                        for v in &work.vertices
                            [batch.vertices.start as usize..batch.vertices.end as usize]
                        {
                            let p = Vec3::from_array(v.position);
                            min = min.min(p);
                            max = max.max(p);
                        }
                        Bounds::from_extents(min, max)
                    });
                    let mut min = Vec3::splat(f32::INFINITY);
                    let mut max = -min;
                    for i in instances {
                        let m = Mat4::from_cols_array_2d(&i.transform);
                        if m.row(3) != Vec4::W {
                            return None;
                        }
                        let c = m.transform_point3(local.center);
                        let r = m.x_axis.truncate().abs() * local.half.x
                            + m.y_axis.truncate().abs() * local.half.y
                            + m.z_axis.truncate().abs() * local.half.z;
                        min = min.min(c - r);
                        max = max.max(c + r);
                    }
                    Some(Bounds::from_extents(min, max))
                })();
                Entry {
                    world,
                    hidden: Cell::new(false),
                }
            })
            .collect();
        Self(entries, blockers(work))
    }

    pub fn update(&self, camera: &[[f32; 4]; 4], min_extent: f32) -> u32 {
        let m = Mat4::from_cols_array_2d(camera);
        let w = m.row(3);
        // Accept both depth conventions. The wider near plane can retain
        // extra work, but cannot clip a visible triangle.
        let planes = [
            w + m.row(0),
            w - m.row(0),
            w + m.row(1),
            w - m.row(1),
            w + m.row(2),
            w - m.row(2),
        ];
        // Keep the hot loop allocation-free. Discarding only fully covered
        // boxes also handles eye-plane crossings conservatively.
        let mut active = [[Vec4::ZERO; 4]; 4];
        let mut used = 0;
        if min_extent >= 64. {
            for triangle in &self.1 {
                if let Some(p) = occlusion_planes(*triangle, m, 4.0 / min_extent) {
                    active[used] = p;
                    used += 1;
                    if used == active.len() {
                        break;
                    }
                }
            }
        }
        let mut hidden = 0;
        for entry in &self.0 {
            let outside = entry.world.is_some_and(|b| {
                b.outside(&planes) || active[..used].iter().any(|p| covered(b, p))
            });
            entry.hidden.set(outside);
            hidden += u32::from(outside);
        }
        hidden
    }

    pub fn hidden(&self, index: usize) -> bool {
        self.0.get(index).is_some_and(|e| e.hidden.get())
    }

    // A partial patch may have moved geometry out of the old bounds. Draw
    // touched batches unconditionally until a full upload supplies new bounds.
    pub fn invalidate(&mut self, batches: &[Batch], patch: ResourcePatch<'_>) {
        let (instances, first, len) = match patch {
            ResourcePatch::Instances { first, data } => (true, first, data.len()),
            ResourcePatch::Vertices { first, data } => (false, first, data.len()),
            ResourcePatch::Mesh {
                vertex_first,
                vertices,
                ..
            } => (false, vertex_first, vertices.len()),
            ResourcePatch::Texture { .. } => return,
        };
        self.1.clear();
        let end = first.saturating_add(len as u32);
        for (entry, batch) in self.0.iter_mut().zip(batches) {
            let range = if instances {
                &batch.instances
            } else {
                &batch.vertices
            };
            if range.start < end && first < range.end {
                entry.world = None;
                entry.hidden.set(false);
            }
        }
    }
}

#[test]
fn occlusion_requires_full_coverage_and_strict_depth() {
    let p = occlusion_planes(
        [
            Vec3::new(-1., -1., 0.3),
            Vec3::new(1., -1., 0.3),
            Vec3::new(0., 1., 0.3),
        ],
        Mat4::IDENTITY,
        0.02,
    )
    .unwrap();
    let bounds = Bounds {
        center: Vec3::new(0., 0., 0.6),
        half: Vec3::splat(0.1),
    };
    assert!(covered(bounds, &p));
    assert!(!covered(
        Bounds {
            center: Vec3::new(0., 0., 0.32),
            ..bounds
        },
        &p
    ));
    assert!(!covered(
        Bounds {
            center: Vec3::new(0.46, 0., 0.6),
            ..bounds
        },
        &p
    ));
}
