use super::*;

pub(super) fn axis_of(vector: Vec3, axis: usize) -> f32 {
    match axis {
        0 => vector.x,
        1 => vector.y,
        _ => vector.z,
    }
}

pub(super) fn set_axis_of(vector: &mut Vec3, axis: usize, value: f32) {
    match axis {
        0 => vector.x = value,
        1 => vector.y = value,
        _ => vector.z = value,
    }
}

pub(super) fn axis_direction(axis: usize) -> Vec3 {
    match axis {
        0 => Vec3::X,
        1 => Vec3::Y,
        _ => Vec3::Z,
    }
}

pub(super) fn rotation_quat(axis: usize, theta: f32) -> Quat {
    match axis {
        0 => Quat::from_rotation_x(theta),
        1 => Quat::from_rotation_y(theta),
        _ => Quat::from_rotation_z(theta),
    }
}

pub(super) fn shift_aabb(bounds: Aabb, axis: usize, delta: f32) -> Aabb {
    let mut bounds = bounds;
    match axis {
        0 => {
            bounds.min.x += delta;
            bounds.max.x += delta;
        }
        1 => {
            bounds.min.y += delta;
            bounds.max.y += delta;
        }
        _ => {
            bounds.min.z += delta;
            bounds.max.z += delta;
        }
    }
    bounds
}

/// Fallback mover bounds for gestures on geometry-less selections: large
/// enough that walls can never constrain them.
pub(super) fn unbounded_aabb() -> Aabb {
    Aabb {
        min: Vec3::splat(-1.0e6),
        max: Vec3::splat(1.0e6),
    }
}

pub(super) fn mark_contact(flag: &mut bool, clamped: f32, raw: f32) {
    if (clamped - raw).abs() > 1e-4 {
        *flag = true;
    }
}

pub(super) fn push_screen_triangle(
    frame: &mut SceneRenderFrame,
    points: [[f32; 2]; 3],
    color: [u8; 4],
) {
    frame
        .commands
        .draw_screen_triangle(BasicScreenTriangle { points, color });
}

pub(super) fn append_terrain_brush(
    frame: &mut SceneRenderFrame,
    cursor: &crate::terrain_workspace::TerrainBrushCursor,
    viewport: [f32; 2],
) {
    let outer = cursor.outer_footprint();
    let scale = [
        frame.width as f32 / viewport[0],
        frame.height as f32 / viewport[1],
    ];
    let project = |p: [f32; 2]| [p[0] * scale[0], p[1] * scale[1]];
    let (fill, edge) = if cursor.off_region {
        ([239, 164, 62, 55], [255, 205, 112, 255])
    } else if cursor.tool == crate::terrain_workspace::TerrainTool::PaintLayer {
        ([48, 215, 162, 75], [120, 255, 207, 255])
    } else {
        ([35, 170, 244, 75], [143, 227, 255, 255])
    };
    let center = project(cursor.center);
    for (index, point) in outer.iter().enumerate() {
        let a = project(*point);
        let b = project(outer[(index + 1) % outer.len()]);
        push_screen_triangle(frame, [center, a, b], fill);
        push_screen_line(frame, a, b, [16, 27, 38, 220], 4.0);
        push_screen_line(frame, a, b, edge, 2.0);
    }
    let inner = cursor.inner_footprint();
    for (index, point) in inner.iter().enumerate() {
        push_screen_line(
            frame,
            project(*point),
            project(inner[(index + 1) % inner.len()]),
            [edge[0], edge[1], edge[2], 160],
            1.1,
        );
    }
    push_screen_square(frame, center, 2.0, [245, 251, 255, 255]);
}

pub(super) fn push_screen_square(
    frame: &mut SceneRenderFrame,
    center: [f32; 2],
    half: f32,
    color: [u8; 4],
) {
    let min = [center[0] - half, center[1] - half];
    let max = [center[0] + half, center[1] + half];
    push_screen_triangle(frame, [min, [max[0], min[1]], max], color);
    push_screen_triangle(frame, [min, max, [min[0], max[1]]], color);
}

pub(super) fn push_screen_line(
    frame: &mut SceneRenderFrame,
    start: [f32; 2],
    end: [f32; 2],
    color: [u8; 4],
    width: f32,
) {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length < 0.5 {
        return;
    }
    let half = (width * 0.5).max(0.35);
    let nx = -dy / length * half;
    let ny = dx / length * half;
    let a = [start[0] + nx, start[1] + ny];
    let b = [end[0] + nx, end[1] + ny];
    let c = [end[0] - nx, end[1] - ny];
    let d = [start[0] - nx, start[1] - ny];
    push_screen_triangle(frame, [a, b, c], color);
    push_screen_triangle(frame, [a, c, d], color);
}

/// Identity of the editor terrain preview: the project root plus every terrain
/// node's stable UUID, component and world XZ origin. Any change requires a
/// fresh `RuntimeTerrainSet::prepare` before streaming continues.
pub(super) fn terrain_preview_signature(scene: &SceneGraph, project_root: &Path) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    project_root.hash(&mut hasher);
    let mut any = false;
    for (id, node) in scene.iter() {
        if !scene.is_valid_node(id) {
            continue;
        }
        let Some(terrain) = node.terrain.as_ref() else {
            continue;
        };
        any = true;
        node.uuid.hash(&mut hasher);
        terrain.asset.as_str().hash(&mut hasher);
        terrain.seed.hash(&mut hasher);
        terrain.lod_bias.to_bits().hash(&mut hasher);
        terrain.view_distance_m.to_bits().hash(&mut hasher);
        terrain.collision.hash(&mut hasher);
        terrain.height_exaggeration.to_bits().hash(&mut hasher);
        let origin = scene.world_matrix(id).transform_point3(Vec3::ZERO);
        origin.x.to_bits().hash(&mut hasher);
        origin.z.to_bits().hash(&mut hasher);
    }
    any.then(|| hasher.finish())
}
