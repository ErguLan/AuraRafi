//! Optional capsule movement against the runtime's authored box colliders.
//!
//! The capsule follows the world gravity axis. Translations are swept against
//! oriented colliders, with support normals returned to the caller.
use glam::Vec3;
use raf_core::scene::{Aabb, ColliderType, SceneGraph, SceneNodeId};

use crate::physics::shapes::BoxShape;
use crate::physics::spatial::SpatialIndex;
use crate::terrain::TerrainQuery;
use uuid::Uuid;

const EPSILON: f32 = 1.0e-4;
const MAX_CAST_STEPS: usize = 48;
const MAX_SLIDES: usize = 4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct CharacterSettings {
    pub up: Vec3,
    pub radius: f32,
    /// Full capsule height including both rounded ends.
    pub height: f32,
    pub max_slope_degrees: f32,
    pub support_distance: f32,
    pub max_step_height: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CharacterMovement {
    pub translation: Vec3,
    pub grounded: bool,
    pub support_normal: Vec3,
    pub support: Option<SceneNodeId>,
    pub support_terrain: bool,
    pub terrain_node: Option<Uuid>,
    pub terrain_height_m: Option<f32>,
    push: Option<(SceneNodeId, Vec3)>,
}

pub(crate) fn character_up(gravity: Vec3, inverted: bool) -> Vec3 {
    (if inverted { gravity } else { -gravity })
        .try_normalize()
        .unwrap_or(Vec3::Y)
}

/// Integrate one opt-in character within the existing fixed physics step.
pub(crate) fn step_character(
    scene: &mut SceneGraph,
    spatial: &SpatialIndex,
    owner: SceneNodeId,
    gravity: Vec3,
    dt: f32,
    advanced: bool,
    terrain: Option<&dyn TerrainQuery>,
    candidates: &mut Vec<SceneNodeId>,
) -> Result<(), String> {
    if !gravity.is_finite() || !dt.is_finite() || dt <= 0.0 {
        return Err("Invalid character timestep or gravity".into());
    }
    let node = scene.get(owner).ok_or("Character is missing")?;
    let gravity_scale = if node.rigid_body.use_gravity {
        if advanced {
            node.rigid_body.gravity_scale
        } else {
            1.0
        }
    } else {
        0.0
    };
    if !gravity_scale.is_finite() {
        return Err("Invalid character gravity scale".into());
    }
    let mut controller = node
        .character_controller
        .clone()
        .ok_or("Character controller is missing")?;
    controller.validate().map_err(str::to_owned)?;
    let up = character_up(gravity, gravity_scale < 0.0);
    let center = scene.world_matrix(owner).transform_point3(Vec3::ZERO);
    if !center.is_finite() {
        return Err("Invalid character transform".into());
    }
    let state = &mut controller.state;
    if state.up != Vec3::ZERO && state.up.dot(up) < 0.999 {
        state.grounded = false;
        state.vertical_velocity *= state.up.dot(up);
    }
    state.up = up;
    let support_delta = if state.grounded && state.terrain_support_uuid.is_none() {
        state
            .support_uuid
            .and_then(|uuid| {
                let (support_id, _) = scene
                    .iter()
                    .find(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid)?;
                let position = scene.world_matrix(support_id).transform_point3(Vec3::ZERO);
                state.support_position.map(|previous| position - previous)
            })
            .unwrap_or(Vec3::ZERO)
    } else {
        Vec3::ZERO
    };
    if !support_delta.is_finite() {
        return Err("Invalid platform movement".into());
    }
    if state.jump_requested && state.grounded {
        state.vertical_velocity =
            (2.0 * gravity.length() * gravity_scale.abs() * controller.jump_height).sqrt();
        state.grounded = false;
        state.support_uuid = None;
        state.support_position = None;
        state.terrain_support_uuid = None;
        state.terrain_support_height_m = None;
        state.terrain_support_normal = Vec3::ZERO;
    }
    state.jump_requested = false;
    state.vertical_velocity += gravity.dot(up) * gravity_scale * dt;
    let desired_velocity = state.desired_velocity - up * state.desired_velocity.dot(up);
    let desired = (desired_velocity + up * state.vertical_velocity) * dt + support_delta;
    let movement = move_character_with_terrain(
        scene,
        spatial,
        owner,
        center,
        desired,
        CharacterSettings {
            up,
            radius: controller.radius,
            height: controller.height,
            max_slope_degrees: controller.max_slope_degrees,
            support_distance: controller.support_distance,
            max_step_height: controller.max_step_height,
        },
        candidates,
        terrain,
    )
    .map_err(str::to_owned)?;
    let support = movement
        .support
        .and_then(|id| scene.get(id).map(|node| (id, node.uuid)));
    let support_position =
        support.map(|(id, _)| scene.world_matrix(id).transform_point3(Vec3::ZERO));
    let parent = scene.get(owner).and_then(|node| node.parent);
    let local_delta = if let Some(parent) = parent {
        let matrix = scene.world_matrix(parent);
        if matrix.determinant().abs() < 1e-8 {
            return Err("Character parent transform is singular".into());
        }
        matrix.inverse().transform_vector3(movement.translation)
    } else {
        movement.translation
    };
    if !local_delta.is_finite() {
        return Err("Character displacement is non-finite".into());
    }
    let state = &mut controller.state;
    state.grounded = movement.grounded;
    state.ground_normal = movement.support_normal;
    state.support_uuid = support.map(|(_, uuid)| uuid);
    state.support_position = support_position;
    if movement.support_terrain {
        state.terrain_support_uuid = movement.terrain_node;
        state.terrain_support_height_m = movement.terrain_height_m;
        state.terrain_support_normal = movement.support_normal;
    } else {
        state.terrain_support_uuid = None;
        state.terrain_support_height_m = None;
        state.terrain_support_normal = Vec3::ZERO;
    }
    if !movement.grounded && movement.support_normal != Vec3::ZERO {
        // Bound stored gravity while sliding, including concave seams.
        state.vertical_velocity = state.vertical_velocity.max(-8.);
    }
    if movement.grounded && state.vertical_velocity < 0.0 {
        state.vertical_velocity = 0.0;
    }
    if desired.dot(up) > 0.0 && movement.translation.dot(up) < desired.dot(up) - EPSILON {
        state.vertical_velocity = 0.0;
    }
    let node = scene.get_mut(owner).ok_or("Character disappeared")?;
    if !(node.position + local_delta).is_finite() {
        return Err("Character position overflow".into());
    }
    node.position += local_delta;
    node.rigid_body.velocity = movement.translation / dt;
    let character_mass = node.rigid_body.mass;
    node.character_controller = Some(controller);
    if let (true, Some((collider, normal))) = (advanced, movement.push) {
        let target = crate::physics_dynamics::collider_owner(scene, collider);
        if let Some(node) = scene.get_mut(target) {
            let body = &mut node.rigid_body;
            if body.enabled
                && body.body_type == raf_core::scene::RigidBodyType::Dynamic
                && !body.is_character
            {
                let approach = (desired_velocity - body.velocity).dot(-normal).max(0.0);
                let change = -normal * (approach * character_mass / (character_mass + body.mass));
                body.velocity += Vec3::from_array(std::array::from_fn(|i| {
                    if body.translation_locks[i] {
                        0.0
                    } else {
                        change[i]
                    }
                }));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Capsule {
    center: Vec3,
    up: Vec3,
    radius: f32,
    segment_half: f32,
}

impl Capsule {
    fn translated(self, offset: Vec3) -> Self {
        Self {
            center: self.center + offset,
            ..self
        }
    }

    fn bounds(self) -> Aabb {
        let extent = self.up.abs() * self.segment_half + Vec3::splat(self.radius);
        Aabb {
            min: self.center - extent,
            max: self.center + extent,
        }
    }
}

pub(crate) fn capsule_bounds(center: Vec3, up: Vec3, radius: f32, height: f32) -> BoxShape {
    let extent = up.abs() * (height * 0.5 - radius) + Vec3::splat(radius);
    BoxShape {
        center,
        edges: [Vec3::X * extent.x, Vec3::Y * extent.y, Vec3::Z * extent.z],
    }
}

#[derive(Clone, Copy)]
struct Hit {
    time: f32,
    normal: Vec3,
    entity: SceneNodeId,
}

/// Move and slide with a bounded downward support probe.
/// The caller owns gravity, jump state and applying the returned translation.
#[allow(dead_code)]
pub(crate) fn move_character(
    scene: &SceneGraph,
    spatial: &SpatialIndex,
    owner: SceneNodeId,
    center: Vec3,
    desired: Vec3,
    settings: CharacterSettings,
    candidates: &mut Vec<SceneNodeId>,
) -> Result<CharacterMovement, &'static str> {
    move_character_with_terrain(
        scene, spatial, owner, center, desired, settings, candidates, None,
    )
}

/// Move and slide against boxes and, when available, resident terrain.
pub(crate) fn move_character_with_terrain(
    scene: &SceneGraph,
    spatial: &SpatialIndex,
    owner: SceneNodeId,
    center: Vec3,
    desired: Vec3,
    settings: CharacterSettings,
    candidates: &mut Vec<SceneNodeId>,
    terrain: Option<&dyn TerrainQuery>,
) -> Result<CharacterMovement, &'static str> {
    let Some(terrain) = terrain.filter(|_| {
        settings.up.y >= 0.9
            && center.is_finite()
            && desired.is_finite()
            && settings.height.is_finite()
    }) else {
        return move_character_boxes(
            scene, spatial, owner, center, desired, settings, candidates, false,
        );
    };
    let bottom = center - settings.up * (settings.height * 0.5);
    let start = terrain.sample_at(bottom.x, bottom.z);
    let min_up = settings.max_slope_degrees.to_radians().cos();
    let walking = start
        .as_ref()
        .is_some_and(|sample| bottom.y - sample.height_m <= settings.support_distance + EPSILON);
    let supported = walking
        && start
            .as_ref()
            .is_some_and(|sample| sample.normal.y >= min_up);
    let mut drive = desired;
    if let Some(sample) = start.as_ref().filter(|s| walking && s.normal.y < min_up) {
        // Remove only the uphill input. Gravity still accelerates the slide,
        // even when the player keeps pressing into the slope.
        let downhill = Vec3::new(sample.normal.x, 0., sample.normal.z).normalize_or_zero();
        let into = drive.dot(downhill).min(0.);
        drive -= downhill * into;
        let fall = (-desired.y).max(0.);
        drive += downhill * (fall * sample.normal.y * sample.normal.cross(Vec3::Y).length());
    }
    let mut movement = move_character_boxes(
        scene, spatial, owner, center, drive, settings, candidates, supported,
    )?;
    let mut foot = bottom + movement.translation;
    let Some(mut surface) = terrain.sample_at(foot.x, foot.z) else {
        return Ok(movement);
    };
    let base = bottom
        .y
        .max(start.as_ref().map_or(bottom.y, |s| s.height_m));
    if walking
        && surface.height_m > foot.y + EPSILON
        && surface.height_m > base + EPSILON
        && (surface.normal.y < min_up
            || surface.height_m - base > settings.max_step_height + EPSILON)
    {
        // Sweep again instead of erasing both horizontal axes. At a discrete
        // ledge the top face has no lateral normal, so test axis separation.
        let mut lateral = drive;
        let normal = Vec3::new(surface.normal.x, 0., surface.normal.z).normalize_or_zero();
        if normal.dot(lateral) < -EPSILON {
            lateral -= normal * lateral.dot(normal);
        } else {
            let legal = |x, z| {
                terrain
                    .height_at(x, z)
                    .is_some_and(|y| y <= base + settings.max_step_height + EPSILON)
            };
            if !legal(bottom.x + drive.x, bottom.z) {
                lateral.x = 0.;
            }
            if !legal(bottom.x, bottom.z + drive.z) {
                lateral.z = 0.;
            }
            if lateral == drive {
                lateral.x = 0.;
                lateral.z = 0.;
            }
        }
        movement = move_character_boxes(
            scene, spatial, owner, center, lateral, settings, candidates, supported,
        )?;
        foot = bottom + movement.translation;
        let Some(hit) = terrain.sample_at(foot.x, foot.z) else {
            return Ok(movement);
        };
        surface = hit;
        if surface.height_m > base + settings.max_step_height + EPSILON {
            movement = move_character_boxes(
                scene,
                spatial,
                owner,
                center,
                Vec3::Y * desired.y,
                settings,
                candidates,
                supported,
            )?;
            foot = bottom + movement.translation;
            let Some(hit) = terrain.sample_at(foot.x, foot.z) else {
                return Ok(movement);
            };
            surface = hit;
        }
    }
    let gap = foot.y - surface.height_m;
    let descending = desired.dot(settings.up) <= EPSILON;
    let walkable = surface.normal.y >= min_up;
    let snap = descending
        && supported
        && walkable
        && !movement.grounded
        && gap > EPSILON
        && gap <= settings.support_distance;
    if gap < -EPSILON || snap {
        let adjust = Vec3::Y * (-gap);
        let capsule = Capsule {
            center: center + movement.translation,
            up: settings.up,
            radius: settings.radius,
            segment_half: settings.height * 0.5 - settings.radius,
        };
        if let Some(hit) = cast(
            scene,
            spatial,
            owner,
            scene.get(owner).ok_or("Character is missing")?,
            capsule,
            adjust,
            candidates,
        )? {
            if adjust.y > 0. && walking {
                // No headroom. Keep the previous safe support instead of inserting
                // the capsule into a ceiling on the next tick.
                movement.translation = Vec3::ZERO;
                if let Some(old) = start {
                    set_terrain_contact(&mut movement, old, supported && descending);
                }
                return Ok(movement);
            }
            movement.translation += adjust * hit.time;
            if hit.normal.dot(settings.up) >= min_up {
                movement.support = Some(hit.entity);
                movement.grounded = true;
                movement.support_normal = hit.normal;
            }
            return Ok(movement);
        }
        movement.translation += adjust;
    }
    if descending
        && gap <= settings.support_distance + EPSILON
        && (!movement.grounded || gap < -EPSILON)
    {
        set_terrain_contact(&mut movement, surface, walkable);
    }
    Ok(movement)
}
fn set_terrain_contact(
    movement: &mut CharacterMovement,
    sample: crate::terrain::TerrainSample,
    walkable: bool,
) {
    movement.support = None;
    movement.support_normal = sample.normal;
    movement.grounded = walkable;
    movement.support_terrain = walkable;
    movement.terrain_node = walkable.then_some(sample.node);
    movement.terrain_height_m = walkable.then_some(sample.height_m);
}

#[allow(clippy::too_many_arguments)]
fn move_character_boxes(
    scene: &SceneGraph,
    spatial: &SpatialIndex,
    owner: SceneNodeId,
    center: Vec3,
    desired: Vec3,
    settings: CharacterSettings,
    candidates: &mut Vec<SceneNodeId>,
    on_terrain: bool,
) -> Result<CharacterMovement, &'static str> {
    if !center.is_finite()
        || !desired.is_finite()
        || !settings.up.is_finite()
        || (settings.up.length_squared() - 1.0).abs() > 1e-3
        || !settings.radius.is_finite()
        || settings.radius <= 0.0
        || !settings.height.is_finite()
        || settings.height < settings.radius * 2.0
        || !settings.max_slope_degrees.is_finite()
        || !(0.0..90.0).contains(&settings.max_slope_degrees)
        || !settings.support_distance.is_finite()
        || settings.support_distance < 0.0
        || !settings.max_step_height.is_finite()
        || settings.max_step_height < 0.0
    {
        return Err("Invalid capsule controller settings");
    }
    let owner_node = scene.get(owner).ok_or("Character is missing")?;
    let capsule = Capsule {
        center,
        up: settings.up,
        radius: settings.radius,
        segment_half: settings.height * 0.5 - settings.radius,
    };
    let mut position = capsule;
    let mut translation = Vec3::ZERO;
    let mut remaining = desired;
    let mut push = None;
    for _ in 0..MAX_SLIDES {
        spatial.query(position.bounds(), candidates);
        let mut deepest: Option<(f32, Vec3)> = None;
        for &id in candidates.iter() {
            if id == owner {
                continue;
            }
            let Some(node) = scene.get(id) else {
                continue;
            };
            if node.collider.collider_type != ColliderType::Aabb
                || (node.rigid_body.enabled && node.rigid_body.is_trigger)
                || !owner_node.collider.interacts_with(&node.collider)
            {
                continue;
            }
            let shape = spatial.shape(id).ok_or("Invalid character obstacle")?;
            let (distance, normal) = capsule_box_distance(position, shape)?;
            if distance < -EPSILON && deepest.is_none_or(|old| distance < old.0) {
                deepest = Some((distance, normal));
            }
        }
        let Some((distance, normal)) = deepest else {
            break;
        };
        let correction = normal * (-distance + EPSILON);
        position = position.translated(correction);
        translation += correction;
    }
    spatial.query(position.bounds(), candidates);
    for &id in candidates.iter() {
        if id == owner {
            continue;
        }
        let Some(node) = scene.get(id) else {
            continue;
        };
        if node.collider.collider_type != ColliderType::Aabb
            || (node.rigid_body.enabled && node.rigid_body.is_trigger)
            || !owner_node.collider.interacts_with(&node.collider)
        {
            continue;
        }
        let shape = spatial.shape(id).ok_or("Invalid character obstacle")?;
        if capsule_box_distance(position, shape)?.0 < -EPSILON {
            return Err("Character penetration could not be resolved");
        }
    }
    let min_up = settings.max_slope_degrees.to_radians().cos();
    let was_grounded = on_terrain
        || if settings.support_distance > 0.0 {
            cast(
                scene,
                spatial,
                owner,
                owner_node,
                position,
                -settings.up * settings.support_distance,
                candidates,
            )?
            .is_some_and(|hit| hit.normal.dot(settings.up) >= min_up)
        } else {
            false
        };
    for _ in 0..MAX_SLIDES {
        if remaining.length_squared() <= EPSILON * EPSILON {
            break;
        }
        let Some(hit) = cast(
            scene, spatial, owner, owner_node, position, remaining, candidates,
        )?
        else {
            translation += remaining;
            position = position.translated(remaining);
            break;
        };
        if was_grounded
            && desired.dot(settings.up) <= 0.0
            && hit.normal.dot(settings.up) >= -EPSILON
            && hit.normal.dot(settings.up) < min_up
            && settings.max_step_height > 0.0
        {
            let horizontal = remaining - settings.up * remaining.dot(settings.up);
            let up = settings.up * settings.max_step_height;
            if horizontal.length_squared() > EPSILON * EPSILON
                && cast(scene, spatial, owner, owner_node, position, up, candidates)?.is_none()
            {
                let raised = position.translated(up);
                if cast(
                    scene, spatial, owner, owner_node, raised, horizontal, candidates,
                )?
                .is_none()
                {
                    let down =
                        -settings.up * (settings.max_step_height + settings.support_distance);
                    if let Some(landing) = cast(
                        scene,
                        spatial,
                        owner,
                        owner_node,
                        raised.translated(horizontal),
                        down,
                        candidates,
                    )? {
                        if landing.normal.dot(settings.up) >= min_up {
                            let step = up
                                + horizontal
                                + down * (landing.time - EPSILON / down.length()).max(0.0);
                            translation += step;
                            position = position.translated(step);
                            break;
                        }
                    }
                }
            }
        }
        if push.is_none()
            && hit.normal.dot(settings.up).abs() < 0.5
            && scene
                .get(crate::physics_dynamics::collider_owner(scene, hit.entity))
                .is_some_and(|node| {
                    node.rigid_body.enabled
                        && node.rigid_body.body_type == raf_core::scene::RigidBodyType::Dynamic
                        && !node.rigid_body.is_character
                })
        {
            push = Some((hit.entity, hit.normal));
        }
        let distance = remaining.length();
        let safe_time = (hit.time - EPSILON / distance).max(0.0);
        let traveled = remaining * safe_time;
        translation += traveled;
        position = position.translated(traveled);
        remaining *= 1.0 - safe_time;
        let normal_up = hit.normal.dot(settings.up);
        if normal_up >= 0. && normal_up < min_up {
            // Project player input first. Clipping Y after projection used to
            // push back into the same face at t=0 on every slide iteration.
            let side = (hit.normal - settings.up * normal_up).normalize_or_zero();
            remaining -= side * remaining.dot(side).min(0.);
        }
        remaining -= hit.normal * remaining.dot(hit.normal).min(0.);
    }
    let support = if desired.dot(settings.up) <= 0.0 && settings.support_distance > 0.0 {
        cast(
            scene,
            spatial,
            owner,
            owner_node,
            position,
            -settings.up * settings.support_distance,
            candidates,
        )?
        .filter(|hit| hit.normal.dot(settings.up) >= settings.max_slope_degrees.to_radians().cos())
    } else {
        None
    };
    Ok(CharacterMovement {
        translation,
        grounded: support.is_some(),
        support_normal: support.map_or(Vec3::ZERO, |hit| hit.normal),
        support: support.map(|hit| hit.entity),
        support_terrain: false,
        terrain_node: None,
        terrain_height_m: None,
        push,
    })
}

fn cast(
    scene: &SceneGraph,
    spatial: &SpatialIndex,
    owner: SceneNodeId,
    owner_node: &raf_core::scene::SceneNode,
    capsule: Capsule,
    delta: Vec3,
    candidates: &mut Vec<SceneNodeId>,
) -> Result<Option<Hit>, &'static str> {
    let start = capsule.bounds();
    let end = capsule.translated(delta).bounds();
    spatial.query(
        Aabb {
            min: start.min.min(end.min) - Vec3::splat(EPSILON),
            max: start.max.max(end.max) + Vec3::splat(EPSILON),
        },
        candidates,
    );
    let mut nearest: Option<Hit> = None;
    for &id in candidates.iter() {
        if id == owner {
            continue;
        }
        let Some(node) = scene.get(id) else {
            continue;
        };
        if node.collider.collider_type != ColliderType::Aabb
            || (node.rigid_body.enabled && node.rigid_body.is_trigger)
            || !owner_node.collider.interacts_with(&node.collider)
        {
            continue;
        }
        let shape = spatial.shape(id).ok_or("Invalid character obstacle")?;
        if let Some((time, normal)) = cast_box(capsule, delta, shape)? {
            if nearest.is_none_or(|old| time < old.time) {
                nearest = Some(Hit {
                    time,
                    normal,
                    entity: id,
                });
            }
        }
    }
    Ok(nearest)
}

/// Exact closest segment/box distance for orthogonal box axes. The scalar
/// distance function is piecewise quadratic, so each interval has one minimum.
fn capsule_box_distance(capsule: Capsule, shape: BoxShape) -> Result<(f32, Vec3), &'static str> {
    let extents = Vec3::new(
        shape.edges[0].length(),
        shape.edges[1].length(),
        shape.edges[2].length(),
    );
    if extents.min_element() <= 1e-8 {
        return Err("Degenerate character obstacle");
    }
    let basis = [
        shape.edges[0] / extents.x,
        shape.edges[1] / extents.y,
        shape.edges[2] / extents.z,
    ];
    if basis[0].dot(basis[1]).abs() > 1e-4
        || basis[0].dot(basis[2]).abs() > 1e-4
        || basis[1].dot(basis[2]).abs() > 1e-4
    {
        return Err("Sheared character obstacle is unsupported");
    }
    let start_world = capsule.center - capsule.up * capsule.segment_half - shape.center;
    let segment_world = capsule.up * (capsule.segment_half * 2.0);
    let start = Vec3::new(
        start_world.dot(basis[0]),
        start_world.dot(basis[1]),
        start_world.dot(basis[2]),
    );
    let segment = Vec3::new(
        segment_world.dot(basis[0]),
        segment_world.dot(basis[1]),
        segment_world.dot(basis[2]),
    );
    let mut breaks = [0.0_f32; 8];
    let mut count = 2;
    breaks[1] = 1.0;
    for axis in 0..3 {
        if segment[axis].abs() <= 1e-8 {
            continue;
        }
        for side in [-extents[axis], extents[axis]] {
            let t = (side - start[axis]) / segment[axis];
            if t > 0.0 && t < 1.0 {
                breaks[count] = t;
                count += 1;
            }
        }
    }
    breaks[..count].sort_unstable_by(f32::total_cmp);
    let mut best_t = 0.0;
    let mut best = f32::INFINITY;
    for pair in breaks[..count].windows(2) {
        let midpoint = (pair[0] + pair[1]) * 0.5;
        let mut numerator = 0.0;
        let mut denominator = 0.0;
        for axis in 0..3 {
            let value = start[axis] + segment[axis] * midpoint;
            let boundary = if value < -extents[axis] {
                -extents[axis]
            } else if value > extents[axis] {
                extents[axis]
            } else {
                continue;
            };
            numerator += segment[axis] * (start[axis] - boundary);
            denominator += segment[axis] * segment[axis];
        }
        let t = if denominator > 0.0 {
            (-numerator / denominator).clamp(pair[0], pair[1])
        } else {
            pair[0]
        };
        let point = start + segment * t;
        let closest = point.clamp(-extents, extents);
        let distance = (point - closest).length_squared();
        if distance < best {
            best = distance;
            best_t = t;
        }
    }
    let point = start + segment * best_t;
    let closest = point.clamp(-extents, extents);
    let local_delta = point - closest;
    let distance = local_delta.length();
    if distance <= 1e-8 {
        // The segment is inside the box. Return a separating normal and a
        // negative distance, allowing overlap queries to report the contact.
        // Separate the entire capsule segment, including the far endpoint.
        let end = start + segment;
        let positive = extents - start.min(end);
        let negative = extents + start.max(end);
        let clearance = positive.min(negative);
        let axis = if clearance.x <= clearance.y && clearance.x <= clearance.z {
            0
        } else if clearance.y <= clearance.z {
            1
        } else {
            2
        };
        let sign = if negative[axis] < positive[axis] {
            -1.0
        } else {
            1.0
        };
        return Ok((-capsule.radius - clearance[axis], basis[axis] * sign));
    }
    let local_normal = local_delta / distance;
    let normal = basis[0] * local_normal.x + basis[1] * local_normal.y + basis[2] * local_normal.z;
    Ok((distance - capsule.radius, normal))
}

