//! Render-only repeated static geometry, authored through ordinary node variables.
//! One anchor keeps ownership of selection, gameplay and collision.
use super::{MaterialAlphaMode, SceneNode, VariableValue};
use glam::{Mat4, Vec3};

#[derive(Debug, Copy, Clone)]
pub struct InstanceGrid {
    pub columns: u32,
    pub rows: u32,
    pub step_x: f32,
    pub step_z: f32,
}

impl InstanceGrid {
    const FIELDS: [&'static str; 4] = [
        "instance_columns",
        "instance_rows",
        "instance_step_x",
        "instance_step_z",
    ];

    fn supports(node: &SceneNode) -> bool {
        (node.primitive != super::Primitive::Empty || node.mesh_asset.is_some())
            && node.skin.is_none()
            && node.terrain.is_none()
            && node.billboard.is_none()
            && node.editable_mesh.is_none()
            && node.animation.is_none()
            && node.color.a == 255
            && node.surface.alpha_mode != MaterialAlphaMode::Blend
            && !node.material.as_ref().is_some_and(|m| {
                m.asset.alpha_mode == MaterialAlphaMode::Blend || m.asset.albedo[3] < 1.
            })
    }

    pub fn can_add(node: &SceneNode) -> bool {
        Self::supports(node)
            && Self::FIELDS
                .iter()
                .all(|key| node.get_variable(key).is_none())
    }

    pub fn clear(node: &mut SceneNode) {
        node.variables.retain(|v| {
            !Self::FIELDS.contains(&v.name.as_str()) || !matches!(v.value, VariableValue::Number(_))
        });
    }

    pub fn set(node: &mut SceneNode, name: &str, value: f32) {
        if !value.is_finite() {
            return;
        }
        let grid = Self::from_node(node);
        if grid.is_none() && !Self::can_add(node) {
            return;
        }
        let v = match name {
            "instance_columns" => value
                .round()
                .clamp(1., grid.map_or(128., |g| g.max_columns())),
            "instance_rows" => value.round().clamp(1., grid.map_or(128., |g| g.max_rows())),
            "instance_step_x" | "instance_step_z" if value.abs() >= 0.05 && grid.is_some() => {
                value.clamp(-10000., 10000.)
            }
            _ => return,
        };
        if matches!(node.get_variable(name), Some(other) if !matches!(other, VariableValue::Number(_)))
        {
            return;
        }
        node.set_variable(name, VariableValue::Number(v));
        if v == 1.
            && matches!(name, "instance_columns" | "instance_rows")
            && Self::from_node(node).is_none()
        {
            Self::clear(node);
        }
    }

    pub fn max_rows(self) -> f32 {
        (1024 / self.columns.max(1)).min(128) as f32
    }
    pub fn max_columns(self) -> f32 {
        (1024 / self.rows.max(1)).min(128) as f32
    }

    pub fn from_node(node: &SceneNode) -> Option<Self> {
        if node.variables.is_empty() || !Self::supports(node) {
            return None;
        }
        let number = |key, fallback| match node.get_variable(key) {
            Some(VariableValue::Number(v)) if v.is_finite() => *v,
            _ => fallback,
        };
        let columns = number("instance_columns", 1.).clamp(1., 128.) as u32;
        let rows = number("instance_rows", 1.).clamp(1., 128.) as u32;
        if columns * rows <= 1 || columns * rows > 1024 {
            return None;
        }
        let step_x = number("instance_step_x", 2.).clamp(-10000., 10000.);
        let step_z = number("instance_step_z", 2.).clamp(-10000., 10000.);
        if (columns > 1 && step_x.abs() < 0.001) || (rows > 1 && step_z.abs() < 0.001) {
            return None;
        }
        Some(Self {
            columns,
            rows,
            step_x,
            step_z,
        })
    }

    pub fn count(self) -> u32 {
        self.columns * self.rows
    }

    pub fn span(self) -> Vec3 {
        Vec3::new(
            self.step_x * (self.columns - 1) as f32,
            0.,
            self.step_z * (self.rows - 1) as f32,
        )
    }

    pub fn transforms(self, anchor: Mat4) -> impl ExactSizeIterator<Item = Mat4> {
        let dx = anchor.x_axis * self.step_x;
        let dz = anchor.z_axis * self.step_z;
        (0..self.count()).map(move |i| {
            let mut transform = anchor;
            transform.w_axis += dx * (i % self.columns) as f32 + dz * (i / self.columns) as f32;
            transform
        })
    }
}

#[test]
fn instance_grid_preserves_anchor_and_negative_local_steps() {
    use super::{Primitive, SceneGraph};
    let mut scene = SceneGraph::new();
    let id = scene.add_root_with_primitive("Tile", Primitive::Cube);
    let node = scene.get_mut(id).unwrap();
    node.set_variable("instance_columns", VariableValue::Number(4.));
    node.set_variable("instance_rows", VariableValue::Number(2.));
    node.set_variable("instance_step_x", VariableValue::Number(-3.));
    let grid = InstanceGrid::from_node(node).unwrap();
    let m = Mat4::from_rotation_y(0.4);
    let transforms = grid.transforms(m).collect::<Vec<_>>();
    assert_eq!(transforms.len(), 8);
    assert_eq!(transforms[0], m);
    assert!(
        transforms[7]
            .w_axis
            .truncate()
            .distance(m.transform_point3(grid.span()))
            < 0.0001
    );
}

#[test]
fn visual_grid_respects_existing_variables_and_budget() {
    use super::{Primitive, SceneGraph};
    let mut scene = SceneGraph::new();
    let id = scene.add_root_with_primitive("Tile", Primitive::Cube);
    let node = scene.get_mut(id).unwrap();
    node.set_variable("score", VariableValue::Number(10.));
    InstanceGrid::set(node, "instance_columns", 128.);
    InstanceGrid::set(node, "instance_rows", 128.);
    assert_eq!(InstanceGrid::from_node(node).unwrap().count(), 1024);
    InstanceGrid::clear(node);
    assert!(InstanceGrid::can_add(node));
    assert_eq!(node.variables.len(), 1);
    node.surface.alpha_mode = MaterialAlphaMode::Blend;
    assert!(!InstanceGrid::can_add(node));
}
