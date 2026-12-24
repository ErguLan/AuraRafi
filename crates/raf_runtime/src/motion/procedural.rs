//! Procedural motion layer: body binding, IK reach, look-at, avoidance and
//! world-space grips driven per tick over scene base transforms.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

use glam::{Mat4, Quat, Vec3};
use raf_assets::motion_asset::load_body;
use raf_core::motion::{BodyChain, ProceduralCommand};
use raf_core::scene::{IkChain, SceneGraph, SceneNodeId};
use serde_json::{json, Value};
use uuid::Uuid;

use super::util::{
    find_node_by_uuid, finite_vec3, matrix_rotation, node_valid, quat_to_rotation_degrees,
    world_position,
};

const MAX_BODIES: usize = 64;
const MAX_REACH_TASKS_PER_BODY: usize = 32;
const MAX_GRIPS_PER_BODY: usize = 16;
const LOOK_MAX_YAW_DEGREES: f32 = 65.0;
const LOOK_MAX_PITCH_DEGREES: f32 = 35.0;
const AVOID_MAX_LEAN_DEGREES: f32 = 18.0;
const AVOID_LATERAL_METERS: f32 = 0.12;
const IK_FABRIK_ITERATIONS: u32 = 24;
const IK_FABRIK_TOLERANCE: f32 = 0.0005;
const MIN_EPSILON: f32 = 1.0e-5;

#[derive(Debug, Clone)]
struct BoundNode {
    node: SceneNodeId,
    uuid: Uuid,
    base_position: Vec3,
    base_rotation: Vec3,
}

impl BoundNode {
    fn capture(scene: &SceneGraph, node: SceneNodeId) -> Option<Self> {
        let target = scene.get(node)?;
        Some(Self {
            node,
            uuid: target.uuid,
            base_position: target.position,
            base_rotation: target.rotation,
        })
    }

    fn valid(&self, scene: &SceneGraph) -> bool {
        node_valid(scene, self.node, self.uuid)
    }
}

struct BoundChain {
    nodes: Vec<BoundNode>,
    pole: [f32; 3],
}

#[derive(Clone)]
struct ReachTask {
    target_entity: Option<Uuid>,
    target: [f32; 3],
    weight: f32,
}

struct LookTask {
    target_entity: Option<Uuid>,
    target: [f32; 3],
    weight: f32,
}

struct AvoidTask {
    obstacle: Option<Uuid>,
    point: [f32; 3],
    radius: f32,
    strength: f32,
    active: bool,
}

#[derive(Clone)]
struct GripTask {
    item_node: SceneNodeId,
    item_uuid: Uuid,
    socket_node: SceneNodeId,
    socket_uuid: Uuid,
    socket_name: String,
}

struct BodyState {
    actor_node: SceneNodeId,
    actor_uuid: Uuid,
    profile_name: String,
    profile_reference: String,
    chains: BTreeMap<String, BoundChain>,
    look_nodes: Vec<BoundNode>,
    lean_nodes: Vec<BoundNode>,
    sockets: BTreeMap<String, BoundNode>,
    reach_tasks: BTreeMap<String, ReachTask>,
    look_task: Option<LookTask>,
    avoid_task: Option<AvoidTask>,
    grips: Vec<GripTask>,
    look_applied: bool,
    avoid_applied: bool,
}

#[derive(Default)]
struct AvoidOffsets {
    rotations: HashMap<SceneNodeId, Vec3>,
    positions: HashMap<SceneNodeId, Vec3>,
}

#[derive(Default)]
pub(crate) struct ProceduralLayer {
    bodies: BTreeMap<Uuid, BodyState>,
}