/// Test a capsule against an oriented box using its real curved boundary.
pub(crate) fn capsule_overlaps_box(
    center: Vec3,
    up: Vec3,
    radius: f32,
    height: f32,
    shape: BoxShape,
) -> Result<bool, &'static str> {
    if !center.is_finite()
        || !up.is_finite()
        || (up.length_squared() - 1.0).abs() > 1e-3
        || !radius.is_finite()
        || !height.is_finite()
        || radius <= 0.0
        || height < 2.0 * radius
    {
        return Err("Invalid capsule");
    }
    let capsule = Capsule {
        center,
        up,
        radius,
        segment_half: height * 0.5 - radius,
    };
    Ok(capsule_box_distance(capsule, shape)?.0 <= 0.0)
}

/// Return the impact fraction and normal along a capsule translation.
pub(crate) fn capsule_box_separation(
    center: Vec3,
    up: Vec3,
    radius: f32,
    height: f32,
    shape: BoxShape,
) -> Result<(f32, Vec3), &'static str> {
    capsule_box_distance(
        Capsule {
            center,
            up,
            radius,
            segment_half: height * 0.5 - radius,
        },
        shape,
    )
}

pub(crate) fn sweep_capsule_box(
    center: Vec3,
    up: Vec3,
    radius: f32,
    height: f32,
    delta: Vec3,
    shape: BoxShape,
) -> Result<Option<(f32, Vec3)>, &'static str> {
    if !center.is_finite()
        || !up.is_finite()
        || (up.length_squared() - 1.0).abs() > 1e-3
        || !delta.is_finite()
        || !radius.is_finite()
        || !height.is_finite()
        || radius <= 0.0
        || height < 2.0 * radius
    {
        return Err("Invalid capsule");
    }
    cast_box(
        Capsule {
            center,
            up,
            radius,
            segment_half: height * 0.5 - radius,
        },
        delta,
        shape,
    )
}

