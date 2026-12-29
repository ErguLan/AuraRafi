//! Closed-mesh boolean operations for authored editable topology.
//!
//! Union, difference and intersection operate on triangle soups in local
//! metres. The cutter is transformed into the target's local space before
//! clipping. The BSP is stored in a flat node array so large meshes cannot
//! overflow the editor stack. Results stay inside the editable budgets.

use std::collections::HashMap;

use glam::{Mat4, Vec3};

use super::{EditableMeshData, MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES};

const EPS: f32 = 1.0e-5;
const MAX_BOOLEAN_POLYGONS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    Difference,
    Intersect,
}

impl BooleanOp {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "union" | "join" => Ok(Self::Union),
            "difference" | "subtract" | "cut" => Ok(Self::Difference),
            "intersect" | "intersection" => Ok(Self::Intersect),
            other => Err(format!(
                "Unknown boolean operation '{other}'; use union, difference or intersect."
            )),
        }
    }
}

#[derive(Clone)]
struct Polygon {
    vertices: Vec<Vec3>,
}

impl Polygon {
    fn new(vertices: Vec<Vec3>) -> Option<Self> {
        if vertices.len() < 3 {
            return None;
        }
        let normal = (vertices[1] - vertices[0]).cross(vertices[2] - vertices[0]);
        if normal.length_squared() <= EPS * EPS {
            return None;
        }
        Some(Self { vertices })
    }

    fn normal(&self) -> Vec3 {
        (self.vertices[1] - self.vertices[0])
            .cross(self.vertices[2] - self.vertices[0])
            .normalize_or_zero()
    }

    fn flip(&mut self) {
        self.vertices.reverse();
    }
}

#[derive(Default)]
struct Node {
    plane: Option<(Vec3, f32)>,
    front: Option<usize>,
    back: Option<usize>,
    polygons: Vec<Polygon>,
}

struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn from_polygons(polygons: Vec<Polygon>) -> Result<Self, String> {
        let mut tree = Self {
            nodes: vec![Node::default()],
        };
        tree.build(0, polygons)?;
        Ok(tree)
    }

    fn invert(&mut self) {
        for node in &mut self.nodes {
            for polygon in &mut node.polygons {
                polygon.flip();
            }
            if let Some((normal, w)) = node.plane.as_mut() {
                *normal = -*normal;
                *w = -*w;
            }
            std::mem::swap(&mut node.front, &mut node.back);
        }
    }

    fn clip_polygons(&self, polygons: Vec<Polygon>) -> Result<Vec<Polygon>, String> {
        let mut kept = Vec::new();
        for polygon in polygons {
            self.clip_one(0, polygon, &mut kept)?;
        }
        Ok(kept)
    }

    fn clip_one(
        &self,
        index: usize,
        polygon: Polygon,
        kept: &mut Vec<Polygon>,
    ) -> Result<(), String> {
        let mut stack = vec![(index, polygon)];
        while let Some((index, polygon)) = stack.pop() {
            let node = &self.nodes[index];
            let Some((normal, w)) = node.plane else {
                kept.push(polygon);
                continue;
            };
            let mut front = Vec::new();
            let mut back = Vec::new();
            split_polygon(normal, w, polygon, &mut front, &mut back);
            if let Some(child) = node.front {
                for piece in front {
                    stack.push((child, piece));
                }
            } else {
                kept.extend(front);
            }
            if let Some(child) = node.back {
                for piece in back {
                    stack.push((child, piece));
                }
            }
            if kept.len() > MAX_BOOLEAN_POLYGONS {
                return Err("Boolean clipping exceeded the polygon budget.".into());
            }
        }
        Ok(())
    }

    fn clip_to(&mut self, other: &Tree) -> Result<(), String> {
        for index in 0..self.nodes.len() {
            let polygons = std::mem::take(&mut self.nodes[index].polygons);
            self.nodes[index].polygons = other.clip_polygons(polygons)?;
        }
        Ok(())
    }

    fn all_polygons(&self) -> Vec<Polygon> {
        self.nodes
            .iter()
            .flat_map(|node| node.polygons.iter().cloned())
            .collect()
    }

    fn build(&mut self, root: usize, polygons: Vec<Polygon>) -> Result<(), String> {
        let mut stack = vec![(root, polygons)];
        while let Some((index, polygons)) = stack.pop() {
            if polygons.is_empty() {
                continue;
            }
            if self.nodes[index].plane.is_none() {
                let normal = polygons[0].normal();
                if normal.length_squared() <= EPS * EPS {
                    continue;
                }
                self.nodes[index].plane = Some((normal, normal.dot(polygons[0].vertices[0])));
            }
            let (normal, w) = self.nodes[index].plane.expect("plane");
            let mut front = Vec::new();
            let mut back = Vec::new();
            let mut coplanar = Vec::new();
            for polygon in polygons {
                split_polygon_into_node(normal, w, polygon, &mut coplanar, &mut front, &mut back);
            }
            self.nodes[index].polygons.extend(coplanar);
            if self.nodes[index].polygons.len() > MAX_BOOLEAN_POLYGONS {
                return Err("Boolean tree exceeded the polygon budget.".into());
            }
            if !front.is_empty() {
                let child = if let Some(child) = self.nodes[index].front {
                    child
                } else {
                    let child = self.nodes.len();
                    self.nodes.push(Node::default());
                    self.nodes[index].front = Some(child);
                    child
                };
                stack.push((child, front));
            }
            if !back.is_empty() {
                let child = if let Some(child) = self.nodes[index].back {
                    child
                } else {
                    let child = self.nodes.len();
                    self.nodes.push(Node::default());
                    self.nodes[index].back = Some(child);
                    child
                };
                stack.push((child, back));
            }
        }
        Ok(())
    }
}