impl ProceduralLayer {
    pub(crate) fn apply_command(
        &mut self,
        cmd: ProceduralCommand,
        scene: &mut SceneGraph,
        project_root: &Path,
    ) -> Result<(), String> {
        match cmd {
            ProceduralCommand::BindBody { actor, profile } => {
                self.bind_body(actor, &profile, scene, project_root)
            }
            ProceduralCommand::Reach {
                actor,
                chain,
                target_entity,
                target,
                weight,
            } => self.apply_reach(actor, chain, target_entity, target, weight, scene),
            ProceduralCommand::LookAt {
                actor,
                target_entity,
                target,
                weight,
            } => self.apply_look_at(actor, target_entity, target, weight, scene),
            ProceduralCommand::Grip {
                actor,
                item,
                socket,
            } => self.apply_grip(actor, item, socket, scene),
            ProceduralCommand::Release { actor, item } => self.apply_release(actor, item),
            ProceduralCommand::Avoid {
                actor,
                obstacle,
                point,
                radius,
                strength,
                active,
            } => self.apply_avoid(actor, obstacle, point, radius, strength, active, scene),
            ProceduralCommand::Clear { actor } => self.apply_clear(actor, scene),
        }
    }

    pub(crate) fn tick(&mut self, scene: &mut SceneGraph) {
        for body in self.bodies.values_mut() {
            if !node_valid(scene, body.actor_node, body.actor_uuid) {
                continue;
            }
            apply_look_and_avoid(body, scene);
            apply_reach(body, scene);
            apply_grips(body, scene);
        }
    }

    pub(crate) fn has_active(&self) -> bool {
        self.bodies.values().any(|body| {
            !body.reach_tasks.is_empty()
                || body
                    .look_task
                    .as_ref()
                    .is_some_and(|task| task.weight > f32::EPSILON)
                || body.avoid_task.as_ref().is_some_and(|task| task.active)
                || !body.grips.is_empty()
        })
    }

    pub(crate) fn snapshot(&self) -> Value {
        let mut bodies = Vec::new();
        for (actor, body) in &self.bodies {
            let chains: Vec<String> = body.chains.keys().cloned().collect();
            let look_chain: Vec<usize> = body.look_nodes.iter().map(|node| node.node.0).collect();
            let lean_chain: Vec<usize> = body.lean_nodes.iter().map(|node| node.node.0).collect();
            let mut reach = Vec::new();
            for (chain, task) in &body.reach_tasks {
                reach.push(json!({
                    "chain": chain.clone(),
                    "target_entity": task.target_entity.map(|uuid| uuid.to_string()),
                    "target": task.target,
                    "weight": task.weight,
                }));
            }
            let look_at = body.look_task.as_ref().map(|task| {
                json!({
                    "target_entity": task.target_entity.map(|uuid| uuid.to_string()),
                    "target": task.target,
                    "weight": task.weight,
                })
            });
            let avoid = body.avoid_task.as_ref().map(|task| {
                json!({
                    "obstacle": task.obstacle.map(|uuid| uuid.to_string()),
                    "point": task.point,
                    "radius": task.radius,
                    "strength": task.strength,
                    "active": task.active,
                })
            });
            let grips: Vec<Value> = body
                .grips
                .iter()
                .map(|grip| {
                    json!({
                        "item": grip.item_uuid.to_string(),
                        "socket": grip.socket_name.clone(),
                    })
                })
                .collect();
            bodies.push(json!({
                "actor": actor.to_string(),
                "actor_node": body.actor_node.0,
                "profile": body.profile_name.clone(),
                "profile_reference": body.profile_reference.clone(),
                "chains": chains,
                "look_chain": look_chain,
                "lean_chain": lean_chain,
                "reach": reach,
                "look_at": look_at,
                "avoid": avoid,
                "grips": grips,
                "look_applied": body.look_applied,
                "avoid_applied": body.avoid_applied,
            }));
        }
        json!({ "bodies": bodies })
    }

