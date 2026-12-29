//! Spatial candidates are filtered by visibility, proximity and sticky focus before dispatch.
use super::*;

/// How the interaction prompt presents nearby interactables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionMode {
    /// One target at a time. The camera selects it, and steering the camera
    /// hands the focus over to a different target.
    Focus,
    /// Every reachable interactable is listed, and duplicated action keys are
    /// disambiguated with an extra key.
    All,
}

impl InteractionMode {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "all" | "list" | "listing" => Self::All,
            _ => Self::Focus,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::All => "all",
        }
    }
}

/// One reachable interactable, ranked against the current camera.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionCandidate {
    pub uuid: Uuid,
    pub name: String,
    /// Action key authored on the target.
    pub key: String,
    /// Engine assigned key that disambiguates a duplicated action key.
    pub extra_key: String,
    /// Action performed by the candidate.
    pub action: String,
    /// The target is within arm reach of the player.
    pub close: bool,
    pub distance: f32,
    /// Camera alignment in the -1..1 range.
    pub facing: f32,
    pub score: f32,
}

/// One rendered prompt row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InteractionRow {
    /// Raw action name; the player localizes it.
    pub label: String,
    /// Keys that trigger the row. The first one is the action key, the
    /// optional second one disambiguates a duplicated action key.
    pub keys: Vec<String>,
    /// Target the row acts on.
    pub target: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InteractionPrompt {
    pub summary: String,
    pub name: String,
    pub key: String,
    pub action: String,
    pub extra: String,
    /// Rows rendered by the interaction HUD.
    pub rows: Vec<InteractionRow>,
    /// Reachable interactables, best first.
    pub candidates: Vec<InteractionCandidate>,
    pub mode: InteractionMode,
    pub close: bool,
    pub focused: bool,
    pub auto: bool,
    pub binding: String,
}

/// Work in collider space, including non-uniform scale and rotated faces.
pub(super) fn surface(s: &SceneGraph, id: Id, from: Vec3, grip: bool) -> Option<Vec3> {
    let n = s.get(id)?;
    let m = s.world_matrix(id);
    if m.determinant().abs() < 1e-10 {
        return None;
    }
    let local = m.inverse().transform_point3(from) - n.collider.offset;
    let b = &n.collider.aabb;
    if !b.min.cmple(b.max).all() {
        return None;
    }
    let mut point = local.clamp(b.min, b.max);
    if grip {
        let offset = Vec3::new(
            value(n, "grip_x", 0.),
            value(n, "grip_y", 0.),
            value(n, "grip_z", 0.),
        );
        let shifted = (point + offset).clamp(b.min, b.max);
        for axis in 0..3 {
            if local[axis] == point[axis] {
                point[axis] = shifted[axis];
            }
        }
    }
    Some(m.transform_point3(point + n.collider.offset))
}

/// Cheap fingerprint of everything the prompt exposes, so the HUD surface
/// is only rebuilt when a value actually changed.
fn prompt_stamp(
    candidates: &[InteractionCandidate],
    rows: &[InteractionRow],
    mode: InteractionMode,
    close: bool,
    focused: bool,
    auto: bool,
    binding: &str,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (mode.as_str(), close, focused, auto, binding).hash(&mut hasher);
    for candidate in candidates {
        (
            candidate.uuid,
            candidate.key.as_str(),
            candidate.extra_key.as_str(),
            candidate.action.as_str(),
            candidate.close,
        )
            .hash(&mut hasher);
    }
    for row in rows {
        (row.label.as_str(), row.keys.as_slice(), row.target).hash(&mut hasher);
    }
    hasher.finish()
}

fn collider_center(s: &SceneGraph, id: Id) -> Option<Vec3> {
    let n = s.get(id)?;
    let b = &n.collider.aabb;
    if !b.min.cmple(b.max).all() {
        return None;
    }
    Some(
        s.world_matrix(id)
            .transform_point3((b.min + b.max) * 0.5 + n.collider.offset),
    )
}

