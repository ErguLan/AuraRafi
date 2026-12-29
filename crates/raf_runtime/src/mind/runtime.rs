//! Standalone RafMind runtime orchestration.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use glam::Vec3;
use raf_assets::mind_asset::{load_actions, load_profile, normalize_mind_reference};
use raf_core::mind::{MindAction, MindCommand, MindEvent, MindProfile};
use raf_core::scene::SceneGraph;
use serde_json::{json, Value};
use uuid::Uuid;

use super::agent::{MindAgent, MindAgentView, PendingStimulus};
use super::appraisal::{apply_stimulus, decay_emotions, is_social_kind, is_threat_kind};
use super::executor::{force_action, tick_actions};
use super::perception::{refresh_focus, scan_focus, visual_strength};

const SOCIAL_PROPAGATION_COOLDOWN_SECONDS: f32 = 1.0;

struct PropagationRequest {
    from: Uuid,
    kind: String,
    strength: f32,
    position: [f32; 3],
    radius: f32,
    source_exclusion: Option<Uuid>,
}

fn remember_stimulus(agent: &mut MindAgent, stimulus: &PendingStimulus) {
    if stimulus.position.iter().any(|value| !value.is_finite()) {
        return;
    }
    if is_social_kind(&stimulus.kind) {
        agent.last_noise = Some(stimulus.position);
    }
    if is_threat_kind(&stimulus.kind) {
        agent.last_threat = Some(stimulus.position);
    }
}

/// Standalone simulation owner for all RafMind scene agents.
pub struct MindRuntime {
    agents: HashMap<Uuid, MindAgent>,
    order: Vec<Uuid>,
}

impl Default for MindRuntime {
    fn default() -> Self {
        Self {
            agents: HashMap::new(),
            order: Vec::new(),
        }
    }
}

impl MindRuntime {
    /// Create an empty runtime with no agents.
    pub fn new() -> Self {
        Self::default()
    }

    /// Load profile and action assets for every node carrying a mind component.
    ///
    /// Profiles and action libraries are cached by normalized reference while
    /// preparing. Missing or invalid assets produce warnings and leave the
    /// affected agent inert without panicking.
    pub fn prepare(scene: &SceneGraph, project_root: &Path) -> (Self, Vec<String>) {
        let mut runtime = Self::new();
        let mut warnings = Vec::new();
        let mut profile_results: HashMap<String, Result<Arc<MindProfile>, String>> = HashMap::new();
        let mut action_results: HashMap<String, Result<Arc<Vec<MindAction>>, String>> =
            HashMap::new();

        for (node_id, node) in scene.iter() {
            let Some(component) = node.mind.as_ref() else {
                continue;
            };
            if runtime.agents.contains_key(&node.uuid) {
                warnings.push(format!(
                    "RafMind: duplicate entity uuid {} at scene node {}; skipping duplicate.",
                    node.uuid, node_id.0
                ));
                continue;
            }
            let raw_reference = component.profile.trim().to_string();
            let mut agent = MindAgent::new(node_id, node.uuid, raw_reference.clone());
            let normalized = match normalize_mind_reference(&raw_reference) {
                Ok(value) => value,
                Err(error) => {
                    warnings.push(format!(
                        "RafMind: entity {} profile '{}': {}",
                        node.uuid, raw_reference, error
                    ));
                    agent.warning = Some(error);
                    runtime.order.push(agent.entity);
                    runtime.agents.insert(agent.entity, agent);
                    continue;
                }
            };
            agent.profile_reference = normalized.clone();
            if !profile_results.contains_key(&normalized) {
                let loaded =
                    load_profile(project_root, &normalized).map(|(_, profile)| Arc::new(profile));
                profile_results.insert(normalized.clone(), loaded);
            }
            let profile = match profile_results.get(&normalized) {
                Some(Ok(profile)) => Arc::clone(profile),
                Some(Err(error)) => {
                    let error = error.clone();
                    warnings.push(format!(
                        "RafMind: entity {} profile '{}': {}",
                        node.uuid, normalized, error
                    ));
                    agent.warning = Some(error);
                    runtime.order.push(agent.entity);
                    runtime.agents.insert(agent.entity, agent);
                    continue;
                }
                None => {
                    let error = "Mind profile was not loaded.".to_string();
                    warnings.push(format!(
                        "RafMind: entity {} profile '{}': {}",
                        node.uuid, normalized, error
                    ));
                    agent.warning = Some(error);
                    runtime.order.push(agent.entity);
                    runtime.agents.insert(agent.entity, agent);
                    continue;
                }
            };

            let mut actions: Vec<MindAction> = Vec::new();
            for action_reference in &profile.actions {
                let normalized_action = match normalize_mind_reference(action_reference) {
                    Ok(value) => value,
                    Err(error) => {
                        warnings.push(format!(
                            "RafMind: entity {} profile '{}' action '{}': {}",
                            node.uuid, normalized, action_reference, error
                        ));
                        continue;
                    }
                };
                if !action_results.contains_key(&normalized_action) {
                    let loaded = load_actions(project_root, &normalized_action)
                        .map(|(_, actions)| Arc::new(actions));
                    action_results.insert(normalized_action.clone(), loaded);
                }
                match action_results.get(&normalized_action) {
                    Some(Ok(cached)) => {
                        for action in cached.iter() {
                            if !actions.iter().any(|existing| existing.name == action.name) {
                                actions.push(action.clone());
                            }
                        }
                    }
                    Some(Err(error)) => {
                        warnings.push(format!(
                            "RafMind: entity {} profile '{}' actions '{}': {}",
                            node.uuid, normalized, normalized_action, error
                        ));
                    }
                    None => {
                        warnings.push(format!(
                            "RafMind: entity {} profile '{}' actions '{}' was not loaded.",
                            node.uuid, normalized, normalized_action
                        ));
                    }
                }
            }
            agent.actions = actions;
            agent.emotions = MindAgent::initial_emotions(profile.as_ref());
            agent.profile = Some(Arc::clone(&profile));
            runtime.order.push(agent.entity);
            runtime.agents.insert(agent.entity, agent);
        }
        (runtime, warnings)
    }

