//! Local-space tessellation for the built-in scene primitives.
//!
//! `raf_assets` cannot depend on the renderer, so the bake path needs its own
//! small shape catalog. Dimensions and UV orientation mirror the shared
//! authoring descriptors: 1 m cube, 1 m diameter / 2 m capsule, Y-axis cylinder,
//! XZ plane, ramp wedge, 0.4 m tube torus, faceted prism and the flat 2D disc.

use glam::Vec3;
use raf_core::scene::Primitive;

#[derive(Debug, Clone, Default)]
pub struct LocalMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl LocalMesh {
    fn vertex(&mut self, position: Vec3, normal: Vec3, uv: [f32; 2]) -> u32 {
        let index = self.positions.len() as u32;
        self.positions.push(position);
        self.normals.push(normal.normalize_or(Vec3::Y));
        self.uvs.push(uv);
        index
    }

    fn triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.triangle(a, b, c);
        self.triangle(a, c, d);
    }

    fn face(
        &mut self,
        corners: [Vec3; 4],
        normal: Vec3,
        uvs: [[f32; 2]; 4],
    ) {
        let base = self.positions.len() as u32;
        for (corner, uv) in corners.into_iter().zip(uvs) {
            self.vertex(corner, normal, uv);
        }
        self.quad(base, base + 1, base + 2, base + 3);
    }

    fn triangle_face(&mut self, corners: [Vec3; 3], normal: Vec3, uvs: [[f32; 2]; 3]) {
        let base = self.positions.len() as u32;
        for (corner, uv) in corners.into_iter().zip(uvs) {
            self.vertex(corner, normal, uv);
        }
        self.triangle(base, base + 1, base + 2);
    }
}

const FACE_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

pub fn primitive_mesh(primitive: Primitive) -> Option<LocalMesh> {
    match primitive {
        Primitive::Empty => None,
        Primitive::Cube => Some(cube()),
        Primitive::Plane => Some(plane()),
        Primitive::Sphere => Some(sphere(12, 16)),
        Primitive::Cylinder => Some(cylinder(16)),
        Primitive::Capsule => Some(capsule(16, 4)),
        Primitive::Wedge => Some(wedge()),
        Primitive::Torus => Some(torus(16, 8)),
        Primitive::Prism => Some(prism(8)),
        Primitive::Sphere2D => Some(sphere2d(24, 8)),
    }
}

fn cube() -> LocalMesh {
    let h = 0.5;
    let mut mesh = LocalMesh::default();
    let faces: [([Vec3; 4], Vec3); 6] = [
        (
            [
                Vec3::new(-h, -h, h),
                Vec3::new(h, -h, h),
                Vec3::new(h, h, h),
                Vec3::new(-h, h, h),
            ],
            Vec3::Z,
        ),
        (
            [
                Vec3::new(h, -h, -h),
                Vec3::new(-h, -h, -h),
                Vec3::new(-h, h, -h),
                Vec3::new(h, h, -h),
            ],
            Vec3::NEG_Z,
        ),
        (
            [
                Vec3::new(-h, -h, -h),
                Vec3::new(-h, -h, h),
                Vec3::new(-h, h, h),
                Vec3::new(-h, h, -h),
            ],
            Vec3::NEG_X,
        ),
        (
            [
                Vec3::new(h, -h, h),
                Vec3::new(h, -h, -h),
                Vec3::new(h, h, -h),
                Vec3::new(h, h, h),
            ],
            Vec3::X,
        ),
        (
            [
                Vec3::new(-h, h, h),
                Vec3::new(h, h, h),
                Vec3::new(h, h, -h),
                Vec3::new(-h, h, -h),
            ],
            Vec3::Y,
        ),
        (
            [
                Vec3::new(-h, -h, -h),
                Vec3::new(h, -h, -h),
                Vec3::new(h, -h, h),
                Vec3::new(-h, -h, h),
            ],
            Vec3::NEG_Y,
        ),
    ];
    for (corners, normal) in faces {
        mesh.face(corners, normal, FACE_UVS);
    }
    mesh
}

fn plane() -> LocalMesh {
    let h = 0.5;
    let mut mesh = LocalMesh::default();
    mesh.face(
        [
            Vec3::new(-h, 0.0, h),
            Vec3::new(h, 0.0, h),
            Vec3::new(h, 0.0, -h),
            Vec3::new(-h, 0.0, -h),
        ],
        Vec3::Y,
        FACE_UVS,
    );
    mesh
}

fn sphere(stacks: usize, slices: usize) -> LocalMesh {
    let stacks = stacks.max(3);
    let slices = slices.max(4);
    let radius = 0.5;
    let mut mesh = LocalMesh::default();
    let columns = slices + 1;
    for stack in 0..=stacks {
        let phi = std::f32::consts::PI * stack as f32 / stacks as f32;
        for slice in 0..=slices {
            let theta = std::f32::consts::TAU * slice as f32 / slices as f32;
            let normal = Vec3::new(
                phi.sin() * theta.cos(),
                phi.cos(),
                phi.sin() * theta.sin(),
            );
            mesh.vertex(
                normal * radius,
                normal,
                [slice as f32 / slices as f32, stack as f32 / stacks as f32],
            );
        }
    }
    for stack in 0..stacks {
        for slice in 0..slices {
            let a = (stack * columns + slice) as u32;
            let b = a + columns as u32;
            let c = b + 1;
            let d = a + 1;
            mesh.quad(a, d, c, b);
        }
    }
    mesh
}