    fn bind_body(
        &mut self,
        actor: Uuid,
        profile_reference: &str,
        scene: &mut SceneGraph,
        project_root: &Path,
    ) -> Result<(), String> {
        let (reference, profile) = load_body(project_root, profile_reference)?;
        if !self.bodies.contains_key(&actor) && self.bodies.len() >= MAX_BODIES {
            return Err(format!(
                "motion.body_budget: the procedural layer supports at most {MAX_BODIES} bound bodies."
            ));
        }
        if find_node_by_uuid(scene, actor).is_none() {
            return Err(format!(
                "motion.actor_missing: actor entity {actor} was not found."
            ));
        }
        if let Some(old) = self.bodies.remove(&actor) {
            restore_body_pose(scene, &old);
        }
        let actor_node = find_node_by_uuid(scene, actor).ok_or_else(|| {
            format!("motion.actor_missing: actor entity {actor} was not found.")
        })?;
        let mut chains = BTreeMap::new();
        for chain in &profile.chains {
            let nodes = resolve_chain_nodes(scene, actor_node, actor, chain)?;
            chains.insert(
                chain.name.clone(),
                BoundChain {
                    nodes,
                    pole: chain.pole,
                },
            );
        }
        let look_nodes = resolve_named_nodes(scene, actor_node, actor, &profile.look_chain, "look")?;
        let lean_nodes = resolve_named_nodes(scene, actor_node, actor, &profile.lean_chain, "lean")?;
        let mut sockets = BTreeMap::new();
        for socket in &profile.sockets {
            let found = find_node_under(scene, actor_node, &socket.node, true).ok_or_else(|| {
                format!(
                    "motion.socket_node_missing: socket '{}' node '{}' was not found under actor {actor}.",
                    socket.name, socket.node
                )
            })?;
            let bound = BoundNode::capture(scene, found).ok_or_else(|| {
                format!(
                    "motion.socket_node_missing: socket '{}' node '{}' is not live under actor {actor}.",
                    socket.name, socket.node
                )
            })?;
            sockets.insert(socket.name.clone(), bound);
        }
        self.bodies.insert(
            actor,
            BodyState {
                actor_node,
                actor_uuid: actor,
                profile_name: profile.name,
                profile_reference: reference,
                chains,
                look_nodes,
                lean_nodes,
                sockets,
                reach_tasks: BTreeMap::new(),
                look_task: None,
                avoid_task: None,
                grips: Vec::new(),
                look_applied: false,
                avoid_applied: false,
            },
        );
        Ok(())
    }

    fn apply_reach(
        &mut self,
        actor: Uuid,
        chain: String,
        target_entity: Option<Uuid>,
        target: [f32; 3],
        weight: f32,
        scene: &SceneGraph,
    ) -> Result<(), String> {
        finite_vec3(target)
            .ok_or_else(|| "motion.target_invalid: reach target must be finite.".to_string())?;
        if !weight.is_finite() {
            return Err("motion.weight_invalid: reach weight must be finite.".to_string());
        }
        if let Some(target_uuid) = target_entity {
            if find_node_by_uuid(scene, target_uuid).is_none() {
                return Err(format!(
                    "motion.target_entity_missing: reach target entity {target_uuid} was not found."
                ));
            }
        }
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        let bound_chain = body.chains.get(&chain).ok_or_else(|| {
            format!("motion.chain_missing: chain '{chain}' is not defined on actor {actor}.")
        })?;
        if !bound_chain.nodes.iter().all(|node| node.valid(scene)) {
            return Err(format!(
                "motion.chain_node_missing: chain '{chain}' has a missing node under actor {actor}."
            ));
        }
        if !body.reach_tasks.contains_key(&chain)
            && body.reach_tasks.len() >= MAX_REACH_TASKS_PER_BODY
        {
            return Err(format!(
                "motion.reach_budget: at most {MAX_REACH_TASKS_PER_BODY} reach tasks are allowed per body."
            ));
        }
        body.reach_tasks.insert(
            chain,
            ReachTask {
                target_entity,
                target,
                weight: weight.clamp(0.0, 1.0),
            },
        );
        Ok(())
    }

    fn apply_look_at(
        &mut self,
        actor: Uuid,
        target_entity: Option<Uuid>,
        target: [f32; 3],
        weight: f32,
        scene: &SceneGraph,
    ) -> Result<(), String> {
        finite_vec3(target)
            .ok_or_else(|| "motion.target_invalid: look target must be finite.".to_string())?;
        if !weight.is_finite() {
            return Err("motion.weight_invalid: look weight must be finite.".to_string());
        }
        if let Some(target_uuid) = target_entity {
            if find_node_by_uuid(scene, target_uuid).is_none() {
                return Err(format!(
                    "motion.target_entity_missing: look target entity {target_uuid} was not found."
                ));
            }
        }
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        if body.look_nodes.is_empty() {
            return Err(format!(
                "motion.look_chain_missing: actor {actor} body profile has no look chain nodes."
            ));
        }
        if !body.look_nodes.iter().all(|node| node.valid(scene)) {
            return Err(format!(
                "motion.look_node_missing: look chain node is missing under actor {actor}."
            ));
        }
        body.look_task = Some(LookTask {
            target_entity,
            target,
            weight: weight.clamp(0.0, 1.0),
        });
        Ok(())
    }