fn split_polygon(
    normal: Vec3,
    w: f32,
    polygon: Polygon,
    front: &mut Vec<Polygon>,
    back: &mut Vec<Polygon>,
) {
    let mut coplanar_front = Vec::new();
    split_polygon_into_node(normal, w, polygon, &mut coplanar_front, front, back);
    front.extend(coplanar_front);
}

fn split_polygon_into_node(
    normal: Vec3,
    w: f32,
    polygon: Polygon,
    coplanar: &mut Vec<Polygon>,
    front: &mut Vec<Polygon>,
    back: &mut Vec<Polygon>,
) {
    const COPLANAR: u8 = 0;
    const FRONT: u8 = 1;
    const BACK: u8 = 2;
    const SPANNING: u8 = 3;
    let mut kind = 0u8;
    let types: Vec<u8> = polygon
        .vertices
        .iter()
        .map(|vertex| {
            let t = normal.dot(*vertex) - w;
            let class = if t < -EPS {
                BACK
            } else if t > EPS {
                FRONT
            } else {
                COPLANAR
            };
            kind |= class;
            class
        })
        .collect();
    match kind {
        COPLANAR => coplanar.push(polygon),
        FRONT => front.push(polygon),
        BACK => back.push(polygon),
        _ => {
            let mut f = Vec::new();
            let mut b = Vec::new();
            for i in 0..polygon.vertices.len() {
                let j = (i + 1) % polygon.vertices.len();
                let ti = types[i];
                let tj = types[j];
                let vi = polygon.vertices[i];
                let vj = polygon.vertices[j];
                if ti != BACK {
                    f.push(vi);
                }
                if ti != FRONT {
                    b.push(vi);
                }
                if (ti | tj) == SPANNING {
                    let denom = normal.dot(vj - vi);
                    if denom.abs() <= EPS {
                        continue;
                    }
                    let t = ((w - normal.dot(vi)) / denom).clamp(0.0, 1.0);
                    let hit = vi.lerp(vj, t);
                    f.push(hit);
                    b.push(hit);
                }
            }
            if let Some(polygon) = Polygon::new(f) {
                front.push(polygon);
            }
            if let Some(polygon) = Polygon::new(b) {
                back.push(polygon);
            }
        }
    }
}