fn cylinder(segments: usize) -> LocalMesh {
    let segments = segments.clamp(6, 64);
    let radius = 0.5;
    let half_height = 0.5;
    let mut mesh = LocalMesh::default();
    for i in 0..segments {
        let angle0 = std::f32::consts::TAU * i as f32 / segments as f32;
        let angle1 = std::f32::consts::TAU * (i + 1) as f32 / segments as f32;
        let normal0 = Vec3::new(angle0.cos(), 0.0, angle0.sin());
        let normal1 = Vec3::new(angle1.cos(), 0.0, angle1.sin());
        let base = mesh.positions.len() as u32;
        let u0 = i as f32 / segments as f32;
        let u1 = (i + 1) as f32 / segments as f32;
        mesh.vertex(
            Vec3::new(radius * angle0.cos(), -half_height, radius * angle0.sin()),
            normal0,
            [u0, 1.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle0.cos(), half_height, radius * angle0.sin()),
            normal0,
            [u0, 0.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle1.cos(), half_height, radius * angle1.sin()),
            normal1,
            [u1, 0.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle1.cos(), -half_height, radius * angle1.sin()),
            normal1,
            [u1, 1.0],
        );
        mesh.quad(base, base + 1, base + 2, base + 3);
    }
    disc_cap(&mut mesh, half_height, radius, segments, Vec3::Y, true);
    disc_cap(&mut mesh, -half_height, radius, segments, Vec3::NEG_Y, false);
    mesh
}

fn disc_cap(
    mesh: &mut LocalMesh,
    height: f32,
    radius: f32,
    segments: usize,
    normal: Vec3,
    top: bool,
) {
    let center = mesh.vertex(Vec3::new(0.0, height, 0.0), normal, [0.5, 0.5]);
    let base = mesh.positions.len() as u32;
    for i in 0..segments {
        let angle = std::f32::consts::TAU * i as f32 / segments as f32;
        mesh.vertex(
            Vec3::new(radius * angle.cos(), height, radius * angle.sin()),
            normal,
            [0.5 + 0.5 * angle.cos(), 0.5 + 0.5 * angle.sin()],
        );
    }
    for i in 0..segments {
        let current = base + i as u32;
        let next = base + ((i + 1) % segments) as u32;
        if top {
            mesh.triangle(center, next, current);
        } else {
            mesh.triangle(center, current, next);
        }
    }
}

fn capsule(segments: usize, rings: usize) -> LocalMesh {
    let segments = segments.clamp(8, 48);
    let rings = rings.clamp(2, 12);
    let mut mesh = LocalMesh::default();
    for hemisphere in 0..2 {
        for ring in 0..=rings {
            let angle = (hemisphere as f32 + ring as f32 / rings as f32)
                * std::f32::consts::FRAC_PI_2;
            let offset = if hemisphere == 0 { 0.5 } else { -0.5 };
            for side in 0..=segments {
                let azimuth = std::f32::consts::TAU * (side % segments) as f32 / segments as f32;
                let normal = Vec3::new(
                    angle.sin() * azimuth.cos(),
                    angle.cos(),
                    angle.sin() * azimuth.sin(),
                );
                let position = normal * 0.5 + Vec3::Y * offset;
                mesh.vertex(
                    position,
                    normal,
                    [side as f32 / segments as f32, (1.0 - position.y) * 0.5],
                );
            }
        }
    }
    let row = segments + 1;
    for ring in 0..(2 * (rings + 1) - 1) {
        for side in 0..segments {
            let a = (ring * row + side) as u32;
            let b = a + 1;
            let c = a + row as u32;
            let d = c + 1;
            mesh.quad(a, b, d, c);
        }
    }
    mesh
}

fn wedge() -> LocalMesh {
    let h = 0.5;
    let mut mesh = LocalMesh::default();
    let b0 = Vec3::new(-h, -h, -h);
    let b1 = Vec3::new(h, -h, -h);
    let b2 = Vec3::new(h, -h, h);
    let b3 = Vec3::new(-h, -h, h);
    let t0 = Vec3::new(-h, h, -h);
    let t1 = Vec3::new(h, h, -h);
    mesh.face([b0, b1, b2, b3], Vec3::NEG_Y, FACE_UVS);
    mesh.face(
        [
            b0,
            t0,
            t1,
            b1,
        ],
        Vec3::NEG_Z,
        [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
    );
    mesh.face(
        [b3, b2, t1, t0],
        Vec3::new(0.0, 1.0, 1.0).normalize(),
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    );
    mesh.triangle_face(
        [b0, b3, t0],
        Vec3::NEG_X,
        [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]],
    );
    mesh.triangle_face(
        [b1, t1, b2],
        Vec3::X,
        [[0.0, 1.0], [0.0, 0.0], [1.0, 1.0]],
    );
    mesh
}