    fn apply_avoid(
        &mut self,
        actor: Uuid,
        obstacle: Option<Uuid>,
        point: [f32; 3],
        radius: f32,
        strength: f32,
        active: bool,
        scene: &SceneGraph,
    ) -> Result<(), String> {
        finite_vec3(point)
            .ok_or_else(|| "motion.point_invalid: avoid point must be finite.".to_string())?;
        if !radius.is_finite() || radius <= 0.0 {
            return Err("motion.avoid_radius_invalid: avoid radius must be finite and positive.".to_string());
        }
        if !strength.is_finite() || strength < 0.0 {
            return Err("motion.avoid_strength_invalid: avoid strength must be finite and non-negative.".to_string());
        }
        if let Some(obstacle_uuid) = obstacle {
            if find_node_by_uuid(scene, obstacle_uuid).is_none() {
                return Err(format!(
                    "motion.obstacle_missing: avoid obstacle entity {obstacle_uuid} was not found."
                ));
            }
        }
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        if active {
            if body.lean_nodes.is_empty() {
                return Err(format!(
                    "motion.lean_chain_missing: actor {actor} body profile has no lean chain nodes."
                ));
            }
            if !body.lean_nodes.iter().all(|node| node.valid(scene)) {
                return Err(format!(
                    "motion.lean_node_missing: lean chain node is missing under actor {actor}."
                ));
            }
        }
        body.avoid_task = Some(AvoidTask {
            obstacle,
            point,
            radius,
            strength,
            active,
        });
        Ok(())
    }

    fn apply_grip(
        &mut self,
        actor: Uuid,
        item: Uuid,
        socket: String,
        scene: &mut SceneGraph,
    ) -> Result<(), String> {
        if !self.bodies.contains_key(&actor) {
            return Err(format!(
                "motion.body_not_bound: actor entity {actor} has no bound body profile."
            ));
        }
        let item_node = find_node_by_uuid(scene, item).ok_or_else(|| {
            format!("motion.item_missing: item entity {item} was not found.")
        })?;
        for state in self.bodies.values_mut() {
            state.grips.retain(|grip| grip.item_uuid != item);
        }
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        let socket_bound = body.sockets.get(&socket).cloned().ok_or_else(|| {
            format!("motion.socket_missing: socket '{socket}' is not defined on actor {actor}.")
        })?;
        if !socket_bound.valid(scene) {
            return Err(format!(
                "motion.socket_node_missing: socket '{socket}' node is missing under actor {actor}."
            ));
        }
        if !body.grips.iter().any(|grip| grip.item_uuid == item)
            && body.grips.len() >= MAX_GRIPS_PER_BODY
        {
            return Err(format!(
                "motion.grip_budget: at most {MAX_GRIPS_PER_BODY} grips are allowed per body."
            ));
        }
        let grip = GripTask {
            item_node,
            item_uuid: item,
            socket_node: socket_bound.node,
            socket_uuid: socket_bound.uuid,
            socket_name: socket,
        };
        pin_grip(scene, &grip);
        body.grips.push(grip);
        Ok(())
    }

    fn apply_release(&mut self, actor: Uuid, item: Uuid) -> Result<(), String> {
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        body.grips.retain(|grip| grip.item_uuid != item);
        Ok(())
    }

    fn apply_clear(&mut self, actor: Uuid, scene: &mut SceneGraph) -> Result<(), String> {
        let body = self.bodies.get_mut(&actor).ok_or_else(|| {
            format!("motion.body_not_bound: actor entity {actor} has no bound body profile.")
        })?;
        body.reach_tasks.clear();
        body.look_task = None;
        body.avoid_task = None;
        body.grips.clear();
        restore_body_pose(scene, body);
        body.look_applied = false;
        body.avoid_applied = false;
        Ok(())
    }
}