fn cast_box(
    capsule: Capsule,
    delta: Vec3,
    shape: BoxShape,
) -> Result<Option<(f32, Vec3)>, &'static str> {
    let mut time = 0.0_f32;
    for _ in 0..MAX_CAST_STEPS {
        let (distance, normal) = capsule_box_distance(capsule.translated(delta * time), shape)?;
        if distance <= EPSILON {
            return if delta.dot(normal) < -1e-7 {
                Ok(Some((time, normal)))
            } else {
                Ok(None)
            };
        }
        let closing = -delta.dot(normal);
        if closing <= 1e-8 {
            return Ok(None);
        }
        time += distance / closing;
        if time > 1.0 {
            return Ok(None);
        }
    }
    Err("Capsule cast did not converge")
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::{Primitive, RigidBodyType};

    fn make_box(scene: &mut SceneGraph, position: Vec3, scale: Vec3) -> SceneNodeId {
        let id = scene.add_root_with_primitive("box", Primitive::Cube);
        let node = scene.get_mut(id).unwrap();
        node.position = position;
        node.scale = scale;
        node.collider.collider_type = ColliderType::Aabb;
        node.collider.aabb = Aabb {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        };
        id
    }

    fn settings() -> CharacterSettings {
        CharacterSettings {
            up: Vec3::Y,
            radius: 0.5,
            height: 2.0,
            max_slope_degrees: 45.0,
            support_distance: 0.1,
            max_step_height: 0.3,
        }
    }

    #[test]
    fn capsule_ground_support_ends_after_leaving_the_platform() {
        let mut scene = SceneGraph::new();
        let floor = make_box(&mut scene, Vec3::ZERO, Vec3::new(4.0, 1.0, 4.0));
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.5002, 0.0), Vec3::ONE);
        scene.get_mut(owner).unwrap().rigid_body.body_type = RigidBodyType::Dynamic;
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[floor, owner]);
        let mut candidates = Vec::new();
        let standing = move_character(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 1.5002, 0.0),
            Vec3::ZERO,
            settings(),
            &mut candidates,
        )
        .unwrap();
        assert!(standing.grounded);
        assert_eq!(standing.support, Some(floor));
        assert!(standing.support_normal.y > 0.99);
        let air = move_character(
            &scene,
            &spatial,
            owner,
            Vec3::new(3.0, 1.5002, 0.0),
            Vec3::new(0.0, -0.1, 0.0),
            settings(),
            &mut candidates,
        )
        .unwrap();
        assert!(!air.grounded);
        assert!(air.translation.y < -0.09);
    }

    #[test]
    fn capsule_rounded_corner_avoids_box_broadphase_false_hit() {
        let shape = BoxShape {
            center: Vec3::ZERO,
            edges: [Vec3::X * 0.5, Vec3::Y * 0.5, Vec3::Z * 0.5],
        };
        let capsule = Capsule {
            center: Vec3::new(0.95, 0.95, 0.0),
            up: Vec3::Y,
            radius: 0.5,
            segment_half: 0.0,
        };
        let (gap, normal) = capsule_box_distance(capsule, shape).unwrap();
        assert!(gap > 0.13 && gap < 0.14);
        assert!(normal.x > 0.7 && normal.y > 0.7);
        assert!(cast_box(capsule, Vec3::X, shape).unwrap().is_none());
    }

    #[test]
    fn capsule_cast_finds_thin_floor_at_high_speed() {
        let shape = BoxShape {
            center: Vec3::ZERO,
            edges: [Vec3::X * 5.0, Vec3::Y * 0.05, Vec3::Z * 5.0],
        };
        let capsule = Capsule {
            center: Vec3::Y * 5.0,
            up: Vec3::Y,
            radius: 0.5,
            segment_half: 0.5,
        };
        let (time, normal) = cast_box(capsule, Vec3::Y * -10.0, shape).unwrap().unwrap();
        assert!((time - 0.395).abs() < 0.001);
        assert!(normal.y > 0.99);
    }

    #[test]
    fn capsule_climbs_small_step_and_stays_on_its_top() {
        let mut scene = SceneGraph::new();
        let floor = make_box(
            &mut scene,
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(10.0, 1.0, 10.0),
        );
        let step = make_box(
            &mut scene,
            Vec3::new(1.0, 0.1, 0.0),
            Vec3::new(1.0, 0.2, 2.0),
        );
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.0002, 0.0), Vec3::ONE);
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[floor, step, owner]);
        let mut candidates = Vec::new();
        let result = move_character(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 1.0002, 0.0),
            Vec3::new(1.0, -0.05, 0.0),
            settings(),
            &mut candidates,
        )
        .unwrap();
        assert!(result.translation.x > 0.9);
        assert!(result.translation.y > 0.15);
        assert!(result.grounded);
        assert_eq!(result.support, Some(step));
    }

    #[test]
    fn capsule_overlap_respects_rounded_corners() {
        let shape = BoxShape {
            center: Vec3::ZERO,
            edges: [Vec3::X * 0.5, Vec3::Y * 0.5, Vec3::Z * 0.5],
        };
        assert!(
            !capsule_overlaps_box(Vec3::new(0.95, 0.95, 0.0), Vec3::Y, 0.5, 1.0, shape).unwrap()
        );
        assert!(capsule_overlaps_box(Vec3::new(0.7, 0.7, 0.0), Vec3::Y, 0.5, 1.0, shape).unwrap());
    }

    #[test]
    fn character_support_works_with_sideways_gravity() {
        let mut scene = SceneGraph::new();
        let wall = make_box(&mut scene, Vec3::ZERO, Vec3::new(1.0, 10.0, 10.0));
        let owner = make_box(&mut scene, Vec3::new(1.5002, 0.0, 0.0), Vec3::ONE);
        scene.get_mut(owner).unwrap().character_controller = Some(Default::default());
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[wall, owner]);
        let mut candidates = Vec::new();
        step_character(
            &mut scene,
            &spatial,
            owner,
            Vec3::new(-9.81, 0.0, 0.0),
            1.0 / 60.0,
            false,
            None,
            &mut candidates,
        )
        .unwrap();
        let state = &scene
            .get(owner)
            .unwrap()
            .character_controller
            .as_ref()
            .unwrap()
            .state;
        assert!(state.grounded);
        assert!(state.ground_normal.x > 0.99);
        assert_eq!(state.support_uuid, Some(scene.get(wall).unwrap().uuid));
    }

    #[test]
    fn character_follows_translating_support_and_jumps() {
        let mut scene = SceneGraph::new();
        let floor = make_box(&mut scene, Vec3::ZERO, Vec3::new(10.0, 1.0, 10.0));
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.5002, 0.0), Vec3::ONE);
        scene.get_mut(owner).unwrap().character_controller = Some(Default::default());
        let mut spatial = SpatialIndex::default();
        let mut candidates = Vec::new();
        spatial.rebuild(&scene, &[floor, owner]);
        step_character(
            &mut scene,
            &spatial,
            owner,
            Vec3::new(0.0, -9.81, 0.0),
            1.0 / 60.0,
            false,
            None,
            &mut candidates,
        )
        .unwrap();
        assert!(
            scene
                .get(owner)
                .unwrap()
                .character_controller
                .as_ref()
                .unwrap()
                .state
                .grounded
        );
        scene.get_mut(floor).unwrap().position.x = 1.0;
        spatial.rebuild(&scene, &[floor, owner]);
        step_character(
            &mut scene,
            &spatial,
            owner,
            Vec3::new(0.0, -9.81, 0.0),
            1.0 / 60.0,
            false,
            None,
            &mut candidates,
        )
        .unwrap();
        assert!(scene.get(owner).unwrap().position.x > 0.99);
        scene
            .get_mut(owner)
            .unwrap()
            .character_controller
            .as_mut()
            .unwrap()
            .state
            .jump_requested = true;
        spatial.rebuild(&scene, &[floor, owner]);
        let before = scene.get(owner).unwrap().position.y;
        step_character(
            &mut scene,
            &spatial,
            owner,
            Vec3::new(0.0, -9.81, 0.0),
            1.0 / 60.0,
            false,
            None,
            &mut candidates,
        )
        .unwrap();
        assert!(scene.get(owner).unwrap().position.y > before);
        assert!(
            !scene
                .get(owner)
                .unwrap()
                .character_controller
                .as_ref()
                .unwrap()
                .state
                .grounded
        );
    }

    #[test]
    fn character_capsule_crosses_sensor_and_emits_enter_and_exit() {
        use crate::physics::PhysicsWorld;
        use raf_script::physics_api::PhysicsEventKind;
        let mut scene = SceneGraph::new();
        let sensor = make_box(&mut scene, Vec3::ZERO, Vec3::ONE);
        let body = &mut scene.get_mut(sensor).unwrap().rigid_body;
        body.enabled = true;
        body.is_trigger = true;
        let owner = make_box(&mut scene, Vec3::new(-4.0, 0.0, 0.0), Vec3::ONE);
        let node = scene.get_mut(owner).unwrap();
        node.collider.aabb = Aabb {
            min: Vec3::splat(-0.2),
            max: Vec3::splat(0.2),
        };
        node.rigid_body.enabled = true;
        node.rigid_body.is_character = true;
        node.rigid_body.body_type = RigidBodyType::Dynamic;
        let mut controller = raf_core::scene::CharacterController {
            radius: 0.2,
            height: 0.4,
            ..Default::default()
        };
        controller.state.desired_velocity = Vec3::X * 100.0;
        node.character_controller = Some(controller);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        physics
            .step_with_settings(&mut scene, 0.1, Vec3::ZERO, true)
            .unwrap();
        assert!(scene.get(owner).unwrap().position.x > 5.0);
        let events = physics.events();
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == PhysicsEventKind::TriggerEnter)
                .count(),
            2
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == PhysicsEventKind::TriggerExit)
                .count(),
            2
        );
    }

    use crate::terrain::{TerrainQuery, TerrainSample};
    use raf_core::terrain::ChunkCoord;
    use uuid::Uuid;

    const TERRAIN_TEST_NODE: Uuid = Uuid::nil();

    struct TestPlane {
        base: f32,
        slope_x: f32,
        slope_z: f32,
        friction: f32,
    }

    impl TestPlane {
        fn sample(&self, x: f32, z: f32) -> TerrainSample {
            let height = self.base + self.slope_x * x + self.slope_z * z;
            let normal = Vec3::new(-self.slope_x, 1.0, -self.slope_z).normalize();
            TerrainSample {
                height_m: height,
                normal,
                slope_degrees: normal.y.clamp(-1.0, 1.0).acos().to_degrees(),
                node: TERRAIN_TEST_NODE,
                chunk: ChunkCoord::new(0, 0),
                lod: 0,
                layer_index: 0,
                layer_friction: self.friction,
                layer_restitution: 0.0,
            }
        }
    }

    impl TerrainQuery for TestPlane {
        fn sample_at(&self, x: f32, z: f32) -> Option<TerrainSample> {
            Some(self.sample(x, z))
        }
    }

    struct TestStep {
        step_x: f32,
        height: f32,
    }

    impl TestStep {
        fn sample(&self, x: f32) -> TerrainSample {
            TerrainSample {
                height_m: if x >= self.step_x { self.height } else { 0.0 },
                normal: Vec3::Y,
                slope_degrees: 0.0,
                node: TERRAIN_TEST_NODE,
                chunk: ChunkCoord::new(0, 0),
                lod: 0,
                layer_index: 0,
                layer_friction: 0.8,
                layer_restitution: 0.0,
            }
        }
    }

    impl TerrainQuery for TestStep {
        fn sample_at(&self, x: f32, _z: f32) -> Option<TerrainSample> {
            Some(self.sample(x))
        }
    }

    #[test]
    fn terrain_character_lands_on_a_slope() {
        let mut scene = SceneGraph::new();
        let owner = make_box(&mut scene, Vec3::new(0.0, 5.5, 0.0), Vec3::ONE);
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[owner]);
        let mut candidates = Vec::new();
        let terrain = TestPlane {
            base: 0.0,
            slope_x: 20.0f32.to_radians().tan(),
            slope_z: 0.0,
            friction: 0.8,
        };
        let movement = move_character_with_terrain(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 5.5, 0.0),
            Vec3::new(0.0, -5.0, 0.0),
            settings(),
            &mut candidates,
            Some(&terrain),
        )
        .unwrap();
        assert!(movement.grounded);
        assert!(movement.support_terrain);
        assert_eq!(movement.terrain_node, Some(TERRAIN_TEST_NODE));
        assert!((movement.translation.y + 4.5).abs() < 1.0e-3);
        assert!(movement.support_normal.y > 0.9 && movement.support_normal.y < 1.0);
        assert!(movement.support.is_none());
    }

    #[test]
    fn terrain_character_slope_above_limit_blocks_horizontal_motion() {
        let mut scene = SceneGraph::new();
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.0002, 0.0), Vec3::ONE);
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[owner]);
        let mut candidates = Vec::new();
        let terrain = TestPlane {
            base: 0.0,
            slope_x: 60.0f32.to_radians().tan(),
            slope_z: 0.0,
            friction: 0.8,
        };
        let movement = move_character_with_terrain(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 1.0002, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            settings(),
            &mut candidates,
            Some(&terrain),
        )
        .unwrap();
        assert!(movement.translation.x.abs() < 1.0e-3);
        assert!(movement.translation.z.abs() < 1.0e-3);
        assert!(!movement.grounded);
        assert!(!movement.support_terrain);
    }

    #[test]
    fn terrain_character_steps_up_within_the_configured_height() {
        let mut scene = SceneGraph::new();
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.0002, 0.0), Vec3::ONE);
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[owner]);
        let mut candidates = Vec::new();
        let terrain = TestStep {
            step_x: 0.5,
            height: 0.2,
        };
        let movement = move_character_with_terrain(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 1.0002, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            settings(),
            &mut candidates,
            Some(&terrain),
        )
        .unwrap();
        assert!(movement.translation.x > 0.99);
        assert!((movement.translation.y - 0.2).abs() < 1.0e-3);
        assert!(movement.grounded);
        assert!(movement.support_terrain);
    }

    #[test]
    fn terrain_character_blocks_a_step_above_the_configured_height() {
        let mut scene = SceneGraph::new();
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.0002, 0.0), Vec3::ONE);
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[owner]);
        let mut candidates = Vec::new();
        let terrain = TestStep {
            step_x: 0.5,
            height: 0.5,
        };
        let movement = move_character_with_terrain(
            &scene,
            &spatial,
            owner,
            Vec3::new(0.0, 1.0002, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            settings(),
            &mut candidates,
            Some(&terrain),
        )
        .unwrap();
        assert!(movement.translation.x.abs() < 1.0e-3);
        assert!(movement.translation.y.abs() < 1.0e-3);
    }

    #[test]
    fn terrain_character_slides_across_steep_faces_and_can_exit() {
        let mut scene = SceneGraph::new();
        let origin = Vec3::Y;
        let actor = make_box(&mut scene, origin, Vec3::ONE);
        scene.get_mut(actor).unwrap().character_controller = Some(Default::default());
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[actor]);
        let steep = TestPlane {
            base: 0.,
            slope_x: 1.8,
            slope_z: 0.,
            friction: 0.8,
        };
        let mut scratch = Vec::new();
        for tick in 0..45 {
            let state = &mut scene
                .get_mut(actor)
                .unwrap()
                .character_controller
                .as_mut()
                .unwrap()
                .state;
            state.desired_velocity = if tick < 20 {
                Vec3::X + Vec3::Z
            } else {
                Vec3::NEG_X
            };
            step_character(
                &mut scene,
                &spatial,
                actor,
                Vec3::NEG_Y * 9.81,
                1. / 60.,
                true,
                Some(&steep),
                &mut scratch,
            )
            .unwrap();
            let pos = scene.get(actor).unwrap().position;
            assert!(pos.y >= 1. + pos.x * 1.8 - 0.001, "{pos:?}");
            if tick == 19 {
                assert!(pos.x < -0.1 && pos.z > 0.29, "{pos:?}");
            }
        }
        let end = scene.get(actor).unwrap().position;
        assert!(end.x < -0.5 && end.y < 0.3, "{end:?}");
    }

    #[test]
    fn terrain_character_wall_allows_falling_and_lateral_escape() {
        let mut scene = SceneGraph::new();
        let origin = Vec3::new(0., 3., 0.);
        let actor = make_box(&mut scene, origin, Vec3::ONE);
        let wall = make_box(&mut scene, Vec3::new(1., 2., 0.), Vec3::new(1., 14., 12.));
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[actor, wall]);
        let motion = move_character(
            &scene,
            &spatial,
            actor,
            origin,
            Vec3::new(0.13, -0.2, 0.14),
            settings(),
            &mut Vec::new(),
        )
        .unwrap();
        assert!(
            motion.translation.x.abs() < 0.001
                && motion.translation.y < -0.19
                && motion.translation.z > 0.13
        );
        let step = TestStep {
            step_x: 0.5,
            height: 2.,
        };
        let origin = Vec3::Y;
        spatial.rebuild(&scene, &[actor]);
        let along = move_character_with_terrain(
            &scene,
            &spatial,
            actor,
            origin,
            Vec3::new(0.6, -0.01, 0.21),
            settings(),
            &mut Vec::new(),
            Some(&step),
        )
        .unwrap();
        assert!(along.translation.x.abs() < 0.001 && along.translation.z > 0.2 && along.grounded);
    }

    #[test]
    fn terrain_character_records_terrain_support_state() {
        let mut scene = SceneGraph::new();
        let owner = make_box(&mut scene, Vec3::new(0.0, 1.5, 0.0), Vec3::ONE);
        scene.get_mut(owner).unwrap().character_controller = Some(Default::default());
        let mut spatial = SpatialIndex::default();
        spatial.rebuild(&scene, &[owner]);
        let mut candidates = Vec::new();
        let terrain = TestPlane {
            base: 0.0,
            slope_x: 10.0f32.to_radians().tan(),
            slope_z: 0.0,
            friction: 0.8,
        };
        for _ in 0..30 {
            step_character(
                &mut scene,
                &spatial,
                owner,
                Vec3::new(0.0, -9.81, 0.0),
                1.0 / 60.0,
                false,
                Some(&terrain),
                &mut candidates,
            )
            .unwrap();
        }
        let state = &scene
            .get(owner)
            .unwrap()
            .character_controller
            .as_ref()
            .unwrap()
            .state;
        assert!(state.grounded);
        assert_eq!(state.terrain_support_uuid, Some(TERRAIN_TEST_NODE));
        assert!(state.terrain_support_height_m.is_some());
        assert!(state.terrain_support_normal.y > 0.9);
        assert!(state.support_uuid.is_none());
    }
}