fn torus(major_segments: usize, minor_segments: usize) -> LocalMesh {
    let major = major_segments.max(3);
    let minor = minor_segments.max(3);
    let major_radius = 0.3;
    let tube_radius = 0.2;
    let mut mesh = LocalMesh::default();
    let columns = (minor + 1) as u32;
    for i in 0..=major {
        let u = std::f32::consts::TAU * i as f32 / major as f32;
        let (sin_u, cos_u) = u.sin_cos();
        for j in 0..=minor {
            let v = std::f32::consts::TAU * j as f32 / minor as f32;
            let (sin_v, cos_v) = v.sin_cos();
            let ring = major_radius + tube_radius * cos_v;
            let normal = Vec3::new(cos_v * cos_u, sin_v, cos_v * sin_u);
            mesh.vertex(
                Vec3::new(ring * cos_u, tube_radius * sin_v, ring * sin_u),
                normal,
                [i as f32 / major as f32, j as f32 / minor as f32],
            );
        }
    }
    for i in 0..major {
        for j in 0..minor {
            let a = (i as u32) * columns + j as u32;
            let b = a + columns;
            let c = b + 1;
            let d = a + 1;
            mesh.quad(a, d, c, b);
        }
    }
    mesh
}

fn prism(sides: usize) -> LocalMesh {
    let sides = sides.clamp(3, 64);
    let radius = 0.5;
    let half_height = 0.5;
    let mut mesh = LocalMesh::default();
    for i in 0..sides {
        let angle0 = std::f32::consts::TAU * i as f32 / sides as f32;
        let angle1 = std::f32::consts::TAU * (i + 1) as f32 / sides as f32;
        let middle = (angle0 + angle1) * 0.5;
        let normal = Vec3::new(middle.cos(), 0.0, middle.sin());
        let u0 = i as f32 / sides as f32;
        let u1 = (i + 1) as f32 / sides as f32;
        let base = mesh.positions.len() as u32;
        mesh.vertex(
            Vec3::new(radius * angle0.cos(), -half_height, radius * angle0.sin()),
            normal,
            [u0, 1.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle0.cos(), half_height, radius * angle0.sin()),
            normal,
            [u0, 0.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle1.cos(), half_height, radius * angle1.sin()),
            normal,
            [u1, 0.0],
        );
        mesh.vertex(
            Vec3::new(radius * angle1.cos(), -half_height, radius * angle1.sin()),
            normal,
            [u1, 1.0],
        );
        mesh.quad(base, base + 1, base + 2, base + 3);
    }
    disc_cap(&mut mesh, half_height, radius, sides, Vec3::Y, true);
    disc_cap(&mut mesh, -half_height, radius, sides, Vec3::NEG_Y, false);
    mesh
}

fn sphere2d(segments: usize, rings: usize) -> LocalMesh {
    let segments = segments.max(3);
    let rings = rings.max(1);
    let radius = 0.5;
    let mut mesh = LocalMesh::default();
    let center = mesh.vertex(Vec3::ZERO, Vec3::Z, [0.5, 0.5]);
    for ring in 1..=rings {
        let ring_radius = radius * ring as f32 / rings as f32;
        for i in 0..segments {
            let angle = std::f32::consts::TAU * i as f32 / segments as f32;
            let position = Vec3::new(ring_radius * angle.cos(), ring_radius * angle.sin(), 0.0);
            let normal = Vec3::new(2.0 * position.x, 2.0 * position.y, 0.0);
            mesh.vertex(
                position,
                normal,
                [0.5 + position.x, 0.5 - position.y],
            );
        }
    }
    let first_ring = 1u32;
    for i in 0..segments {
        let next = (i + 1) % segments;
        mesh.triangle(center, first_ring + i as u32, first_ring + next as u32);
    }
    for ring in 1..rings {
        let inner = 1 + (ring - 1) * segments;
        let outer = 1 + ring * segments;
        for i in 0..segments {
            let next = (i + 1) % segments;
            mesh.quad(
                (inner + i) as u32,
                (outer + i) as u32,
                (outer + next) as u32,
                (inner + next) as u32,
            );
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_primitive_produces_bounded_triangles() {
        for primitive in [
            Primitive::Cube,
            Primitive::Plane,
            Primitive::Sphere,
            Primitive::Cylinder,
            Primitive::Capsule,
            Primitive::Wedge,
            Primitive::Torus,
            Primitive::Prism,
            Primitive::Sphere2D,
        ] {
            let mesh = primitive_mesh(primitive).expect("primitive mesh");
            assert!(!mesh.positions.is_empty(), "{primitive:?}");
            assert_eq!(mesh.positions.len(), mesh.normals.len());
            assert_eq!(mesh.positions.len(), mesh.uvs.len());
            assert_eq!(mesh.indices.len() % 3, 0);
            for index in &mesh.indices {
                assert!((*index as usize) < mesh.positions.len());
            }
        }
        assert!(primitive_mesh(Primitive::Empty).is_none());
    }
}