fn resolve_chain_nodes(
    scene: &SceneGraph,
    actor_node: SceneNodeId,
    actor: Uuid,
    chain: &BodyChain,
) -> Result<Vec<BoundNode>, String> {
    let mut nodes = Vec::with_capacity(chain.joints.len());
    let mut previous: Option<SceneNodeId> = None;
    for joint in &chain.joints {
        let found = if let Some(parent) = previous {
            find_direct_child(scene, parent, joint)
                .or_else(|| find_node_under(scene, actor_node, joint, false))
                .ok_or_else(|| {
                    format!(
                        "motion.chain_node_missing: chain '{}' joint '{}' was not found under actor {actor}.",
                        chain.name, joint
                    )
                })?
        } else {
            find_node_under(scene, actor_node, joint, false).ok_or_else(|| {
                format!(
                    "motion.chain_node_missing: chain '{}' joint '{}' was not found under actor {actor}.",
                    chain.name, joint
                )
            })?
        };
        if nodes.iter().any(|bound: &BoundNode| bound.node == found) {
            return Err(format!(
                "motion.chain_duplicate_joint: chain '{}' resolves joint '{}' to a repeated node.",
                chain.name, joint
            ));
        }
        let bound = BoundNode::capture(scene, found).ok_or_else(|| {
            format!(
                "motion.chain_node_missing: chain '{}' joint '{}' is not a live node.",
                chain.name, joint
            )
        })?;
        nodes.push(bound);
        previous = Some(found);
    }
    Ok(nodes)
}

fn resolve_named_nodes(
    scene: &SceneGraph,
    actor_node: SceneNodeId,
    actor: Uuid,
    names: &[String],
    label: &str,
) -> Result<Vec<BoundNode>, String> {
    let mut nodes = Vec::with_capacity(names.len());
    for name in names {
        let found = find_node_under(scene, actor_node, name, true).ok_or_else(|| {
            format!(
                "motion.{}_node_missing: node '{name}' was not found under actor {actor}.",
                label
            )
        })?;
        let bound = BoundNode::capture(scene, found).ok_or_else(|| {
            format!(
                "motion.{}_node_missing: node '{name}' is not live under actor {actor}.",
                label
            )
        })?;
        nodes.push(bound);
    }
    Ok(nodes)
}

fn find_direct_child(scene: &SceneGraph, parent: SceneNodeId, name: &str) -> Option<SceneNodeId> {
    let node = scene.get(parent)?;
    node.children.iter().copied().find(|&child| {
        scene
            .get(child)
            .is_some_and(|candidate| !candidate.name.is_empty() && candidate.name == name)
    })
}

fn find_node_under(
    scene: &SceneGraph,
    root: SceneNodeId,
    name: &str,
    include_root: bool,
) -> Option<SceneNodeId> {
    if name.is_empty() {
        return None;
    }
    let mut queue = VecDeque::new();
    let mut visited = HashSet::new();
    visited.insert(root);
    if include_root {
        queue.push_back(root);
        if let Some(node) = scene.get(root) {
            for &child in &node.children {
                if visited.insert(child) {
                    queue.push_back(child);
                }
            }
        }
    } else if let Some(node) = scene.get(root) {
        for &child in &node.children {
            if visited.insert(child) {
                queue.push_back(child);
            }
        }
    }
    while let Some(id) = queue.pop_front() {
        let Some(node) = scene.get(id) else {
            continue;
        };
        if !node.name.is_empty() && node.name == name {
            return Some(id);
        }
        for &child in &node.children {
            if visited.insert(child) {
                queue.push_back(child);
            }
        }
    }
    None
}

fn restore_body_pose(scene: &mut SceneGraph, body: &BodyState) {
    let nodes = body
        .look_nodes
        .iter()
        .chain(body.lean_nodes.iter())
        .chain(body.chains.values().flat_map(|chain| chain.nodes.iter()));
    for bound in nodes {
        if let Some(node) = scene.get_mut(bound.node) {
            if node.uuid == bound.uuid {
                node.rotation = bound.base_rotation;
                node.position = bound.base_position;
            }
        }
    }
}