fn mesh_polygons(mesh: &EditableMeshData, transform: Mat4) -> Result<Vec<Polygon>, String> {
    mesh.validate()?;
    let mut polygons = Vec::with_capacity(mesh.face_count());
    for face in mesh.indices.chunks_exact(3) {
        let vertices = face
            .iter()
            .map(|index| {
                transform.transform_point3(Vec3::from_array(mesh.vertices[*index as usize]))
            })
            .collect();
        if let Some(polygon) = Polygon::new(vertices) {
            polygons.push(polygon);
        }
    }
    if polygons.is_empty() {
        return Err("Boolean input has no usable triangles.".into());
    }
    Ok(polygons)
}

fn polygons_to_mesh(polygons: Vec<Polygon>) -> Result<EditableMeshData, String> {
    let mut mesh = EditableMeshData::default();
    let mut remap = HashMap::new();
    for polygon in polygons {
        if polygon.vertices.len() < 3 {
            continue;
        }
        let mut ids = Vec::with_capacity(polygon.vertices.len());
        for point in &polygon.vertices {
            let key = (
                (point.x * 10_000.0).round() as i64,
                (point.y * 10_000.0).round() as i64,
                (point.z * 10_000.0).round() as i64,
            );
            let index = if let Some(&index) = remap.get(&key) {
                index
            } else {
                if mesh.vertices.len() >= MAX_EDITABLE_VERTICES {
                    return Err("Boolean result exceeds the vertex budget.".into());
                }
                let index = mesh.vertices.len() as u32;
                mesh.vertices.push(point.to_array());
                remap.insert(key, index);
                index
            };
            ids.push(index);
        }
        for i in 1..ids.len() - 1 {
            if ids[0] == ids[i] || ids[i] == ids[i + 1] || ids[0] == ids[i + 1] {
                continue;
            }
            if mesh.face_count() >= MAX_EDITABLE_TRIANGLES {
                return Err("Boolean result exceeds the triangle budget.".into());
            }
            mesh.indices
                .extend_from_slice(&[ids[0], ids[i], ids[i + 1]]);
        }
    }
    if mesh.indices.is_empty() {
        return Err("Boolean operation produced an empty mesh.".into());
    }
    mesh.touch();
    mesh.validate()?;
    Ok(mesh)
}

/// Apply a boolean between two authored meshes. `cutter_to_target` maps the
/// cutter local space into the target local space.
pub fn apply_boolean(
    target: &EditableMeshData,
    cutter: &EditableMeshData,
    cutter_to_target: Mat4,
    op: BooleanOp,
) -> Result<EditableMeshData, String> {
    let mut a = Tree::from_polygons(mesh_polygons(target, Mat4::IDENTITY)?)?;
    let mut b = Tree::from_polygons(mesh_polygons(cutter, cutter_to_target)?)?;
    match op {
        BooleanOp::Union => {
            a.clip_to(&b)?;
            b.clip_to(&a)?;
            b.invert();
            b.clip_to(&a)?;
            b.invert();
            a.build(0, b.all_polygons())?;
        }
        BooleanOp::Difference => {
            a.invert();
            a.clip_to(&b)?;
            b.clip_to(&a)?;
            b.invert();
            b.clip_to(&a)?;
            b.invert();
            a.build(0, b.all_polygons())?;
            a.invert();
        }
        BooleanOp::Intersect => {
            a.invert();
            b.clip_to(&a)?;
            b.invert();
            a.clip_to(&b)?;
            b.clip_to(&a)?;
            a.build(0, b.all_polygons())?;
            a.invert();
        }
    }
    polygons_to_mesh(a.all_polygons())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::editable::procedural::MeshRecipe;

    fn box_mesh(size: [f32; 3]) -> EditableMeshData {
        MeshRecipe::RoundedBox {
            size,
            radius: 0.02,
            segments: 1,
        }
        .generate()
        .expect("box")
    }

    #[test]
    fn difference_cuts_a_hole_budget() {
        let body = box_mesh([2.0, 1.0, 2.0]);
        let cutter = box_mesh([0.6, 1.4, 0.6]);
        let cut = apply_boolean(&body, &cutter, Mat4::IDENTITY, BooleanOp::Difference)
            .expect("difference");
        assert!(cut.face_count() > 0);
        assert!(cut.vertices.len() <= MAX_EDITABLE_VERTICES);
    }
}