/// Keys that must never be handed out as a disambiguation key.
fn reserved_keys(player: &SceneNode) -> Vec<String> {
    let mut reserved = Vec::new();
    for field in [
        "move_forward",
        "move_back",
        "move_left",
        "move_right",
        "jump_key",
        "run",
        "focus",
    ] {
        let value = text(player, field, "");
        for key in value.split(',') {
            let key = key.trim().to_ascii_lowercase();
            if !key.is_empty() {
                reserved.push(key);
            }
        }
    }
    reserved
}

impl Gameplay {
    /// Collects every reachable interactable and ranks it against the camera.
    fn candidates(
        &mut self,
        s: &SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        pos: Vec3,
        eye: Vec3,
        dir: Vec3,
        side: bool,
    ) -> Vec<InteractionCandidate> {
        let mut found = Vec::new();
        let reach = value(s.get(id).unwrap(), "reach", 3.).clamp(0.1, 32.);
        let d = Vec3::splat(reach);
        p.nearby(
            Aabb {
                min: pos - d,
                max: pos + d,
            },
            &mut self.near,
        );
        for &other in &self.near {
            let Some(n) = s.get(other) else { continue };
            if other == id || !n.visible || !flag(n, "interactable") {
                continue;
            }
            let uuid = n.uuid;
            let range = value(n, "range", 3.);
            let cutoff = value(n, "angle", 55.).clamp(1., 179.).to_radians().cos();
            let contact = value(n, "contact_distance", 0.72).clamp(0.05, 32.);
            let priority = value(n, "priority", 0.);
            let through_walls = flag(n, "through_walls");
            let Some(point) = surface(s, other, pos, false) else {
                continue;
            };
            let delta = point - pos;
            let dist = delta.length();
            if dist > reach.min(range) {
                continue;
            }
            let aim = if eye == pos {
                point
            } else {
                surface(s, other, eye + dir * (point - eye).dot(dir).max(0.), false)
                    .unwrap_or(point)
            };
            let sight = aim - eye;
            let facing = dir.dot(sight.normalize_or_zero());
            let horizontal = Vec3::new(delta.x, 0., delta.z).normalize_or_zero();
            let horizontal_facing = if side || horizontal == Vec3::ZERO {
                1.0
            } else {
                Vec3::new(dir.x, 0., dir.z)
                    .normalize_or_zero()
                    .dot(horizontal)
            };
            let aimed = facing >= cutoff && horizontal_facing >= cutoff;
            let close = dist <= contact;
            // Close interactables are offered for focus even when the camera
            // is not pointing at them yet. Farther targets need to be inside
            // the aim cone before they are called out.
            if !close && !aimed {
                continue;
            }
            if !through_walls {
                if p.blocked(s, id, other, pos, delta) {
                    // Two adjacent targets may overlap along the nearest corner ray.
                    // Only offer a second action when its front face is still visible.
                    if !close || text(s.get(id).unwrap(), "interaction_mode", "") != "all" {
                        continue;
                    }
                    let Some(center) = collider_center(s, other) else {continue};
                    let edge_hint = if delta.z.abs() >= delta.x.abs() {
                        Vec3::new(2.*center.x-point.x,point.y,point.z)
                    } else {
                        Vec3::new(point.x,point.y,2.*center.z-point.z)
                    };
                    let Some(edge) = surface(s,other,edge_hint,false) else {continue};
                    if p.blocked(s,id,other,pos,edge-pos) {continue;}
                }
                if !close && eye != pos && aimed && p.blocked(s,id,other,eye,sight) {
                    continue;
                }
            }
            let sticky = self.target == Some((other, uuid));
            let sticky_bonus = if sticky { 1.1 } else { 0.0 };
            let close_bonus = if close { 0.6 } else { 0.0 };
            // The camera leads the ranking so steering the camera hands the
            // focus to another target, the way a cinematic action game does.
            let facing_term = if aimed { facing * 4.5 } else { facing.min(0.0) * 0.4 };
            let score = facing_term - dist * 0.3 + priority + sticky_bonus + close_bonus;
            found.push(InteractionCandidate {
                uuid,
                name: n.name.clone(),
                key: text(n, "key", "").to_ascii_lowercase(),
                extra_key: text(n, "extra_key", "").to_ascii_lowercase(),
                action: text(n, "action", "").to_owned(),
                close,
                distance: dist,
                facing,
                score,
            });
        }
        found.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.distance.total_cmp(&b.distance))
                .then_with(|| a.name.cmp(&b.name))
        });
        found
    }

    /// Assigns a disambiguation key to every listed target that shares its
    /// action key with an earlier row.
    fn disambiguate(
        s: &SceneGraph,
        player: &SceneNode,
        candidates: &mut [InteractionCandidate],
        listed: usize,
    ) {
        let mut reserved = reserved_keys(player);
        for candidate in candidates.iter() {
            if !candidate.key.is_empty() {
                reserved.push(candidate.key.clone());
            }
            if !candidate.extra_key.is_empty() {
                reserved.push(candidate.extra_key.clone());
            }
        }
        let pool: Vec<String> = text(player, "interaction_extra_keys", "f,r,q,c,x,z,v")
            .split(',')
            .map(|key| key.trim().to_ascii_lowercase())
            .filter(|key| !key.is_empty())
            .collect();
        let mut used: Vec<String> = Vec::new();
        for candidate in candidates.iter_mut().take(listed) {
            // The closest target keeps its primary key. Only subsequent rows
            // with that key need a secondary binding.
            let duplicate = used.contains(&candidate.key);
            if !duplicate || candidate.key.is_empty() {
                candidate.extra_key = String::new();
                used.push(candidate.key.clone());
                continue;
            }
            let mut assigned = String::new();
            if !candidate.extra_key.is_empty()
                && !reserved.iter().any(|key| key == &candidate.extra_key)
                && !used.contains(&candidate.extra_key)
            {
                assigned = candidate.extra_key.clone();
            } else if let Some(key) = pool
                .iter()
                .find(|key| !reserved.iter().any(|taken| taken == *key) && !used.contains(key))
            {
                assigned = key.clone();
            }
            candidate.extra_key = assigned.clone();
            if !assigned.is_empty() {
                used.push(assigned);
            } else {
                used.push(candidate.key.clone());
            }
        }
        let _ = s;
    }

    pub(super) fn focus(
        &mut self,
        s: &mut SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        pos: Vec3,
        eye: Vec3,
        dir: Vec3,
        turn_camera: bool,
        i: &InputSnapshot,
        dt: f32,
    ) -> bool {
        self.cooldown = (self.cooldown - dt).max(0.);
        self.trigger_target = None;
        let player;
        let auto;
        let binding;
        let focused;
        let side;
        let mode;
        let max_rows;
        {
            let a = s.get(id).unwrap();
            player = flag(a, "starter_player");
            auto = flag(a, "auto_focus");
            binding = text(a, "focus", "mouse:1").to_owned();
            focused = auto || held(i, &binding);
            side = text(a, "camera", "") == "side";
            mode = InteractionMode::parse(text(a, "interaction_mode", "focus"));
            max_rows = value(a, "interaction_max", 3.).clamp(1., 8.) as usize;
        }
        // Steering the camera while focused hands the focus to another target,
        // so the automatic turn waits until the player stops looking around.
        let steering = i.mouse_delta[0].abs() > 0.01
            || i.mouse_delta[1].abs() > 0.01
            || i.keys_held.iter().any(|key| key.eq_ignore_ascii_case("pad_look"));
        if focused && steering {
            self.steer = 0.45;
        } else {
            self.steer = (self.steer - dt).max(0.);
        }

        let mut candidates = self.candidates(s, p, id, pos, eye, dir, side);
        if !player {
            // Non player interactors keep the legacy aimed-only behaviour.
            candidates.retain(|candidate| candidate.facing > 0.5);
        }
        let listed = match mode {
            InteractionMode::Focus => 1,
            InteractionMode::All => max_rows.min(candidates.len()),
        };
        {
            let a = s.get(id).unwrap();
            Self::disambiguate(s, a, &mut candidates, listed);
        }

        let changed = candidates.first().map(|c| (c.uuid, ())) != self.target.map(|(_, uuid)| (uuid, ()));
        if changed {
            self.pending_contact = None;
            self.reach_time = 0.;
            self.reach = 0.;
            self.hold = 0.;
            self.latched = false;
        }
        let best = candidates.first().cloned();
        self.target = best.as_ref().map(|c| {
            (
                s.iter()
                    .find(|(_, n)| n.uuid == c.uuid)
                    .map(|(id, _)| id)
                    .unwrap_or(id),
                c.uuid,
            )
        });
        if best.is_none() {
            self.prompt = None;
            s.get_mut(id)
                .unwrap()
                .set_variable("focus_target", V::Entity(None));
            return false;
        }
        s.get_mut(id)
            .unwrap()
            .set_variable("focus_target", V::Entity(best.as_ref().map(|c| c.uuid)));

        let target_id = self.target.map(|(target, _)| target).unwrap_or(id);
        let mut turned = false;
        if focused && turn_camera {
            if let Some(center) = collider_center(s, target_id) {
                let delta = center - eye;
                let horizontal = (delta.x * delta.x + delta.z * delta.z).sqrt();
                if horizontal > 0.001 {
                    // Orbit rotates about the actor. Eye-relative yaw feeds the
                    // camera offset back into the lock and stalls at short range.
                    let bearing = center-pos;
                    let desired_yaw = (-bearing.x).atan2(-bearing.z);
                    let desired_pitch = delta.y.atan2(horizontal).clamp(-1.15, 0.6);
                    let circle = std::f32::consts::TAU;
                    let turn = (desired_yaw - self.yaw + std::f32::consts::PI).rem_euclid(circle)
                        - std::f32::consts::PI;
                    // The lock is soft: a small error is ignored and the
                    // player can always steer the camera away from the target.
                    if self.steer <= 0. && turn.abs() > 0.12 {
                        let rate = 1.0 - (-dt * 1.8).exp();
                        self.yaw += turn * rate;
                        self.pitch += (desired_pitch - self.pitch) * rate;
                        turned = true;
                    }
                }
            }
        }

        let animate_flag = flag(s.get(id).unwrap(), "animate");
        let hand_ready = if animate_flag {
            self.joints
                .get("RightShoulder")
                .is_some_and(|&(shoulder, ..)| {
                    let start = s.world_matrix(shoulder).transform_point3(Vec3::ZERO);
                    let length = ["RightElbow", "RightHand"]
                        .iter()
                        .filter_map(|role| self.joints.get(*role))
                        .map(|joint| joint.3.length())
                        .sum::<f32>();
                    let node = s.get(target_id).unwrap();
                    surface(s, target_id, start, true).is_some_and(|end| {
                        start.distance(end)
                            <= length + value(node, "palm_radius", 0.055).clamp(0.01, 0.3)
                    })
                })
        } else {
            false
        };

        let rows = self.rows(s, &candidates, mode, listed, max_rows);
        let focused_candidate = best.clone().unwrap_or_else(|| candidates[0].clone());
        let stamp = prompt_stamp(&candidates, &rows, mode, focused_candidate.close, focused, auto, &binding);
        if self.prompt.is_none() || self.prompt_stamp != stamp {
            self.prompt_stamp = stamp;
            let mut summary = focused_candidate.name.clone();
            for row in &rows {
                if !row.keys.is_empty() {
                    summary.push_str(&format!(
                        "   [{}] {}",
                        row.keys.join(" + ").to_uppercase(),
                        row.label
                    ));
                }
            }
            self.prompt = Some(std::sync::Arc::new(InteractionPrompt {
                summary,
                name: focused_candidate.name.clone(),
                key: focused_candidate.key.to_uppercase(),
                action: focused_candidate.action.clone(),
                extra: focused_candidate.extra_key.to_uppercase(),
                rows,
                candidates: candidates.clone(),
                mode,
                close: focused_candidate.close,
                focused,
                auto,
                binding,
            }));
        }

        let Some((j, j_uuid)) = self.target else {
            return turned;
        };
        if let Some(left) = self.pending_contact {
            if left > dt {
                self.pending_contact = Some(left - dt);
                return turned;
            }
            self.pending_contact = None;
            if let Some(&(hand, uuid, ..)) = self.joints.get("RightHand") {
                if !s.get(hand).is_some_and(|node| node.uuid == uuid) {
                    return turned;
                }
                let palm = s.world_matrix(hand).transform_point3(Vec3::ZERO);
                let n = s.get(j).unwrap();
                let radius = value(n, "palm_radius", 0.055).clamp(0.01, 0.3);
                if !surface(s, j, palm, false)
                    .is_some_and(|pt| pt.distance(palm) <= radius + 0.035)
                {
                    self.latched = true;
                    self.reach_time = 0.;
                    return turned;
                }
                // The hand reached the target, so the armed action fires.
                self.trigger_target = Some((j, self.slot));
            }
        } else {
            let clicked = i.keys_pressed.iter().any(|key| {
                key.strip_prefix("interaction:")
                    .and_then(|v| Uuid::parse_str(v).ok())
                    == Some(j_uuid)
            });
            let trigger = self.trigger(
                s,
                &candidates,
                j,
                clicked,
                i,
                focused_candidate.close,
                focused
                    || clicked
                    || (mode == InteractionMode::All && focused_candidate.close),
            );
            let Some((target_id, slot)) = trigger else {
                self.hold = 0.;
                self.latched = false;
                return turned;
            };
            if self.latched || self.cooldown > 0. {
                return turned;
            }
            if slot != self.slot {
                self.slot = slot;
                self.hold = 0.;
            }
            self.hold += dt;
            let n = s.get(target_id).unwrap();
            if self.hold < value(n, "hold", 0.).clamp(0., 60.) {
                return turned;
            }
            if target_id == j && animate_flag && hand_ready {
                let windup = value(n, "reach_seconds", 0.18).clamp(0.04, 2.);
                self.pending_contact = Some(windup);
                self.reach_time = windup + value(n, "contact_seconds", 0.16).clamp(0.03, 5.);
                return turned;
            }
            self.trigger_target = Some((target_id, slot));
        }
        let Some((target_id, slot)) = self.trigger_target else {
            return turned;
        };
        let slot = slot.min(2);
        let n = s.get(target_id).unwrap();
        if value(n, "action_time", -1.) == self.time {
            return turned;
        }
        self.latched = true;
        self.cooldown = value(n, "cooldown", 0.3).clamp(0., 120.);
        let action = text(n, ["action", "action2", "action3"][slot], "").to_owned();
        let on = !flag(n, "activated");
        let count = value(n, "interaction_count", 0.);
        let actor = s.get(id).unwrap().uuid;
        let n = s.get_mut(target_id).unwrap();
        n.set_variable("action_time", V::Number(self.time));
        n.set_variable("last_actor", V::Entity(Some(actor)));
        n.set_variable("last_action", V::Text(action.clone()));
        n.set_variable("interaction_count", V::Number(count + 1.));
        n.set_variable("activated", V::Bool(on));
        let fired_kind = text(n, "kind", "").to_owned();
        let fired_name = match text(n, "display_name", "") {
            "" => n.name.clone(),
            label => label.to_owned(),
        };
        self.interactions.push(super::InteractionFired {
            actor,
            target: n.uuid,
            target_id: target_id.0,
            kind: fired_kind,
            name: fired_name,
            action: action.clone(),
            slot,
            activated: on,
            count: count + 1.,
        });
        if action == "toggle" && flag(n, "switch_color") {
            n.color = if on {
                NodeColor::rgb(55, 231, 151)
            } else {
                NodeColor::rgb(92, 118, 166)
            }
        }
        if action == "open" {
            n.rotation.y += if on { 90. } else { -90. };
        }
        turned
    }

    /// Rows rendered by the interaction HUD for the current mode.
    fn rows(
        &self,
        s: &SceneGraph,
        candidates: &[InteractionCandidate],
        mode: InteractionMode,
        listed: usize,
        max_rows: usize,
    ) -> Vec<InteractionRow> {
        let mut rows = Vec::new();
        match mode {
            InteractionMode::Focus => {
                let Some(candidate) = candidates.first() else {
                    return rows;
                };
                let Some(node) = s.iter().find(|(_, n)| n.uuid == candidate.uuid).map(|(_, n)| n)
                else {
                    return rows;
                };
                for (key_field, action_field) in
                    [("key", "action"), ("key2", "action2"), ("key3", "action3")]
                {
                    if rows.len() >= max_rows {
                        break;
                    }
                    let key = text(node, key_field, "");
                    let action = text(node, action_field, "");
                    if key.is_empty() || action.is_empty() {
                        continue;
                    }
                    rows.push(InteractionRow {
                        label: action.to_owned(),
                        keys: vec![key.to_ascii_lowercase()],
                        target: Some(candidate.uuid),
                    });
                }
            }
            InteractionMode::All => {
                for candidate in candidates.iter().take(listed) {
                    if rows.len() >= max_rows {
                        break;
                    }
                    if candidate.action.is_empty() {
                        continue;
                    }
                    let mut keys = Vec::new();
                    if !candidate.key.is_empty() {
                        keys.push(candidate.key.clone());
                    }
                    if !candidate.extra_key.is_empty() {
                        keys.push(candidate.extra_key.clone());
                    }
                    if keys.is_empty() {
                        continue;
                    }
                    rows.push(InteractionRow {
                        // The listed mode names the target so two rows can
                        // describe different objects.
                        label: candidate.name.clone(),
                        keys,
                        target: Some(candidate.uuid),
                    });
                }
            }
        }
        rows
    }

    /// Resolves which target an input triggers.
    fn trigger(
        &mut self,
        s: &SceneGraph,
        candidates: &[InteractionCandidate],
        focused: Id,
        clicked: bool,
        i: &InputSnapshot,
        focused_close: bool,
        allow_primary: bool,
    ) -> Option<(Id, usize)> {
        let pressed = |key: &str| -> bool {
            !key.is_empty()
                && (held(i, key)
                    || i.keys_pressed.iter().any(|held_key| held_key.eq_ignore_ascii_case(key)))
        };
        // A disambiguation key always acts on the target that owns it.
        for candidate in candidates {
            if !candidate.extra_key.is_empty() && candidate.close && pressed(&candidate.extra_key) {
                let id = s
                    .iter()
                    .find(|(_, n)| n.uuid == candidate.uuid)
                    .map(|(id, _)| id)?;
                return Some((id, 0));
            }
        }
        if !focused_close {
            return None;
        }
        let node = s.get(focused)?;
        if clicked {
            return Some((focused, 0));
        }
        if !allow_primary {
            return None;
        }
        for (slot, (key_field, _)) in [("key", "action"), ("key2", "action2"), ("key3", "action3")]
            .iter()
            .enumerate()
        {
            let key = text(node, key_field, "");
            if !key.is_empty() && pressed(key) {
                return Some((focused, slot));
            }
        }
        None
    }
}