    /// Apply an external command to the runtime without advancing time.
    pub fn apply_command(
        &mut self,
        cmd: MindCommand,
        scene: &mut SceneGraph,
    ) -> Result<(), String> {
        match cmd {
            MindCommand::EmitStimulus {
                kind,
                strength,
                position,
                source,
                radius,
            } => {
                if kind.trim().is_empty() {
                    return Err("Mind stimulus kind cannot be empty.".to_string());
                }
                if !strength.is_finite() {
                    return Err("Mind stimulus strength must be finite.".to_string());
                }
                if position.iter().any(|value| !value.is_finite()) {
                    return Err("Mind stimulus position must be finite.".to_string());
                }
                if !radius.is_finite() || radius < 0.0 {
                    return Err("Mind stimulus radius must be finite and non-negative.".to_string());
                }
                let stimulus = PendingStimulus {
                    kind,
                    strength,
                    position,
                    source,
                    radius,
                    propagated: false,
                };
                let stimulus_position = Vec3::from_array(position);
                let explicit_radius = (radius > 0.0).then_some(radius);
                let social = is_social_kind(&stimulus.kind);
                let order = self.order.clone();
                for entity in order {
                    let Some(agent) = self.agents.get_mut(&entity) else {
                        continue;
                    };
                    let Some(profile) = agent.profile.clone() else {
                        continue;
                    };
                    let Some(node) = scene.get(agent.node) else {
                        continue;
                    };
                    let distance = (node.position - stimulus_position).length();
                    if !distance.is_finite() {
                        continue;
                    }
                    if let Some(limit) = explicit_radius {
                        if distance > limit {
                            continue;
                        }
                    }
                    let hearing_radius = profile.hearing_radius.max(0.0);
                    if (social || explicit_radius.is_none()) && distance > hearing_radius {
                        continue;
                    }
                    agent.pending_stimuli.push(stimulus.clone());
                }
                Ok(())
            }
            MindCommand::ForceAction { actor, action } => {
                let trimmed = action.trim();
                if trimmed.is_empty() {
                    return Err("Mind forced action name cannot be empty.".to_string());
                }
                let Some(agent) = self.agents.get_mut(&actor) else {
                    return Err(format!("Mind actor '{actor}' is not part of this runtime."));
                };
                force_action(agent, trimmed)
                    .map_err(|error| format!("Mind actor '{actor}': {error}"))?;
                Ok(())
            }
            MindCommand::ClearStimuli { actor } => {
                if let Some(agent) = self.agents.get_mut(&actor) {
                    agent.pending_stimuli.clear();
                }
                Ok(())
            }
        }
    }