fn restore_chain_base(scene: &mut SceneGraph, chain: &BoundChain) {
    for bound in &chain.nodes {
        if let Some(node) = scene.get_mut(bound.node) {
            if node.uuid == bound.uuid {
                node.rotation = bound.base_rotation;
            }
        }
    }
}

fn resolve_target_position(
    scene: &SceneGraph,
    target_entity: Option<Uuid>,
    target: [f32; 3],
) -> Option<Vec3> {
    match target_entity {
        Some(uuid) => {
            let id = find_node_by_uuid(scene, uuid)?;
            let position = world_position(scene, id);
            position.is_finite().then_some(position)
        }
        None => finite_vec3(target),
    }
}

fn compute_look(body: &BodyState, scene: &SceneGraph) -> Option<HashMap<SceneNodeId, Vec3>> {
    let task = body.look_task.as_ref()?;
    if task.weight <= f32::EPSILON {
        return None;
    }
    let last = body.look_nodes.last()?;
    if !last.valid(scene) || !body.look_nodes.iter().all(|node| node.valid(scene)) {
        return None;
    }
    let target_position = resolve_target_position(scene, task.target_entity, task.target)?;
    let head = world_position(scene, last.node);
    let direction = target_position - head;
    let length_squared = direction.length_squared();
    if !length_squared.is_finite() || length_squared <= MIN_EPSILON * MIN_EPSILON {
        return None;
    }
    let direction = direction / length_squared.sqrt();
    let actor_rotation = matrix_rotation(scene.world_matrix(body.actor_node));
    let local = actor_rotation.inverse() * direction;
    let horizontal = local.x.hypot(local.z);
    let yaw_total = (-local.x)
        .atan2(-local.z)
        .to_degrees()
        .clamp(-LOOK_MAX_YAW_DEGREES, LOOK_MAX_YAW_DEGREES)
        * task.weight;
    let pitch_total = local
        .y
        .atan2(horizontal)
        .to_degrees()
        .clamp(-LOOK_MAX_PITCH_DEGREES, LOOK_MAX_PITCH_DEGREES)
        * task.weight;
    if !yaw_total.is_finite() || !pitch_total.is_finite() {
        return None;
    }
    let count = body.look_nodes.len() as f32;
    let share = Vec3::new(pitch_total / count, yaw_total / count, 0.0);
    let mut offsets = HashMap::new();
    for node in &body.look_nodes {
        offsets.insert(node.node, share);
    }
    Some(offsets)
}

fn fallback_push(scene: &SceneGraph, actor_node: SceneNodeId) -> Vec3 {
    let rotation = matrix_rotation(scene.world_matrix(actor_node));
    let forward = rotation * Vec3::NEG_Z;
    let horizontal = Vec3::new(forward.x, 0.0, forward.z);
    horizontal.try_normalize().unwrap_or(Vec3::X)
}

fn compute_avoid(body: &BodyState, scene: &SceneGraph) -> Option<AvoidOffsets> {
    let task = body.avoid_task.as_ref()?;
    if !task.active || task.strength <= f32::EPSILON {
        return None;
    }
    if body.lean_nodes.is_empty() || !body.lean_nodes.iter().all(|node| node.valid(scene)) {
        return None;
    }
    let center = resolve_target_position(scene, task.obstacle, task.point)?;
    let anchor_position = world_position(scene, body.actor_node);
    let delta = anchor_position - center;
    let horizontal = Vec3::new(delta.x, 0.0, delta.z);
    let distance = horizontal.length();
    if !distance.is_finite() || !anchor_position.is_finite() {
        return None;
    }
    let actor_rotation = matrix_rotation(scene.world_matrix(body.actor_node));
    if distance >= task.radius {
        return Some(AvoidOffsets::default());
    }
    let push_world = if distance > MIN_EPSILON {
        horizontal / distance
    } else {
        fallback_push(scene, body.actor_node)
    };
    let local_push = actor_rotation.inverse() * push_world;
    let local_push = Vec3::new(local_push.x, 0.0, local_push.z);
    let magnitude =
        (1.0 - distance / task.radius).clamp(0.0, 1.0) * task.strength.clamp(0.0, 1.0);
    if magnitude <= f32::EPSILON {
        return Some(AvoidOffsets::default());
    }
    let count = body.lean_nodes.len() as f32;
    let total_pitch = local_push.z * AVOID_MAX_LEAN_DEGREES * magnitude;
    let total_roll = -local_push.x * AVOID_MAX_LEAN_DEGREES * magnitude;
    let rotation_share = Vec3::new(total_pitch / count, 0.0, total_roll / count);
    let world_shift = push_world * (AVOID_LATERAL_METERS * magnitude);
    let local_shift = actor_rotation.inverse() * world_shift / count;
    if !rotation_share.is_finite() || !local_shift.is_finite() {
        return Some(AvoidOffsets::default());
    }
    let mut offsets = AvoidOffsets::default();
    for node in &body.lean_nodes {
        offsets.rotations.insert(node.node, rotation_share);
        offsets.positions.insert(node.node, local_shift);
    }
    Some(offsets)
}

fn apply_look_and_avoid(body: &mut BodyState, scene: &mut SceneGraph) {
    let look_offsets = compute_look(body, scene);
    let avoid_offsets = compute_avoid(body, scene);
    let look_active = look_offsets.is_some();
    let avoid_active = avoid_offsets.is_some();
    if look_active || avoid_active {
        let mut union: Vec<BoundNode> = Vec::new();
        for bound in body.look_nodes.iter().chain(body.lean_nodes.iter()) {
            if !bound.valid(scene) {
                continue;
            }
            if !union.iter().any(|existing| existing.node == bound.node) {
                union.push(bound.clone());
            }
        }
        for bound in &union {
            let look = look_offsets
                .as_ref()
                .and_then(|offsets| offsets.get(&bound.node).copied())
                .unwrap_or(Vec3::ZERO);
            let avoid_rotation = avoid_offsets
                .as_ref()
                .and_then(|offsets| offsets.rotations.get(&bound.node).copied())
                .unwrap_or(Vec3::ZERO);
            let avoid_position = avoid_offsets
                .as_ref()
                .and_then(|offsets| offsets.positions.get(&bound.node).copied())
                .unwrap_or(Vec3::ZERO);
            let rotation = bound.base_rotation + look + avoid_rotation;
            let position = bound.base_position + avoid_position;
            if !rotation.is_finite() || !position.is_finite() {
                continue;
            }
            if let Some(node) = scene.get_mut(bound.node) {
                if node.uuid == bound.uuid {
                    node.rotation = rotation;
                    node.position = position;
                }
            }
        }
        body.look_applied = look_active;
        body.avoid_applied = avoid_active;
    } else if body.look_applied || body.avoid_applied {
        let mut restored: Vec<BoundNode> = Vec::new();
        for bound in body.look_nodes.iter().chain(body.lean_nodes.iter()) {
            if !restored.iter().any(|existing| existing.node == bound.node) {
                restored.push(bound.clone());
            }
        }
        for bound in restored {
            if let Some(node) = scene.get_mut(bound.node) {
                if node.uuid == bound.uuid {
                    node.rotation = bound.base_rotation;
                    node.position = bound.base_position;
                }
            }
        }
        body.look_applied = false;
        body.avoid_applied = false;
    }
}