    /// Advance all active agents by a fixed delta time and return emitted events.
    ///
    /// Order per agent: timer decay, continuous emotion decay, staggered focus
    /// scan and visual appraisal, inbox stimuli appraisal and social
    /// propagation scheduling, utility action selection or interruption, then
    /// generic step execution. Socially propagated stimuli are delivered after
    /// all agents tick and are processed on the next tick.
    pub fn tick(&mut self, dt: f32, scene: &mut SceneGraph) -> Vec<MindEvent> {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let mut events = Vec::new();
        let mut propagation_requests: Vec<PropagationRequest> = Vec::new();
        let order = self.order.clone();

        for entity in &order {
            let Some(agent) = self.agents.get_mut(entity) else {
                continue;
            };
            let Some(profile) = agent.profile.clone() else {
                continue;
            };
            if dt > 0.0 {
                for remaining in agent.cooldowns.values_mut() {
                    *remaining = (*remaining - dt).max(0.0);
                }
                agent.cooldowns.retain(|_, remaining| *remaining > 1.0e-4);
                agent.social_cooldown = (agent.social_cooldown - dt).max(0.0);
            }

            decay_emotions(agent, dt);

            let scan_period = {
                let hz = if profile.scan_hz.is_finite() && profile.scan_hz > 0.0 {
                    profile.scan_hz
                } else {
                    1.0
                };
                (1.0 / hz).clamp(0.01, 3600.0)
            };
            agent.scan_timer -= dt;
            if agent.scan_timer <= 0.0 {
                agent.scan_timer += scan_period;
                if agent.scan_timer <= 0.0 {
                    agent.scan_timer = scan_period;
                }
                if let Some((_focus_entity, distance)) = scan_focus(agent, scene) {
                    let strength = visual_strength(distance, profile.vision_distance);
                    let _ = apply_stimulus(agent, "visual", strength);
                }
            }
            refresh_focus(agent, scene);

            let pending = std::mem::take(&mut agent.pending_stimuli);
            let mut propagated_this_tick = false;
            for stimulus in &pending {
                let _ = apply_stimulus(agent, &stimulus.kind, stimulus.strength);
                remember_stimulus(agent, stimulus);
                if !stimulus.propagated
                    && !propagated_this_tick
                    && is_social_kind(&stimulus.kind)
                    && agent.social_cooldown <= 0.0
                {
                    let susceptibility = if profile.social_susceptibility.is_finite() {
                        profile.social_susceptibility.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let social_radius = if profile.social_radius.is_finite() {
                        profile.social_radius.max(0.0)
                    } else {
                        0.0
                    };
                    let propagation_radius = social_radius * susceptibility;
                    let propagated_strength = stimulus.strength * susceptibility;
                    if propagation_radius > 0.0
                        && propagated_strength.is_finite()
                        && propagated_strength > 0.0
                    {
                        if let Some(node) = scene.get(agent.node) {
                            let position = node.position;
                            propagation_requests.push(PropagationRequest {
                                from: *entity,
                                kind: stimulus.kind.clone(),
                                strength: propagated_strength,
                                position: [position.x, position.y, position.z],
                                radius: propagation_radius,
                                source_exclusion: stimulus.source,
                            });
                            agent.social_cooldown = SOCIAL_PROPAGATION_COOLDOWN_SECONDS;
                            propagated_this_tick = true;
                        }
                    }
                }
            }

            if scene.get(agent.node).is_some() {
                tick_actions(agent, dt, scene, &mut events);
            }
        }

        for request in propagation_requests {
            let request_position = Vec3::from_array(request.position);
            let mut targets = Vec::new();
            for target_entity in &self.order {
                if *target_entity == request.from
                    || request.source_exclusion == Some(*target_entity)
                {
                    continue;
                }
                let Some(target) = self.agents.get(target_entity) else {
                    continue;
                };
                let Some(target_profile) = target.profile.as_deref() else {
                    continue;
                };
                let Some(target_node) = scene.get(target.node) else {
                    continue;
                };
                let distance = (target_node.position - request_position).length();
                if !distance.is_finite() || distance > request.radius {
                    continue;
                }
                if distance > target_profile.hearing_radius.max(0.0) {
                    continue;
                }
                targets.push(*target_entity);
            }
            for target_entity in targets {
                if let Some(target) = self.agents.get_mut(&target_entity) {
                    target.pending_stimuli.push(PendingStimulus {
                        kind: request.kind.clone(),
                        strength: request.strength,
                        position: request.position,
                        source: Some(request.from),
                        radius: request.radius,
                        propagated: true,
                    });
                }
            }
        }
        events
    }

    /// True when at least one agent has a loaded profile.
    pub fn has_active(&self) -> bool {
        self.agents.values().any(MindAgent::is_active)
    }

    /// Read-only view for one entity UUID.
    pub fn state(&self, entity: Uuid) -> Option<MindAgentView> {
        self.agents.get(&entity).map(MindAgent::view)
    }

    /// JSON array snapshot of all agents, using `scene` for node metadata.
    pub fn snapshot(&self, scene: &SceneGraph) -> Value {
        let mut agents = Vec::with_capacity(self.order.len());
        for entity in &self.order {
            let Some(agent) = self.agents.get(entity) else {
                continue;
            };
            let view = agent.view();
            let mut object: serde_json::Map<String, Value> = match serde_json::to_value(&view) {
                Ok(Value::Object(map)) => map,
                _ => serde_json::Map::new(),
            };
            object.insert("node".to_string(), json!(agent.node.0));
            if let Some(node) = scene.get(agent.node) {
                object.insert("name".to_string(), json!(node.name));
                object.insert(
                    "position".to_string(),
                    json!([node.position.x, node.position.y, node.position.z]),
                );
                object.insert("rotation_y".to_string(), json!(node.rotation.y));
            }
            agents.push(Value::Object(object));
        }
        Value::Array(agents)
    }
}