fn apply_reach(body: &mut BodyState, scene: &mut SceneGraph) {
    for (chain_name, task) in &body.reach_tasks {
        let Some(chain) = body.chains.get(chain_name) else {
            continue;
        };
        if chain.nodes.len() < 2 || !chain.nodes.iter().all(|node| node.valid(scene)) {
            continue;
        }
        let weight = task.weight.clamp(0.0, 1.0);
        if weight <= f32::EPSILON {
            restore_chain_base(scene, chain);
            continue;
        }
        let Some(target) = resolve_target_position(scene, task.target_entity, task.target) else {
            continue;
        };
        let mut points = Vec::with_capacity(chain.nodes.len());
        let mut finite = true;
        for bound in &chain.nodes {
            let point = world_position(scene, bound.node);
            if !point.is_finite() {
                finite = false;
                break;
            }
            points.push(point);
        }
        if !finite || points.len() != chain.nodes.len() || points.is_empty() {
            continue;
        }
        let tip = points[points.len() - 1];
        let goal = tip.lerp(target, weight);
        let actor_matrix = scene.world_matrix(body.actor_node);
        let pole = actor_matrix.transform_point3(Vec3::from(chain.pole));
        if !goal.is_finite() || !pole.is_finite() {
            continue;
        }
        let mut solver = match IkChain::new(points.clone()) {
            Ok(solver) => solver,
            Err(_) => continue,
        };
        let solved = if chain.nodes.len() == 3 {
            solver.solve_two_bone(goal, pole).is_ok()
        } else {
            match solver.solve_fabrik_with_pole(
                goal,
                pole,
                IK_FABRIK_ITERATIONS,
                IK_FABRIK_TOLERANCE,
            ) {
                Ok(_) => true,
                Err(_) => {
                    let Ok(mut fallback) = IkChain::new(points.clone()) else {
                        continue;
                    };
                    if fallback
                        .solve_fabrik(goal, IK_FABRIK_ITERATIONS, IK_FABRIK_TOLERANCE)
                        .is_ok()
                    {
                        solver = fallback;
                        true
                    } else {
                        false
                    }
                }
            }
        };
        if !solved {
            continue;
        }
        apply_solved_chain_rotations(scene, &chain.nodes, solver.joints());
    }
}

fn apply_solved_chain_rotations(
    scene: &mut SceneGraph,
    nodes: &[BoundNode],
    solved: &[Vec3],
) -> bool {
    if nodes.len() < 2 || solved.len() < nodes.len() {
        return false;
    }
    for index in 0..nodes.len() - 1 {
        let current = &nodes[index];
        let next = &nodes[index + 1];
        if !current.valid(scene) || !next.valid(scene) {
            return false;
        }
        let world = scene.world_matrix(current.node);
        let parent_rotation = scene
            .get(current.node)
            .and_then(|node| node.parent)
            .map(|parent| matrix_rotation(scene.world_matrix(parent)))
            .unwrap_or(Quat::IDENTITY);
        let node_rotation = matrix_rotation(world);
        let before_delta = world_position(scene, next.node) - world_position(scene, current.node);
        let after_delta = solved[index + 1] - solved[index];
        let (Some(before), Some(after)) = (before_delta.try_normalize(), after_delta.try_normalize())
        else {
            return false;
        };
        let step = Quat::from_rotation_arc(before, after);
        let world_rotation = step * node_rotation;
        let local_rotation = parent_rotation.inverse() * world_rotation;
        let rotation = quat_to_rotation_degrees(local_rotation);
        if !rotation.is_finite() {
            return false;
        }
        let Some(node) = scene.get_mut(current.node) else {
            return false;
        };
        if node.uuid != current.uuid {
            return false;
        }
        node.rotation = rotation;
    }
    true
}

fn apply_grips(body: &BodyState, scene: &mut SceneGraph) {
    for grip in &body.grips {
        pin_grip(scene, grip);
    }
}

fn pin_grip(scene: &mut SceneGraph, grip: &GripTask) {
    if !node_valid(scene, grip.socket_node, grip.socket_uuid)
        || !node_valid(scene, grip.item_node, grip.item_uuid)
    {
        return;
    }
    let socket_world = scene.world_matrix(grip.socket_node);
    let socket_position = socket_world.transform_point3(Vec3::ZERO);
    let socket_rotation = matrix_rotation(socket_world);
    if !socket_position.is_finite() || !socket_rotation.is_finite() {
        return;
    }
    let parent_world = scene
        .get(grip.item_node)
        .and_then(|node| node.parent)
        .map(|parent| scene.world_matrix(parent))
        .unwrap_or(Mat4::IDENTITY);
    let inverse = parent_world.inverse();
    let local_position = inverse.transform_point3(socket_position);
    if !local_position.is_finite() {
        return;
    }
    let parent_rotation = matrix_rotation(parent_world);
    let local_rotation =
        quat_to_rotation_degrees(parent_rotation.inverse() * socket_rotation);
    if !local_rotation.is_finite() {
        return;
    }
    if let Some(item) = scene.get_mut(grip.item_node) {
        if item.uuid == grip.item_uuid {
            item.position = local_position;
            item.rotation = local_rotation;
        }
    }
}