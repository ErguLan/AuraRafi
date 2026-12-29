use crate::animation::AnimationPlayback;
use crate::navigation::{RuntimeNavigation, RuntimeNavigationHost};
use crate::physics::PhysicsWorld;
use crate::terrain::{RuntimeTerrainSet, TerrainRayHit, TerrainSample, TerrainSetSnapshot};
use crate::wire::{RuntimeDiagnostic, RuntimeDiagnosticSeverity};
use glam::Vec3;
use raf_core::runtime_config::{
    two_d_camera_issue, GameCamera, RuntimeCameraPose, RuntimeErrorPolicy, RuntimePreferences,
};
use raf_core::scene::vehicle::{VehicleIssue, VehicleTelemetry, MAX_VEHICLE_TELEMETRY};
use raf_core::{
    config::{ScriptExecutionMode, ScriptLanguage},
    project::ProjectSettings,
    scene::VariableValue,
    SceneGraph,
};
use raf_script::{
    navigation_api::NavigationHost, view::RuntimeQuality, AudioCommand, InputSnapshot,
    RhaiScriptRuntime, ScriptLoadProgress, ScriptLogLevel, ScriptRuntimeOptions,
    ScriptRuntimeReport,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimePhase {
    Preparing,
    Running,
    Paused,
    Stopping,
    Stopped,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeControl {
    Pause,
    Resume,
    Step,
    Stop,
    Reload,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub instance: Uuid,
    pub phase: RuntimePhase,
    pub fixed_ticks: u64,
    pub elapsed_seconds: f64,
    pub script_instances: usize,
    pub camera_ready: bool,
    pub last_error: Option<String>,
}
/// Owns an isolated scene and all its simulation state. It never saves authoring data.
pub struct RuntimeWorld {
    starter: starter::Gameplay,
    other_players: Vec<starter::Gameplay>,
    previous_camera: Option<(Option<Uuid>, RuntimeCameraPose)>,
    pub scene: SceneGraph,
    status: RuntimeStatus,
    scripts: Option<RhaiScriptRuntime>,
    settings: ProjectSettings,
    preferences: RuntimePreferences,
    accumulator: f64,
    pending_input: InputSnapshot,
    physics: PhysicsWorld,
    animation: AnimationPlayback,
    /// Standalone RafMind agents driven every fixed tick.
    mind: crate::mind::MindRuntime,
    /// Standalone RafMotion timelines, tweens and procedural layer.
    motion: crate::motion::MotionRuntime,
    /// Per-node terrain streaming, LOD0 collision cache, and snapshots.
    terrain: RuntimeTerrainSet,
    /// Deterministic navigation, crowd and traffic state for this instance.
    /// Shared with script hooks through a thread-safe handle so the player can
    /// prepare a world on a worker thread. Kept independent from
    /// physics/animation/audio state above.
    navigation: Arc<Mutex<RuntimeNavigation>>,
    physics_debug_loads: Vec<PhysicsDebugLoad>,
    /// Last fixed-tick vehicle telemetry, ordered by scene node index.
    vehicle_telemetry: Vec<VehicleTelemetry>,
    diagnostics: VecDeque<RuntimeDiagnostic>,
    audio: Vec<AudioCommand>,
    last_reload: Instant,
    focus_paused: bool,
    fallback_services: raf_script::services::RuntimeServices,
    fallback_ui: raf_ui::game_ui::UiGameRuntime,
    storage_config: Option<crate::storage::StorageConfig>,
    storage: Option<crate::storage::StorageWorker>,
    services_enabled: bool,
    shutdown_started: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
pub struct PhysicsDebugLoad {
    pub body: Uuid,
    pub force: Vec3,
    pub torque: Vec3,
    pub impulse: Vec3,
}

const MAX_DEBUG_LOADS: usize = 512;

fn node_text_matches(node: &raf_core::scene::SceneNode, name: &str, expected: &str) -> bool {
    matches!(
        node.get_variable(name),
        Some(VariableValue::Text(value)) if value.as_str() == expected
    )
}

fn node_number_matches(node: &raf_core::scene::SceneNode, name: &str, expected: f32) -> bool {
    matches!(
        node.get_variable(name),
        Some(VariableValue::Number(value)) if *value == expected
    )
}

fn script_error_diagnostic(error: &str) -> (String, String, Option<String>) {
    let Some((prefix, remainder)) = error.split_once(": ") else {
        return ("runtime".into(), error.into(), None);
    };
    let is_script_source = prefix.ends_with(".rhai")
        || prefix.ends_with(".wasm")
        || prefix.starts_with("session:");
    if !is_script_source {
        return ("runtime".into(), error.into(), None);
    }
    if let Some((context, message)) = remainder.split_once(": ") {
        if context.starts_with("owner ") || context.starts_with("session graph") {
            return (
                prefix.to_string(),
                message.to_string(),
                Some(context.to_string()),
            );
        }
    }
    (prefix.to_string(), error.to_string(), None)
}

impl RuntimeWorld {
    pub fn prepare(
        instance: Uuid,
        mut scene: SceneGraph,
        root: &std::path::Path,
        mut settings: ProjectSettings,
        preferences: RuntimePreferences,
        cancellation: Arc<AtomicBool>,
        progress: impl FnMut(ScriptLoadProgress),
    ) -> Result<Self, Vec<String>> {
        let preferences = preferences.normalized();
        let mut preparation_errors = Vec::new();
        if let Err(error) = settings.runtime.validate_input() {
            preparation_errors.push(format!("input: {error}"));
        }
        crate::validation::validate_scene(&scene).map_err(|e| vec![e])?;
        if cancellation.load(Ordering::Relaxed) {
            return Err(vec!["Runtime preparation cancelled".into()]);
        }
        let entity_limit = settings.runtime.max_entities.clamp(100, 100_000);
        if scene.len() > entity_limit {
            return Err(vec!["Scene exceeds the configured entity limit".into()]);
        }
        // A missing or stale active camera must never turn into an empty scene.
        // Prefer the authored camera and report the fallback as a warning.
        let mut preparation_warnings = Vec::new();
        select_runtime_camera(
            &scene,
            &mut settings,
            &mut preparation_warnings,
            &mut preparation_errors,
        );
        if let Some(issue) = two_d_camera_issue(&scene, &settings.runtime) {
            let mut message = issue.message(raf_core::config::Language::English);
            if let Some(detail) = issue.detail() {
                message.push_str(": ");
                message.push_str(&detail);
            }
            preparation_errors.push(message);
        }
        if let Err(error) = raf_assets::animation_asset::resolve_scene(root, &mut scene) {
            preparation_errors.push(format!("animation: {error}"));
        }
        let animation = match AnimationPlayback::prepare(&scene) {
            Ok(animation) => animation,
            Err(error) => {
                preparation_errors.push(format!("animation: {error}"));
                AnimationPlayback::default()
            }
        };
        let (mind, mind_warnings) = crate::mind::MindRuntime::prepare(&scene, root);
        preparation_warnings.extend(mind_warnings);
        let (motion, motion_warnings) = crate::motion::MotionRuntime::prepare(&scene, root);
        preparation_warnings.extend(motion_warnings);
        let (scripts, report) = if settings.enable_scripting
            && settings.script_execution_mode != ScriptExecutionMode::Disabled
        {
            let options = ScriptRuntimeOptions {
                root_is_project: true,
                allow_rhai: settings.allowed_script_languages.has(ScriptLanguage::Rhai),
                allow_nodes: settings.allowed_script_languages.has(ScriptLanguage::Nodes),
                max_time_ms: preferences.script_budget_ms as u64,
                max_operations: preferences.script_operation_limit,
                max_entities: entity_limit,
                cancellation: cancellation.clone(),
                ..ScriptRuntimeOptions::default()
            };
            let (scripts, report) =
                RhaiScriptRuntime::load_with_progress(&scene, Some(root), options, progress);
            (Some(scripts), report)
        } else {
            (None, ScriptRuntimeReport::default())
        };
        if cancellation.load(Ordering::Relaxed) {
            return Err(vec!["Runtime preparation cancelled".into()]);
        }
        let (physics, physics_errors) = if settings.enable_physics {
            PhysicsWorld::prepare_lenient(&scene)
        } else {
            (PhysicsWorld::default(), Vec::new())
        };
        preparation_errors.extend(
            physics_errors
                .into_iter()
                .map(|error| format!("physics: {error}")),
        );
        let mut terrain = RuntimeTerrainSet::default();
        let terrain_messages = terrain.prepare(
            &scene,
            root,
            crate::terrain::focus_from_scene(&scene, settings.runtime.active_camera),
        );
        let navigation = Arc::new(Mutex::new(RuntimeNavigation::default()));
        navigation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .configure_project(root);
        let script_navigation: Arc<dyn NavigationHost + Send + Sync> =
            Arc::new(RuntimeNavigationHost::new(Arc::clone(&navigation)));
        let starter = starter::Gameplay::new(&scene);
        let mut world = Self {
            other_players: starter.others(&scene),
            starter,
            previous_camera: None,
            status: RuntimeStatus {
                instance,
                phase: RuntimePhase::Preparing,
                fixed_ticks: 0,
                elapsed_seconds: 0.0,
                script_instances: scripts.as_ref().map_or(0, |s| s.script_count()),
                camera_ready: false,
                last_error: None,
            },
            scene,
            scripts,
            settings,
            preferences,
            accumulator: 0.0,
            pending_input: InputSnapshot::default(),
            physics,
            animation,
            mind,
            motion,
            terrain,
            navigation,
            physics_debug_loads: Vec::new(),
            vehicle_telemetry: Vec::with_capacity(MAX_VEHICLE_TELEMETRY),
            diagnostics: VecDeque::new(),
            audio: Vec::new(),
            last_reload: Instant::now(),
            focus_paused: false,
            fallback_services: raf_script::services::RuntimeServices::default(),
            fallback_ui: raf_ui::game_ui::UiGameRuntime::default(),
            storage_config: None,
            storage: None,
            services_enabled: false,
            shutdown_started: None,
        };
        world.record(report);
        for warning in preparation_warnings {
            world.note_warning(warning);
        }
        for error in preparation_errors {
            world.note_error(error);
        }
        for message in terrain_messages {
            world.note_warning(message);
        }
        if let Some(scripts) = &mut world.scripts {
            scripts.set_navigation_host(Some(script_navigation));
        }
        let progress_policy = world.settings.runtime.progress.clone();
        if let Err(error) = world.services_mut().progress.configure(progress_policy) {
            world.note_error(format!("progress: {error}"));
        }
        if let Some(scripts) = &mut world.scripts {
            scripts.view.active_camera = world.settings.runtime.active_camera;
            scripts.view.view_mode = world.settings.runtime.view_mode;
            scripts.view.advanced_physics =
                world.settings.enable_physics && world.settings.runtime.advanced_physics;
            scripts.view.character_defaults = Some([
                world.settings.runtime.character_jump_height,
                world.settings.runtime.character_speed,
                world.settings.runtime.character_max_slope_degrees,
            ]);
            scripts.view.quality_base = RuntimeQuality::from_settings(&world.settings);
        }
        world.status.camera_ready = world.camera_pose().is_some();
        Ok(world)
    }
    pub fn status(&self) -> &RuntimeStatus {
        &self.status
    }

    pub fn starter_active(&self) -> bool {
        self.starter.active()
    }
    pub fn interaction_token(&self) -> Option<Uuid> {
        self.starter.target_uuid()
    }
    pub fn interaction_prompt(&self) -> Option<&str> {
        self.starter.prompt.as_ref().map(|v|v.summary.as_str())
    }
    pub fn interaction_details(&self) -> Option<&std::sync::Arc<InteractionPrompt>> {
        self.starter.prompt.as_ref()
    }
    /// Interaction prompt with authored presentation labels.
    ///
    /// The starter composes the prompt from the authored entity names. A scene
    /// may hold many entities that share one readable label, so the prompt
    /// resolves the authored display label instead of the identity name. The
    /// identity never changes: only the text a player reads does.
    pub fn interaction_prompt_with_labels(&self) -> Option<std::sync::Arc<InteractionPrompt>> {
        let prompt = self.starter.prompt.as_ref()?.clone();
        let scene = &self.scene;
        let label_for = |uuid: Uuid| -> Option<String> {
            scene
                .iter()
                .find(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid)
                .and_then(|(_, node)| node.display_label())
        };
        let mut resolved = (*prompt).clone();
        for candidate in resolved.candidates.iter_mut() {
            if let Some(label) = label_for(candidate.uuid) {
                candidate.name = label;
            }
        }
        if let Some(uuid) = self.starter.target_uuid() {
            if let Some(label) = label_for(uuid) {
                if resolved.summary.starts_with(&resolved.name) {
                    resolved.summary =
                        format!("{}{}", label, &resolved.summary[resolved.name.len()..]);
                }
                resolved.name = label;
            }
        }
        Some(std::sync::Arc::new(resolved))
    }
    pub fn physics_spatial_metrics(&self) -> crate::physics::SpatialMetrics {
        self.physics.spatial_metrics()
    }

    pub fn physics_gravity(&self) -> Vec3 {
        if self.settings.runtime.advanced_physics {
            self.scripts
                .as_ref()
                .and_then(|scripts| scripts.view.world_gravity)
                .unwrap_or(self.settings.runtime.gravity)
        } else {
            Vec3::new(0.0, -9.81, 0.0)
        }
    }

    pub fn physics_joint_breaks(&self) -> &[crate::physics::JointBreak] {
        self.physics.joint_breaks()
    }

    /// Read-only telemetry from the last fixed tick, ordered by node index.
    pub fn vehicle_telemetry(&self) -> &[VehicleTelemetry] {
        &self.vehicle_telemetry
    }

    pub fn vehicle_telemetry_for(&self, body: Uuid) -> Option<&VehicleTelemetry> {
        self.vehicle_telemetry
            .iter()
            .find(|telemetry| telemetry.body == body)
    }

    /// Clears retained vehicle state immediately. Script resets are queued and
    /// applied at the next fixed tick; hosts can call this for tooling.
    pub fn reset_vehicle(&mut self, body: Uuid) -> bool {
        self.physics.reset_vehicle(body)
    }

    pub fn physics_impacts(&self) -> &[crate::physics::PhysicsImpact] {
        self.physics.impacts()
    }
    /// Read-only terrain owner, for hosts that need pages, failures or budgets.
    pub fn terrain(&self) -> &RuntimeTerrainSet {
        &self.terrain
    }
    /// Deterministic per-node terrain state. Pages are never serialized.
    pub fn terrain_snapshot(&self) -> TerrainSetSnapshot {
        self.terrain.snapshot()
    }
    /// Highest resident terrain surface at a world XZ position.
    ///
    /// Returns `None` when no collision-enabled node has a resident LOD0 page
    /// at that position; it never invents a flat fallback plane.
    pub fn terrain_height_at(&self, world_x: f32, world_z: f32) -> Option<f32> {
        self.terrain.height_at(world_x, world_z)
    }
    pub fn terrain_sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
        self.terrain.sample_at(world_x, world_z)
    }
    /// Fixed-diagonal raycast over resident LOD0 terrain pages.
    pub fn terrain_raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> Option<TerrainRayHit> {
        self.terrain.raycast(origin, direction, max_distance_m)
    }
    fn push_diagnostic(&mut self, diagnostic: RuntimeDiagnostic) {
        if self.diagnostics.len() == 256 {
            self.diagnostics.pop_front();
        }
        self.diagnostics.push_back(diagnostic);
    }

    fn note(&mut self, message: String) {
        self.push_diagnostic(RuntimeDiagnostic::info("runtime.note", "runtime", message));
    }

    /// Records a recoverable runtime problem without changing the phase.
    /// Structured severity survives to every console instead of relying on a
    /// display prefix.
    pub fn note_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.status.last_error = Some(message.clone());
        self.push_diagnostic(RuntimeDiagnostic::error(
            "runtime.error",
            "runtime",
            message,
        ));
    }

    /// Records a degraded-but-usable condition. Warnings never become
    /// `last_error`, so `runtime.state` does not report them as script errors.
    pub fn note_warning(&mut self, message: impl Into<String>) {
        self.push_diagnostic(RuntimeDiagnostic::warning(
            "runtime.warning",
            "runtime",
            message,
        ));
    }
    pub fn animation_bones(&self) -> &[(raf_core::scene::SceneNodeId, Uuid)] {
        self.animation.bone_nodes()
    }
    /// Read-only borrow of the deterministic RafMind runtime.
    pub fn mind(&self) -> &crate::mind::MindRuntime {
        &self.mind
    }
    /// Read-only borrow of the deterministic RafMotion runtime.
    pub fn motion(&self) -> &crate::motion::MotionRuntime {
        &self.motion
    }
    /// JSON snapshot of all RafMind agents for evidence reports.
    pub fn mind_snapshot(&self) -> serde_json::Value {
        self.mind.snapshot(&self.scene)
    }
    /// Deterministic JSON diagnostic snapshot of all RafMotion state.
    pub fn motion_snapshot(&self) -> serde_json::Value {
        self.motion.snapshot()
    }
    /// Read-only borrow of the deterministic navigation state.
    pub fn navigation(&self) -> std::sync::MutexGuard<'_, RuntimeNavigation> {
        self.navigation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Host-side mutable borrow used by editor tooling and deterministic tests.
    pub fn navigation_mut(&mut self) -> std::sync::MutexGuard<'_, RuntimeNavigation> {
        self.navigation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Compact navigation diagnostics for hosts that do not render the overlay.
    pub fn navigation_snapshot(&self) -> crate::navigation::NavigationSnapshot {
        self.navigation().snapshot()
    }
    pub fn physics_debug_loads(&self) -> &[PhysicsDebugLoad] {
        &self.physics_debug_loads
    }

    fn sample_physics_debug_loads(&mut self) {
        self.physics_debug_loads.clear();
        if !self.settings.runtime.physics_debug_draw || !self.settings.runtime.advanced_physics {
            return;
        }
        self.physics_debug_loads.extend(
            self.scene
                .iter()
                .filter_map(|(_, node)| {
                    let body = &node.rigid_body;
                    (body.enabled
                        && !body.is_character
                        && body.body_type == raf_core::scene::RigidBodyType::Dynamic
                        && (body.force != Vec3::ZERO
                            || body.torque != Vec3::ZERO
                            || body.impulse != Vec3::ZERO))
                        .then_some(PhysicsDebugLoad {
                            body: node.uuid,
                            force: body.force,
                            torque: body.torque,
                            impulse: body.impulse,
                        })
                })
                .take(MAX_DEBUG_LOADS),
        );
    }
    pub fn project_settings(&self) -> &ProjectSettings {
        &self.settings
    }
    pub fn game_ui(&self) -> &raf_ui::game_ui::UiGameRuntime {
        self.scripts
            .as_ref()
            .map(|s| &s.view.game_ui)
            .unwrap_or(&self.fallback_ui)
    }
    pub fn game_ui_mut(&mut self) -> &mut raf_ui::game_ui::UiGameRuntime {
        self.scripts
            .as_mut()
            .map(|s| &mut s.view.game_ui)
            .unwrap_or(&mut self.fallback_ui)
    }
    fn with_motion_ui<R>(
        &mut self,
        logic: impl FnOnce(
            &mut crate::motion::MotionRuntime,
            &mut SceneGraph,
            &mut raf_ui::game_ui::UiGameRuntime,
        ) -> R,
    ) -> R {
        let motion = &mut self.motion;
        let scene = &mut self.scene;
        let fallback_ui = &mut self.fallback_ui;
        let scripts = self.scripts.as_mut();
        let ui = match scripts {
            Some(scripts) => &mut scripts.view.game_ui,
            None => fallback_ui,
        };
        logic(motion, scene, ui)
    }
    fn sync_mind_state_variables(&mut self) {
        let targets: Vec<(raf_core::scene::SceneNodeId, Uuid)> = self
            .scene
            .iter()
            .filter(|(id, node)| self.scene.is_valid_node(*id) && node.mind.is_some())
            .map(|(id, node)| (id, node.uuid))
            .collect();
        for (id, uuid) in targets {
            let Some(view) = self.mind.state(uuid) else {
                continue;
            };
            let action = view.action.unwrap_or_default();
            let focus = view
                .focus
                .map(|focus| focus.to_string())
                .unwrap_or_default();
            let profile = view.profile;
            let emotions: Vec<(String, f32)> = view
                .emotions
                .into_iter()
                .map(|(channel, value)| (format!("mind.emotion.{channel}"), value))
                .collect();
            let Some(node) = self.scene.get(id) else {
                continue;
            };
            if node.uuid != uuid || node.mind.is_none() {
                continue;
            }
            let unchanged = node_text_matches(node, "mind.action", &action)
                && node_text_matches(node, "mind.focus", &focus)
                && node_text_matches(node, "mind.profile", &profile)
                && emotions
                    .iter()
                    .all(|(name, value)| node_number_matches(node, name, *value));
            if unchanged {
                continue;
            }
            let Some(node) = self.scene.get_mut(id) else {
                continue;
            };
            if node.uuid != uuid || node.mind.is_none() {
                continue;
            }
            node.set_variable("mind.action", VariableValue::Text(action));
            node.set_variable("mind.focus", VariableValue::Text(focus));
            node.set_variable("mind.profile", VariableValue::Text(profile));
            for (name, value) in emotions {
                node.set_variable(&name, VariableValue::Number(value));
            }
        }
    }
    pub fn services(&self) -> &raf_script::services::RuntimeServices {
        self.scripts
            .as_ref()
            .map(|s| &s.view.services)
            .unwrap_or(&self.fallback_services)
    }
    pub fn services_mut(&mut self) -> &mut raf_script::services::RuntimeServices {
        self.scripts
            .as_mut()
            .map(|s| &mut s.view.services)
            .unwrap_or(&mut self.fallback_services)
    }
    pub fn configure_storage(&mut self, config: crate::storage::StorageConfig) {
        self.storage_config = Some(config);
    }
    pub fn activate_services(&mut self) {
        self.services_enabled = true;
    }
    /// Only the host may move an already-prepared candidate across the commit boundary.
    pub fn adopt_storage_worker(&mut self, previous: &mut Self) {
        self.storage = previous.storage.take();
        self.storage_config = previous.storage_config.take();
    }
    pub fn take_session_request(&mut self) -> Option<Uuid> {
        self.services_mut().requested_session.take()
    }
    pub fn transition_failed(&mut self, error: String) {
        let services = self.services_mut();
        services.transition_status = "failed";
        services.transition_error = Some(error);
    }
    pub fn poll_services(&mut self, dt: f64) {
        if !self.services_enabled {
            return;
        }
        if let Some(receipt) = self.storage.as_ref().and_then(|s| s.poll()) {
            if let raf_script::services::ProgressOutcome::Failed(error) = &receipt.outcome {
                self.note_error(error.clone());
            }
            self.services_mut().progress.complete(receipt);
        }
        if self.status.phase == RuntimePhase::Running {
            self.services_mut().progress.autosave(dt);
        }
        if let Some(request) = self.services_mut().progress.take_request() {
            if self.storage.is_none() {
                let created = self
                    .storage_config
                    .clone()
                    .ok_or_else(|| "progress.host_unavailable".to_string())
                    .and_then(crate::storage::StorageWorker::new);
                match created {
                    Ok(worker) => self.storage = Some(worker),
                    Err(error) => {
                        self.services_mut().progress.complete(
                            raf_script::services::ProgressReceipt {
                                id: request.id,
                                revision: request.revision,
                                outcome: raf_script::services::ProgressOutcome::Failed(error),
                            },
                        );
                        return;
                    }
                }
            }
            if let Some(worker) = &self.storage {
                if let Err(receipt) = worker.submit(request) {
                    self.services_mut().progress.complete(receipt);
                }
            }
        }
    }
    pub fn attach_graph(&mut self, graph: &raf_nodes::NodeGraph) -> Result<(), Vec<String>> {
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.attach_graph(graph);
            if !report.errors.is_empty() {
                return Err(report.errors);
            }
            self.record(report);
        }
        Ok(())
    }
    pub fn active_camera_uuid(&self) -> Option<Uuid> {
        self.scripts
            .as_ref()
            .map(|s| s.view.active_camera)
            .unwrap_or(self.settings.runtime.active_camera)
    }
    pub fn presentation_camera_pose(&self) -> Option<RuntimeCameraPose> {
        let pose = self.camera_pose()?;
        if self.status.phase != RuntimePhase::Running {
            return Some(pose);
        }
        let Some((uuid, previous)) = &self.previous_camera else {
            return Some(pose);
        };
        if *uuid != self.active_camera_uuid() || previous.projection != pose.projection {
            return Some(pose);
        }
        let alpha = (self.accumulator / self.fixed_step()).clamp(0.0, 1.0) as f32;
        let orientation = |p: &RuntimeCameraPose| {
            let right = p.forward.cross(p.up).normalize_or_zero();
            glam::Quat::from_mat3(&glam::Mat3::from_cols(
                right,
                right.cross(p.forward).normalize_or_zero(),
                -p.forward,
            ))
        };
        let rotation = orientation(previous).slerp(orientation(&pose), alpha);
        Some(RuntimeCameraPose {
            position: previous.position.lerp(pose.position, alpha),
            forward: rotation * -Vec3::Z,
            up: rotation * Vec3::Y,
            projection: pose.projection,
        })
    }
    /// Starting occurs only after the loading frame has been presented.
    pub fn start(&mut self) {
        if self.status.phase != RuntimePhase::Preparing {
            return;
        }
        self.status.phase = RuntimePhase::Running;
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.call_start(&mut self.scene);
            self.record(report);
        }
        self.status.camera_ready = self.camera_pose().is_some();
        let animation_gravity = self.settings.enable_physics.then(|| self.physics_gravity());
        self.animation
            .tick(&mut self.scene, 0.0, 0.0, &[], animation_gravity);
        if animation_gravity.is_some() && self.settings.runtime.advanced_physics {
            self.animation.blend_physics(&mut self.scene);
        }
        if self.settings.enable_audio {
            let names: Vec<String> = self
                .scene
                .iter()
                .filter(|(id, n)| {
                    self.scene.is_valid_node(*id)
                        && n.audio_source.enabled
                        && n.audio_source.autoplay
                        && !n.audio_source.clip.is_empty()
                })
                .map(|(_, n)| n.name.clone())
                .take(16)
                .collect();
            self.audio
                .extend(names.into_iter().map(|name| AudioCommand::Play { name }));
        }
    }
    pub fn control(&mut self, control: RuntimeControl) {
        if control != RuntimeControl::Reload {
            self.services_mut().cursor = raf_script::services::CursorIntent::default();
            self.services_mut().effective_cursor = raf_script::services::CursorCapture::Free;
        }
        self.pending_input = InputSnapshot::default();
        self.previous_camera = None;
        match control {
            RuntimeControl::Pause if self.status.phase == RuntimePhase::Running => {
                self.status.phase = RuntimePhase::Paused;
                self.focus_paused = false;
                self.accumulator = 0.0;
            }
            RuntimeControl::Resume if self.status.phase == RuntimePhase::Paused => {
                self.status.phase = RuntimePhase::Running;
                self.focus_paused = false;
                self.accumulator = 0.0;
            }
            RuntimeControl::Step if self.status.phase == RuntimePhase::Paused => {
                self.tick(&InputSnapshot::default())
            }
            RuntimeControl::Stop => self.stop(),
            RuntimeControl::Reload
                if matches!(
                    self.status.phase,
                    RuntimePhase::Running | RuntimePhase::Paused
                ) =>
            {
                self.reload()
            }
            _ => {}
        }
    }
    pub fn set_focused(&mut self, focused: bool) {
        if !focused {
            self.services_mut().cursor = raf_script::services::CursorIntent::default();
            self.services_mut().effective_cursor = raf_script::services::CursorCapture::Free;
            self.pending_input = InputSnapshot::default();
        }
        if !self.settings.pause_when_unfocused {
            return;
        }
        if !focused && self.status.phase == RuntimePhase::Running {
            self.status.phase = RuntimePhase::Paused;
            self.focus_paused = true;
            self.accumulator = 0.0;
        } else if focused && self.focus_paused && self.status.phase == RuntimePhase::Paused {
            self.status.phase = RuntimePhase::Running;
            self.focus_paused = false;
            self.accumulator = 0.0;
        }
    }
    /// Fixed simulation is independent of display pacing. Catch-up is bounded.
    pub fn advance(&mut self, real_dt: f64, input: &InputSnapshot) -> bool {
        self.poll_services(if real_dt.is_finite() { real_dt } else { 0.0 });
        if self.status.phase == RuntimePhase::Stopping {
            if !self.services().progress.busy()
                || self
                    .shutdown_started
                    .is_some_and(|time| time.elapsed() >= Duration::from_secs(2))
            {
                if self.services().progress.busy() {
                    self.note("progress.write_not_confirmed_on_stop".into());
                }
                self.finish_stop();
            }
            return false;
        }
        if self.status.phase != RuntimePhase::Running || !real_dt.is_finite() || real_dt < 0.0 {
            return false;
        }
        if self.preferences.hot_reload && self.last_reload.elapsed() >= Duration::from_secs(1) {
            self.reload();
            self.last_reload = Instant::now();
            if self.status.phase != RuntimePhase::Running {
                return false;
            }
        }
        let step = self.fixed_step();
        if input.pointer_blocked {
            self.pending_input.suppress_pointer();
        }
        if input.keyboard_blocked {
            self.pending_input.suppress_keyboard();
        }
        self.pending_input.accumulate_edges(input);
        self.accumulator += real_dt.min(0.25);
        let mut ticks = 0;
        while self.accumulator + f64::EPSILON >= step
            && ticks < 4
            && self.status.phase == RuntimePhase::Running
        {
            let mut snapshot = input.clone();
            // Edge-triggered input is consumed once, not for every catch-up tick.
            snapshot.clear_edges();
            snapshot.accumulate_edges(&std::mem::take(&mut self.pending_input));
            self.tick(&snapshot);
            self.accumulator -= step;
            ticks += 1;
        }
        if ticks == 4 && self.accumulator >= step {
            self.accumulator %= step;
        }
        ticks > 0
    }
    /// Advances exactly `ticks` fixed simulation steps with the supplied input.
    ///
    /// Deterministic hosts use this instead of wall-clock accumulation. The
    /// world stops early when it leaves `Running`/`Paused` or reaches a stopped
    /// or failed phase; the return value reports whether every tick ran.
    /// Edge-triggered input is consumed by the first tick only.
    pub fn advance_fixed(&mut self, ticks: u32, input: &InputSnapshot) -> bool {
        let mut completed = 0;
        let mut snapshot = input.clone();
        while completed < ticks {
            if !matches!(
                self.status.phase,
                RuntimePhase::Running | RuntimePhase::Paused
            ) {
                break;
            }
            self.tick(&snapshot);
            snapshot.clear_edges();
            completed = completed.saturating_add(1);
        }
        self.status.camera_ready = self.camera_pose().is_some();
        completed == ticks
    }
    /// Legacy plain-text view of the diagnostic queue.
    ///
    /// New hosts should drain structured events so severity and script source
    /// do not have to be parsed back out of the text.
    pub fn drain_diagnostics(&mut self) -> Vec<String> {
        self.diagnostics
            .drain(..)
            .map(|diagnostic| match diagnostic.severity {
                RuntimeDiagnosticSeverity::Info => diagnostic.message,
                RuntimeDiagnosticSeverity::Warning => format!("WARNING: {}", diagnostic.message),
                RuntimeDiagnosticSeverity::Error => format!("ERROR: {}", diagnostic.message),
            })
            .collect()
    }

    /// Structured diagnostics for the editor console and the inline runtime log.
    pub fn drain_diagnostic_events(&mut self) -> Vec<RuntimeDiagnostic> {
        self.diagnostics.drain(..).collect()
    }
    pub fn drain_audio(&mut self) -> Vec<AudioCommand> {
        std::mem::take(&mut self.audio)
    }

    pub fn audio_settings(&self) -> &raf_core::runtime_config::AudioSettings {
        &self.settings.runtime.audio
    }
    pub fn emit_ui_event(
        &mut self,
        name: &str,
        value: raf_script::ScriptValue,
    ) -> Result<(), String> {
        if let Some(scripts) = &mut self.scripts {
            scripts.emit_event(name, value)
        } else {
            Err("this runtime has no executable scripts".into())
        }
    }
    pub fn has_active_simulation(&self) -> bool {
        self.status.phase == RuntimePhase::Running
            && (self
                .scripts
                .as_ref()
                .is_some_and(|s| s.active_script_count() > 0)
                || self.mind.has_active()
                || self.motion.has_active()
                || self.physics.has_dynamic_bodies()
                || self.terrain.has_nodes()
                || self.navigation().is_active()
                || self.animation.is_active()
                || (self.settings.particle_runtime.enabled
                    && self.scene.iter().any(|(id, node)| {
                        self.scene.is_valid_node(id)
                            && node.particle_system.as_ref().is_some_and(|particles| {
                                particles.visible
                                    && particles.playback
                                        == raf_core::scene::ParticlePlayback::Playing
                            })
                    }))
                || self.scene.environment().advanced(1.0) != self.scene.environment().clone())
    }
    pub fn presentation_environment(&self) -> raf_core::environment::EnvironmentSettings {
        self.scripts
            .as_ref()
            .map(|scripts| scripts.view.environment(self.scene.environment().clone()))
            .unwrap_or(self.scene.environment().clone())
    }
    /// Publishes the current logical game viewport dimensions to Rhai scripts.
    pub fn set_viewport_size(&mut self, width: u32, height: u32) {
        if let Some(scripts) = &mut self.scripts {
            scripts.view.set_viewport_size(width, height);
        }
    }
    /// Effective graphics quality for this instance, including local script overrides.
    pub fn presentation_quality(&self) -> RuntimeQuality {
        self.scripts
            .as_ref()
            .map(|scripts| scripts.view.quality())
            .unwrap_or_else(|| RuntimeQuality::from_settings(&self.settings))
    }
    /// Revision token for retained presentation caches. Combines scene
    /// document changes, script environment and quality overrides, physics
    /// debug overlays and the RafMotion revision. Motion advances its
    /// revision per accepted command and active tick, so timelines, tweens,
    /// procedural poses and UI motion rebuild the retained packet while idle
    /// motion keeps the previous revision.
    pub fn presentation_revision(&self) -> u64 {
        self.scene.document_revision()
            ^ self
                .scripts
                .as_ref()
                .map(|scripts| scripts.view.environment_revision().rotate_left(17))
                .unwrap_or(0)
            ^ self
                .scripts
                .as_ref()
                .map(|scripts| scripts.view.quality_revision().rotate_left(47))
                .unwrap_or(0)
            ^ self.motion.revision().rotate_left(23)
            ^ if self.settings.enable_physics && self.settings.runtime.physics_debug_draw {
                self.status.fixed_ticks.rotate_left(33)
            } else {
                0
            }
    }
    fn fixed_step(&self) -> f64 {
        1.0 / self.settings.runtime.fixed_hz.clamp(15, 120) as f64
    }

    /// Auto-steps every scene-authored wheeled body once per fixed tick.
    ///
    /// Selection is component-based: any valid node with a `vehicle`
    /// component and an enabled dynamic rigid body participates, regardless of
    /// its name or tags. Invalid bodies are reported as telemetry issues
    /// instead of receiving an invented mass.
    fn step_vehicles(&mut self, dt: f32, input: &InputSnapshot) {
        self.vehicle_telemetry.clear();
        let script_state = self
            .scripts
            .as_mut()
            .map(|scripts| std::mem::take(&mut scripts.view.vehicle));
        let mapped = crate::physics::vehicle_controls_from_input(input);
        let gravity = self.physics_gravity();
        let mut prepared = false;
        for index in 0..self.scene.len() {
            if self.vehicle_telemetry.len() >= MAX_VEHICLE_TELEMETRY {
                break;
            }
            let id = raf_core::scene::SceneNodeId(index);
            if !self.scene.is_valid_node(id) {
                continue;
            }
            let Some((uuid, mass, wheel_count, issue)) = self.scene.get(id).and_then(|node| {
                let config = node.vehicle.as_ref()?;
                Some((
                    node.uuid,
                    node.rigid_body.mass,
                    config.wheels.len(),
                    vehicle_issue(&self.scene, id, node, config),
                ))
            }) else {
                continue;
            };
            if let Some(issue) = issue {
                self.vehicle_telemetry.push(VehicleTelemetry::invalid(
                    uuid,
                    mass,
                    wheel_count,
                    issue,
                ));
                continue;
            }
            if script_state
                .as_ref()
                .is_some_and(|state| state.resets.contains(&uuid))
            {
                self.physics.reset_vehicle(uuid);
            }
            let controls = script_state
                .as_ref()
                .and_then(|state| state.controls.get(&uuid).copied())
                .unwrap_or(mapped);
            if !prepared {
                match self.physics.begin_vehicle_tick(&self.scene, dt, gravity) {
                    Ok(()) => prepared = true,
                    Err(error) => {
                        self.note(error);
                        break;
                    }
                }
            }
            let stepped = {
                let terrain = self.terrain.collision();
                self.physics.step_authored_vehicle_with_terrain(
                    &mut self.scene,
                    id,
                    controls,
                    dt,
                    gravity,
                    Some(&terrain as &dyn crate::physics::VehicleTerrainQuery),
                )
            };
            match stepped {
                Ok(_) => {
                    let mass = self
                        .scene
                        .get(id)
                        .map(|node| node.rigid_body.mass)
                        .unwrap_or(mass);
                    if let Some(state) = self.physics.vehicle_state(uuid) {
                        self.vehicle_telemetry
                            .push(VehicleTelemetry::from_state(uuid, mass, state));
                    }
                }
                Err(error) => {
                    self.vehicle_telemetry.push(VehicleTelemetry::invalid(
                        uuid,
                        mass,
                        wheel_count,
                        VehicleIssue::InvalidConfig,
                    ));
                    self.note(error);
                }
            }
        }
        if let Some(mut script_state) = script_state {
            for telemetry in &self.vehicle_telemetry {
                script_state.telemetry.insert(telemetry.body, *telemetry);
            }
            script_state.telemetry.retain(|body, _| {
                self.vehicle_telemetry
                    .iter()
                    .any(|telemetry| telemetry.body == *body)
            });
            script_state.resets.clear();
            if let Some(scripts) = &mut self.scripts {
                scripts.view.vehicle = script_state;
            }
        }
    }

    fn tick(&mut self, input: &InputSnapshot) {
        if !matches!(
            self.status.phase,
            RuntimePhase::Running | RuntimePhase::Paused
        ) {
            return;
        }
        let dt = self.fixed_step() as f32;
        self.scene
            .set_environment(self.scene.environment().advanced(dt));
        self.previous_camera = self
            .camera_pose()
            .map(|pose| (self.active_camera_uuid(), pose));
        let mut input = input.clone();
        for action in self.settings.runtime.input_actions.iter().take(128) {
            if action.name.is_empty() || action.name.len() > 128 {
                continue;
            }
            let held = action
                .keys
                .iter()
                .take(16)
                .any(|key| input.binding_held(key));
            let pressed = action
                .keys
                .iter()
                .take(16)
                .any(|key| input.binding_pressed(key));
            let released = !held
                && action
                    .keys
                    .iter()
                    .take(16)
                    .any(|key| input.binding_released(key));
            if held {
                input
                    .keys_held
                    .push(format!("action:{}", action.name.to_ascii_lowercase()));
            }
            if pressed {
                input
                    .keys_pressed
                    .push(format!("action:{}", action.name.to_ascii_lowercase()));
            }
            if released {
                input
                    .keys_released
                    .push(format!("action:{}", action.name.to_ascii_lowercase()));
            }
        }
        for axis in self.settings.runtime.input_axes.iter().take(128) {
            if axis.name.is_empty() || axis.name.len() > 128 || !axis.scale.is_finite() {
                continue;
            }
            let source = |name: &str| match name {
                "mouse_x" => input.mouse_delta[0],
                "mouse_y" => input.mouse_delta[1],
                "relative_x" => input.mouse_relative[0],
                "relative_y" => input.mouse_relative[1],
                "wheel_x" => input.mouse_wheel[0],
                "wheel_y" => input.mouse_wheel[1],
                "" => 0.0,
                _ => {
                    if input.binding_held(name) {
                        1.0
                    } else {
                        0.0
                    }
                }
            };
            let value = ((source(&axis.positive) - source(&axis.negative))
                * axis.scale.clamp(-100.0, 100.0))
            .clamp(-1e6, 1e6);
            input.axes.insert(axis.name.to_ascii_lowercase(), value);
        }
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.update(&mut self.scene, dt, &input);
            if !self.record(report) {
                return;
            }
        }
        if matches!(
            self.status.phase,
            RuntimePhase::Stopped | RuntimePhase::Failed
        ) {
            return;
        }
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.fixed_update(&mut self.scene, dt, &input);
            if !self.record(report) {
                return;
            }
        }
        if matches!(
            self.status.phase,
            RuntimePhase::Stopped | RuntimePhase::Failed
        ) {
            return;
        }
        // Terrain streams once per fixed tick. Collision is read after this
        // update, so newly installed LOD0 pages are visible to the same step.
        let terrain_focus =
            crate::terrain::focus_from_scene(&self.scene, self.active_camera_uuid());
        for message in self.terrain.update(&self.scene, terrain_focus) {
            self.note(message);
        }
        let animation_gravity = self.settings.enable_physics.then(|| self.physics_gravity());
        if let Some(gravity) = animation_gravity {
            if self.settings.runtime.advanced_physics {
                self.animation.drive_bodies(&mut self.scene);
                crate::wind::step(&mut self.scene, self.status.elapsed_seconds, dt);
            }
            self.sample_physics_debug_loads();
            self.starter
                .drive(&mut self.scene, &input, dt, &mut self.physics);
            for controller in &mut self.other_players {
                controller.drive(&mut self.scene, &input, dt, &mut self.physics);
            }
            self.step_vehicles(dt, &input);
            let collision = self.terrain.collision();
            let result = self.physics.step_with_terrain(
                &mut self.scene,
                dt,
                gravity,
                self.settings.runtime.advanced_physics,
                Some(&collision),
            );
            if let Err(error) = result {
                if !self.record(ScriptRuntimeReport {
                    errors: vec![error],
                    ..ScriptRuntimeReport::default()
                }) {
                    return;
                }
            }
        }
        let starter_camera = self.active_camera_uuid();
        let terrain = self.terrain.collision();
        let fall_gravity = animation_gravity.unwrap_or(Vec3::ZERO);
        self.starter.pose(
            &mut self.scene,
            &input,
            dt,
            &mut self.physics,
            self.settings.runtime.proximity,
            starter_camera,
            Some(&terrain),
            fall_gravity,
        );
        for controller in &mut self.other_players {
            controller.pose(
                &mut self.scene,
                &input,
                dt,
                &mut self.physics,
                self.settings.runtime.proximity,
                None,
                Some(&terrain),
                fall_gravity,
            );
        }
        self.emit_interaction_events();
        let impacts = if self.settings.enable_physics {
            self.physics.impacts()
        } else {
            &[]
        };
        let animation_time = (self.status.fixed_ticks.saturating_add(1)) as f64 * self.fixed_step();
        self.animation.tick(
            &mut self.scene,
            animation_time,
            dt,
            impacts,
            animation_gravity,
        );
        if let Some(gravity) = animation_gravity {
            self.animation
                .solve_contacts(&mut self.scene, &mut self.physics, gravity);
            if self.settings.runtime.advanced_physics {
                self.animation.blend_physics(&mut self.scene);
            }
        } else {
            self.animation.solve_unconstrained_contacts(&mut self.scene);
        }
        // Navigation runs once per fixed tick after physics/animation. Its
        // budgets are work-unit based, so catch-up ticks stay reproducible.
        {
            let navigation = std::sync::Arc::clone(&self.navigation);
            let mut navigation = navigation
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            navigation.tick(dt);
            // Bound crowd agents drive their scene entities in the same
            // fixed tick, before late_update scripts read transforms.
            navigation.sync_bound_entities(&mut self.scene);
        }
        // RafMind and RafMotion consume queued script commands after physics,
        // animation and navigation settle, then advance before late_update.
        let mut mind_commands = Vec::new();
        let mut motion_commands = Vec::new();
        let mut procedural_commands = Vec::new();
        if let Some(scripts) = self.scripts.as_mut() {
            mind_commands = std::mem::take(&mut scripts.view.mind_commands);
            motion_commands = std::mem::take(&mut scripts.view.motion_commands);
            procedural_commands = std::mem::take(&mut scripts.view.procedural_commands);
        }
        for cmd in mind_commands {
            if let Err(error) = self.mind.apply_command(cmd, &mut self.scene) {
                self.note_warning(format!("mind: {error}"));
            }
        }
        for cmd in motion_commands {
            let result =
                self.with_motion_ui(|motion, scene, ui| motion.apply_command(cmd, scene, ui));
            if let Err(error) = result {
                self.note_warning(format!("motion: {error}"));
            }
        }
        for cmd in procedural_commands {
            if let Err(error) = self.motion.apply_procedural(cmd, &mut self.scene) {
                self.note_warning(format!("motion: {error}"));
            }
        }
        let mind_events = self.mind.tick(dt, &mut self.scene);
        let motion_events = self.with_motion_ui(|motion, scene, ui| motion.tick(dt, scene, ui));
        self.sync_mind_state_variables();
        let mut event_warnings = Vec::new();
        if let Some(scripts) = &mut self.scripts {
            for event in mind_events {
                let name = event.name;
                let payload = event.payload;
                if let Err(error) =
                    scripts.emit_event(&name, raf_script::ScriptValue::String(payload))
                {
                    event_warnings.push(format!("mind: {error}"));
                }
            }
            for event in motion_events {
                let name = event.name;
                let payload = event.payload;
                if let Err(error) =
                    scripts.emit_event(&name, raf_script::ScriptValue::String(payload))
                {
                    event_warnings.push(format!("motion: {error}"));
                }
            }
        }
        for warning in event_warnings {
            self.note_warning(warning);
        }
        if self.settings.enable_physics {
            if let Some(scripts) = &mut self.scripts {
                let report = scripts.dispatch_physics_events(
                    &mut self.scene,
                    &input,
                    dt,
                    self.physics.events(),
                );
                if !self.record(report) {
                    return;
                }
            }
        }
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.late_update(&mut self.scene, dt, &input);
            if !self.record(report) {
                return;
            }
        }
        self.status.fixed_ticks = self.status.fixed_ticks.saturating_add(1);
        self.status.elapsed_seconds = self.status.fixed_ticks as f64 * self.fixed_step();
        self.status.camera_ready = self.camera_pose().is_some();
        self.poll_services(0.0);
    }
    /// Cumulative per-script/hook timings collected since the runtime started.
    pub fn script_profile(&self) -> Vec<raf_script::runtime::ScriptProfileEntry> {
        self.scripts
            .as_ref()
            .map(|scripts| scripts.profile_snapshot())
            .unwrap_or_default()
    }
    fn emit_interaction_events(&mut self) {
        let mut fired = std::mem::take(&mut self.starter.interactions);
        for controller in &mut self.other_players {
            fired.append(&mut controller.interactions);
        }
        if fired.is_empty() {
            return;
        }
        let Some(scripts) = &mut self.scripts else {
            return;
        };
        let mut warnings = Vec::new();
        for event in fired {
            let mut record = std::collections::BTreeMap::new();
            record.insert(
                "actor".to_string(),
                raf_script::ScriptValue::String(event.actor.to_string()),
            );
            record.insert(
                "target".to_string(),
                raf_script::ScriptValue::String(event.target.to_string()),
            );
            record.insert(
                "target_id".to_string(),
                raf_script::ScriptValue::Int(event.target_id as i64),
            );
            record.insert(
                "kind".to_string(),
                raf_script::ScriptValue::String(event.kind),
            );
            record.insert(
                "name".to_string(),
                raf_script::ScriptValue::String(event.name),
            );
            record.insert(
                "action".to_string(),
                raf_script::ScriptValue::String(event.action),
            );
            record.insert("slot".to_string(), raf_script::ScriptValue::Int(event.slot as i64));
            record.insert(
                "activated".to_string(),
                raf_script::ScriptValue::Bool(event.activated),
            );
            record.insert("count".to_string(), raf_script::ScriptValue::Float(event.count));
            if let Err(error) = scripts.emit_event("interaction", raf_script::ScriptValue::Record(record)) {
                warnings.push(format!("interaction event: {error}"));
            }
        }
        for warning in warnings {
            self.note_warning(warning);
        }
    }
    fn record(&mut self, report: ScriptRuntimeReport) -> bool {
        let failed = !report.errors.is_empty();
        if let Some(error) = report.errors.last() {
            self.status.last_error = Some(error.clone());
        }
        let at_ms = (self.status.elapsed_seconds.max(0.0) * 1000.0).round() as u64;
        if report.log_entries.is_empty() {
            for message in report.logs {
                self.push_diagnostic(
                    RuntimeDiagnostic::info("runtime.script.log", "runtime", message).at_ms(at_ms),
                );
            }
        } else {
            for log in report.log_entries {
                let (code, severity) = match log.level {
                    ScriptLogLevel::Info => ("runtime.script.log", RuntimeDiagnosticSeverity::Info),
                    ScriptLogLevel::Warning => {
                        ("runtime.script.warning", RuntimeDiagnosticSeverity::Warning)
                    }
                    ScriptLogLevel::Error => {
                        ("runtime.script.error", RuntimeDiagnosticSeverity::Error)
                    }
                };
                let source = if log.script_file.is_empty() {
                    "runtime".to_string()
                } else {
                    log.script_file
                };
                let detail = if log.owner.is_empty() {
                    log.hook
                } else {
                    format!("{} / {}", log.owner, log.hook)
                };
                self.push_diagnostic(
                    RuntimeDiagnostic::new(code, severity, source, log.message)
                        .detail(detail)
                        .at_ms(at_ms),
                );
            }
        }
        for error in report.errors {
            let (source, message, context) = script_error_diagnostic(&error);
            // The headless report currently persists diagnostic source and
            // message; include the hook context in the message so it is not
            // lost by that projection.
            let message = match context {
                Some(context) => format!("{context}: {message}"),
                None => message,
            };
            let diagnostic = RuntimeDiagnostic::error("runtime.script.error", source, message);
            self.push_diagnostic(diagnostic.at_ms(at_ms));
        }
        if let Some(scripts) = &mut self.scripts {
            let audio = scripts.drain_audio();
            if self.settings.enable_audio {
                self.audio.extend(
                    audio
                        .into_iter()
                        .take(256usize.saturating_sub(self.audio.len())),
                );
            }
            self.status.script_instances = scripts.active_script_count();
        }
        if failed
            && self.status.phase != RuntimePhase::Stopping
            && self.status.phase != RuntimePhase::Preparing
        {
            match self.preferences.error_policy {
                RuntimeErrorPolicy::Pause => {
                    self.status.phase = RuntimePhase::Paused;
                    self.focus_paused = false;
                }
                RuntimeErrorPolicy::DisableScript => {}
                RuntimeErrorPolicy::Stop => self.stop(),
            }
        }
        !failed || self.preferences.error_policy == RuntimeErrorPolicy::DisableScript
    }
    fn reload(&mut self) {
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.reload_changed();
            self.record(report);
        }
    }
    pub fn stop(&mut self) {
        if matches!(
            self.status.phase,
            RuntimePhase::Stopped | RuntimePhase::Stopping
        ) {
            return;
        }
        self.status.phase = RuntimePhase::Stopping;
        self.shutdown_started = Some(Instant::now());
        if let Some(scripts) = &mut self.scripts {
            let report = scripts.call_destroy(&mut self.scene);
            self.record(report);
        }
        self.audio.clear();
        self.services_mut().cursor = raf_script::services::CursorIntent::default();
        self.poll_services(0.0);
        self.pending_input = InputSnapshot::default();
        if self.services().progress.busy() {
            return;
        }
        self.finish_stop();
    }
    fn finish_stop(&mut self) {
        self.status.phase = RuntimePhase::Stopped;
        self.status.script_instances = 0;
        self.accumulator = 0.0;
        self.storage = None;
    }
    pub fn camera_pose(&self) -> Option<RuntimeCameraPose> {
        let uuid = self.active_camera_uuid()?;
        let mut matches = self
            .scene
            .iter()
            .filter(|(id, n)| self.scene.is_valid_node(*id) && n.uuid == uuid);
        let (id, node) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let projection = node.game_camera.as_ref()?.clone();
        if self.settings.runtime.view_mode.is_2d() && !projection.orthographic {
            return None;
        }
        if !projection.fov_degrees.is_finite()
            || !(1.0..179.0).contains(&projection.fov_degrees)
            || !projection.near.is_finite()
            || !projection.far.is_finite()
            || projection.near <= 0.0
            || projection.far <= projection.near
            || projection.far > 100_000.0
            || !projection.ortho_scale.is_finite()
            || projection.ortho_scale <= 0.0
        {
            return None;
        }
        let matrix = self.scene.world_matrix(id);
        let position = matrix.transform_point3(Vec3::ZERO);
        let forward = matrix.transform_vector3(-Vec3::Z).normalize_or_zero();
        let up = matrix.transform_vector3(Vec3::Y).normalize_or_zero();
        if !position.is_finite()
            || !forward.is_finite()
            || !up.is_finite()
            || forward.length_squared() < 0.5
            || up.length_squared() < 0.5
            || forward.cross(up).length_squared() < 0.001
        {
            return None;
        }
        Some(RuntimeCameraPose {
            position,
            forward,
            up,
            projection,
        })
    }
}
/// Resolves the runtime camera without failing the whole world.
///
/// A valid authored active camera wins. A stale or missing reference falls
/// back to the first usable authored game camera; 2D sessions require an
/// orthographic camera. The result is written back to project settings so
/// scripts, terrain and presentation all see the same camera.
fn select_runtime_camera(
    scene: &SceneGraph,
    settings: &mut ProjectSettings,
    warnings: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    let two_d = settings.runtime.view_mode.is_2d();
    let usable = |node: &raf_core::scene::SceneNode| {
        node.visible
            && node
                .game_camera
                .as_ref()
                .is_some_and(|camera| usable_game_camera(camera, two_d))
    };
    let requested = settings.runtime.active_camera;
    let requested_node = requested.and_then(|uuid| {
        scene
            .iter()
            .find(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid && usable(node))
    });
    let selected = requested_node.or_else(|| {
        scene
            .iter()
            .find(|(id, node)| scene.is_valid_node(*id) && usable(node))
    });
    match selected {
        Some((_id, node)) => {
            settings.runtime.active_camera = Some(node.uuid);
            if requested != Some(node.uuid) {
                if let Some(requested) = requested {
                    warnings.push(format!(
                        "active camera {requested} is unavailable; using '{}'",
                        node.name
                    ));
                } else {
                    warnings.push(format!("no active camera was set; using '{}'", node.name));
                }
            }
        }
        None => {
            settings.runtime.active_camera = None;
            errors.push("runtime.no_camera: no authored game camera is available".to_string());
        }
    }
}

/// Matches the projection rules used by camera_pose so a camera with invalid
/// authored values is never selected as the fallback.
fn usable_game_camera(camera: &GameCamera, two_d: bool) -> bool {
    valid_projection(camera) && (!two_d || camera.orthographic)
}

fn valid_projection(camera: &GameCamera) -> bool {
    camera.fov_degrees.is_finite()
        && (1.0..179.0).contains(&camera.fov_degrees)
        && camera.near.is_finite()
        && camera.far.is_finite()
        && camera.near > 0.0
        && camera.far > camera.near
        && camera.far <= 100_000.0
        && camera.ortho_scale.is_finite()
        && camera.ortho_scale > 0.0
}
fn vehicle_issue(
    scene: &SceneGraph,
    id: raf_core::scene::SceneNodeId,
    node: &raf_core::scene::SceneNode,
    config: &raf_core::scene::joint::VehicleConfig,
) -> Option<VehicleIssue> {
    let body = &node.rigid_body;
    if !body.mass.is_finite() || body.mass <= 0.0 {
        return Some(VehicleIssue::InvalidMass);
    }
    if !body.enabled
        || body.body_type != raf_core::scene::RigidBodyType::Dynamic
        || body.is_character
    {
        return Some(VehicleIssue::NotDynamic);
    }
    if config.validate().is_err() {
        return Some(VehicleIssue::InvalidConfig);
    }
    let matrix = scene.world_matrix(id);
    let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
    if !scale.is_finite() || !rotation.is_finite() || !translation.is_finite() {
        return Some(VehicleIssue::InvalidTransform);
    }
    None
}

impl Drop for RuntimeWorld {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn game_ui_rhai_nodes_and_events_operate_on_isolated_instances() {
        let fixture = Fixture::new(
            r#"
fn on_start() {
    ui_text(ui_element("main","status"),"Ready");
    ui_clone("main","copy"); ui_show("copy",false);
}
fn on_event(name,value) {
    if name=="menu.accept" {ui_text(ui_element("main","status"),"Accepted");}
}
"#,
        );
        let mut scene = SceneGraph::new();
        let controller = scene.add_root("Controller");
        scene
            .get_mut(controller)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let mut world = fixture.world(scene);
        let mut document = raf_ui::UiDocument::blank("HUD");
        for id in ["status", "node_status"] {
            document
                .add_node("root", raf_ui::UiNode::new(id, raf_ui::UiNodeKind::Label))
                .unwrap();
        }
        world.game_ui_mut().mount_document(&document).unwrap();
        let mut graph = raf_nodes::NodeGraph::new("HUD");
        let start = graph_node(&mut graph, "on-start", &[]);
        let text = graph_node(
            &mut graph,
            "ui-text",
            &[
                ("ui_instance", "main"),
                ("ui_node", "node_status"),
                ("ui_text", "Nodes ready"),
            ],
        );
        graph_link(&mut graph, start, "Out", text, "In");
        world.attach_graph(&graph).unwrap();
        world.start();
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        assert_eq!(
            world.game_ui().instances()["main"]
                .document
                .find_node("status")
                .unwrap()
                .text_value
                .as_deref(),
            Some("Ready")
        );
        assert_eq!(
            world.game_ui().instances()["main"]
                .document
                .find_node("node_status")
                .unwrap()
                .text_value
                .as_deref(),
            Some("Nodes ready")
        );
        assert!(!world.game_ui().instances()["copy"].mount.visible);
        world
            .emit_ui_event("menu.accept", raf_script::ScriptValue::None)
            .unwrap();
        world.advance(0.05, &InputSnapshot::default());
        assert_eq!(
            world.game_ui().instances()["main"]
                .document
                .find_node("status")
                .unwrap()
                .text_value
                .as_deref(),
            Some("Accepted")
        );
        assert_eq!(document.find_node("status").unwrap().text_value, None);
        world.stop();
    }
    #[test]
    fn runtime_services_fixed_input_rhai_nodes_and_queries_share_the_host_api() {
        let fixture = Fixture::new(
            r#"
let total_motion=0.0; let total_axis=0.0; let clicks=0;
fn on_start() {
    let me=owner();
    let hit=raycast([0,0,0],[0,0,-1],10.0,me,"solid",false);
    me.set_property("hit_distance",hit.distance);
    let found=overlap_aabb([-1,-1,-6],[1,1,-4],me,"solid",false);
    me.set_property("overlaps",found.len);
    progress_set("score",7);
}
fn on_update(dt) {
    total_motion+=mouse_relative()[0];
    total_axis+=input_axis("look");
    if was_mouse_just_pressed(0) { clicks+=1; }
    let me=owner(); me.set_property("motion",total_motion); me.set_property("clicks",clicks);
    me.set_property("axis",total_axis);
}
"#,
        );
        let mut scene = SceneGraph::new();
        let controller = scene.add_root("Controller");
        scene
            .get_mut(controller)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let target = scene.add_root("Target");
        let node = scene.get_mut(target).unwrap();
        node.position = Vec3::new(0.0, 0.0, -5.0);
        node.tags.push("solid".into());
        node.collider.collider_type = raf_core::scene::ColliderType::Aabb;
        node.collider.aabb = raf_core::scene::Aabb {
            min: -Vec3::splat(0.5),
            max: Vec3::splat(0.5),
        };
        let mut world = fixture.world(scene);
        world
            .settings
            .runtime
            .input_axes
            .push(raf_core::runtime_config::RuntimeInputAxis {
                name: "look".into(),
                negative: "".into(),
                positive: "relative_x".into(),
                scale: 0.5,
            });
        let mut graph = raf_nodes::NodeGraph::new("Services");
        let start = graph_node(&mut graph, "on-update", &[]);
        let motion = graph_node(&mut graph, "pointer-motion", &[]);
        let store = graph_node(
            &mut graph,
            "progress-set",
            &[("progress_key", "node_delta")],
        );
        graph_link(&mut graph, start, "Out", store, "In");
        graph_link(&mut graph, motion, "Value", store, "Value");
        world.attach_graph(&graph).unwrap();
        world.start();
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        let input = InputSnapshot {
            mouse_relative: [10.0, 0.0],
            mouse_pressed: vec![0],
            ..Default::default()
        };
        assert!(!world.advance(0.001, &input));
        world.advance(0.08, &InputSnapshot::default());
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        let node = world.scene.get(controller).unwrap();
        assert_eq!(
            node.get_variable("motion"),
            Some(&VariableValue::Number(10.0))
        );
        assert_eq!(
            node.get_variable("clicks"),
            Some(&VariableValue::Number(1.0))
        );
        assert_eq!(node.get_variable("axis"), Some(&VariableValue::Number(5.0)));
        assert_eq!(
            node.get_variable("hit_distance"),
            Some(&VariableValue::Number(4.5))
        );
        assert_eq!(
            node.get_variable("overlaps"),
            Some(&VariableValue::Number(1.0))
        );
        assert_eq!(
            world
                .services()
                .progress
                .get("node_delta", raf_script::ScriptValue::None),
            raf_script::ScriptValue::Float(0.0)
        );
        assert_eq!(
            world
                .services()
                .progress
                .get("score", raf_script::ScriptValue::None),
            raf_script::ScriptValue::Int(7)
        );
        assert!(!world.advance(
            0.001,
            &InputSnapshot {
                mouse_relative: [3.0, 0.0],
                mouse_pressed: vec![0],
                ..Default::default()
            }
        ));
        let mut blocked = InputSnapshot::default();
        blocked.suppress_pointer();
        world.advance(0.02, &blocked);
        assert_eq!(
            world.scene.get(controller).unwrap().get_variable("motion"),
            Some(&VariableValue::Number(10.0))
        );
        for &(slug, _, _) in raf_nodes::scene_nodes::SCENE_NODES {
            if raf_nodes::service_nodes::create(slug).is_some() {
                let mut graph = raf_nodes::NodeGraph::new("Catalog");
                graph.add_node(raf_nodes::catalog::create(slug).unwrap());
                assert!(
                    raf_nodes::runtime_compiler::to_rhai(&graph).is_ok(),
                    "{slug}"
                );
            }
        }
    }
    #[test]
    fn lighting_clock_respects_pause_step_and_does_not_invent_a_camera() {
        let fixture = Fixture::new("");
        let mut scene = SceneGraph::new();
        let mut env = scene.environment().clone();
        env.mode = raf_core::environment::EnvironmentMode::Scene;
        env.sun.control = raf_core::environment::SunControl::Clock;
        env.clock.running = true;
        scene.set_environment(env.clone());
        let source = scene.clone();
        let mut world = fixture.world(scene);
        world.start();
        assert!(world.has_active_simulation());
        assert!(world.camera_pose().is_none());
        world.control(RuntimeControl::Pause);
        world.advance(1.0, &InputSnapshot::default());
        assert_eq!(world.scene.environment().clone(), env);
        world.control(RuntimeControl::Step);
        assert_ne!(world.scene.environment().clone(), env);
        assert_eq!(source.environment().clone(), env);
        assert_eq!(world.scene.geometry_revision(), source.geometry_revision());
    }
    #[test]
    fn presentation_quality_applies_local_script_overrides_and_changes_revision() {
        let fixture = Fixture::new(
            r#"
            fn on_start() {
                set_quality("viewport_resolution", "efficient");
                set_quality("texture_quality", "efficient");
            }
            "#,
        );
        let mut scene = SceneGraph::new();
        let controller = scene.add_root("Controller");
        scene
            .get_mut(controller)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let mut world = fixture.world(scene);
        let base_quality = RuntimeQuality::from_settings(world.project_settings());
        assert_eq!(world.presentation_quality(), base_quality);
        let base_revision = world.presentation_revision();
        world.start();
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        let quality = world.presentation_quality();
        assert_eq!(
            quality.viewport_resolution,
            raf_core::project::ViewportResolutionMode::Efficient
        );
        assert_eq!(
            quality.texture_quality,
            raf_core::project::TextureQualityMode::Efficient
        );
        assert_eq!(
            quality.geometry_detail,
            raf_core::project::GeometryDetailMode::Adaptive
        );
        assert_ne!(world.presentation_revision(), base_revision);
        assert_eq!(
            base_quality.viewport_resolution,
            raf_core::project::ViewportResolutionMode::Adaptive
        );
        world.stop();
    }
    use raf_core::scene::{Primitive, VariableValue};
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new(source: &str) -> Self {
            let root = std::env::temp_dir().join(format!("raf-runtime-test-{}", Uuid::new_v4()));
            std::fs::create_dir_all(root.join("scripts")).unwrap();
            std::fs::write(root.join("scripts/main.rhai"), source).unwrap();
            Self(root)
        }
        fn world(&self, scene: SceneGraph) -> RuntimeWorld {
            self.world_with_preferences(
                scene,
                RuntimePreferences {
                    hot_reload: false,
                    script_budget_ms: 100,
                    ..Default::default()
                },
            )
        }
        fn world_with_preferences(
            &self,
            scene: SceneGraph,
            preferences: RuntimePreferences,
        ) -> RuntimeWorld {
            let settings = ProjectSettings {
                enable_physics: false,
                enable_audio: false,
                ..Default::default()
            };
            RuntimeWorld::prepare(
                Uuid::new_v4(),
                scene,
                &self.0,
                settings,
                preferences,
                Arc::new(AtomicBool::new(false)),
                |_| {},
            )
            .unwrap_or_else(|errors| panic!("{errors:?}"))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn navigation_ticks_once_per_fixed_step_and_is_deterministic() {
        let fixture = Fixture::new("");
        let run = || {
            let mut world = fixture.world(SceneGraph::new());
            world.start();
            {
                let mut navigation = world.navigation_mut();
                let mut geometry = raf_navigation::NavSourceGeometry::new();
                geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
                navigation
                    .bake(
                        &geometry,
                        raf_script::navigation_api::NavBakeSettings {
                            cell_size: 0.5,
                            tile_size: 4.0,
                        },
                    )
                    .unwrap();
                navigation
                    .spawn_crowd_agent(
                        raf_navigation::NavProfileId(0),
                        Vec3::new(-6.0, 0.0, -6.0),
                        Some(Vec3::new(6.0, 0.0, 6.0)),
                    )
                    .unwrap();
            }
            world.advance_fixed(120, &InputSnapshot::default());
            let snapshot = world.navigation_snapshot();
            let agents = world.navigation().crowd().snapshot();
            (snapshot, agents)
        };
        let first = run();
        let second = run();
        assert_eq!(first, second);
        assert_eq!(first.0.tick, 120);
        assert_eq!(first.0.crowd.agents, 1);
    }

    #[test]
    fn empty_world_does_not_invent_camera_or_character_and_step_is_one_tick() {
        let fixture = Fixture::new("");
        let mut world = fixture.world(SceneGraph::new());
        world.start();
        assert!(world.camera_pose().is_none());
        assert!(world.scene.is_empty());
        world.control(RuntimeControl::Pause);
        assert!(!world.advance(1.0, &InputSnapshot::default()));
        world.control(RuntimeControl::Step);
        assert_eq!(world.status().fixed_ticks, 1);
        assert_eq!(world.status().phase, RuntimePhase::Paused);
        world.control(RuntimeControl::Resume);
        world.advance(1.0, &InputSnapshot::default());
        assert_eq!(world.status().fixed_ticks, 5);
        world.stop();
        world.stop();
        assert_eq!(world.status().phase, RuntimePhase::Stopped);
    }
    #[test]
    fn input_edges_survive_display_frames_and_authoring_is_isolated() {
        let fixture = Fixture::new(
            r#"
let presses = 0;
fn on_update(dt) {
    if was_key_just_pressed("space") { presses += 1; }
    let me = self_node(); me.set_property("presses", presses);
}
fn on_destroy() { let me = self_node(); me.set_property("cleaned", true); }
"#,
        );
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("Controller", Primitive::Empty);
        scene
            .get_mut(id)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let mut world = fixture.world(scene.clone());
        world.start();
        let input = InputSnapshot {
            keys_pressed: vec!["space".into()],
            ..Default::default()
        };
        assert!(!world.advance(0.001, &input));
        assert!(world.advance(0.02, &InputSnapshot::default()));
        assert_eq!(
            world.scene.get(id).unwrap().get_variable("presses"),
            Some(&VariableValue::Number(1.0))
        );
        world.advance(0.08, &InputSnapshot::default());
        assert_eq!(
            world.scene.get(id).unwrap().get_variable("presses"),
            Some(&VariableValue::Number(1.0))
        );
        assert!(scene.get(id).unwrap().get_variable("presses").is_none());
        world.stop();
        assert_eq!(
            world.scene.get(id).unwrap().get_variable("cleaned"),
            Some(&VariableValue::Bool(true))
        );
    }
    #[test]
    fn error_pause_aborts_remaining_hooks_and_camera_fallback_is_local() {
        let fixture = Fixture::new(
            r#"
fn on_update(dt) { throw "stop tick"; }
fn on_fixed_update(dt) { let me = self_node(); me.set_property("should_not_run", true); }
"#,
        );
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("Camera", Primitive::Empty);
        let node = scene.get_mut(id).unwrap();
        node.game_camera = Some(Default::default());
        node.scripts.push("scripts/main.rhai".into());
        let uuid = node.uuid;
        let mut world = fixture.world(scene);
        // The authored camera is resolved during preparation, without a
        // player/character choice or an editor camera.
        assert_eq!(world.active_camera_uuid(), Some(uuid));
        assert!(world.camera_pose().is_some());
        world.start();
        world.advance(0.02, &InputSnapshot::default());
        assert_eq!(world.status().phase, RuntimePhase::Paused);
        assert!(world
            .scene
            .get(id)
            .unwrap()
            .get_variable("should_not_run")
            .is_none());
        world.scene.remove_node(id);
        assert!(world.camera_pose().is_none());
    }
    #[test]
    fn headless_script_budget_diagnostic_contains_source_hook_limit_and_cause() {
        let fixture = Fixture::new("fn on_update(dt) { loop {} }");
        let mut scene = SceneGraph::new();
        let controller = scene.add_root_with_primitive("Controller", Primitive::Empty);
        scene
            .get_mut(controller)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let mut world = fixture.world_with_preferences(
            scene,
            RuntimePreferences {
                hot_reload: false,
                script_budget_ms: 1,
                script_operation_limit: 1_000_000,
                ..Default::default()
            },
        );
        world.start();
        world.advance_fixed(1, &InputSnapshot::default());

        let diagnostic = world
            .drain_diagnostic_events()
            .into_iter()
            .find(|entry| entry.code == "runtime.script.error")
            .expect("script budget failure should be reported");
        assert_eq!(diagnostic.source, "scripts/main.rhai");
        assert!(diagnostic.message.contains("owner 0 / on_update"));
        assert!(diagnostic.message.contains("limit: 1 ms"));
        assert!(diagnostic.message.contains("wall-time budget"));
        let headless_line = format!(
            "{:?}: {}: {}",
            diagnostic.severity, diagnostic.source, diagnostic.message
        );
        assert!(headless_line.contains("scripts/main.rhai"));
        assert!(headless_line.contains("owner 0 / on_update"));
        assert!(headless_line.contains("limit: 1 ms"));
    }
    #[test]
    fn scripted_camera_switch_follow_and_stop_leave_authoring_untouched() {
        let fixture = Fixture::new(include_str!(
            "../../../examples/runtime/camera_controller.rhai"
        ));
        let mut scene = SceneGraph::new();
        let root = scene.add_root("World");
        let camera = scene.add_child(root, "Camera");
        let other = scene.add_child(root, "Overview");
        scene.get_mut(camera).unwrap().game_camera = Some(Default::default());
        scene.get_mut(other).unwrap().game_camera = Some(Default::default());
        let target = scene.add_child_with_primitive(root, "Player", Primitive::Cube);
        let controller = scene.add_root("Controller");
        scene
            .get_mut(controller)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let camera_uuid = scene.get(camera).unwrap().uuid;
        let alternate_uuid = scene.get(other).unwrap().uuid;
        let target_uuid = scene.get(target).unwrap().uuid;
        {
            let node = scene.get_mut(controller).unwrap();
            node.set_variable("camera", VariableValue::Entity(Some(camera_uuid)));
            node.set_variable("alternate", VariableValue::Entity(Some(alternate_uuid)));
            node.set_variable("target", VariableValue::Entity(Some(target_uuid)));
        }
        let original = scene.clone();
        let mut world = fixture.world(scene);
        let mut independent = fixture.world(original.clone());
        world.start();
        assert!(
            world.status().camera_ready,
            "{:?}",
            world.drain_diagnostics()
        );
        // Each world resolves its own fallback; the script activation of the
        // first world does not leak into the independent runtime.
        let independent_camera = independent.active_camera_uuid();
        assert!(independent_camera.is_some());
        assert!(independent.camera_pose().is_some());
        world.advance(
            0.02,
            &InputSnapshot {
                keys_held: vec!["w".into()],
                ..Default::default()
            },
        );
        assert!(world.scene.get(camera).unwrap().position.z > 0.0);
        assert!(world.presentation_camera_pose().is_some());
        world.advance(
            0.02,
            &InputSnapshot {
                keys_pressed: vec!["c".into()],
                ..Default::default()
            },
        );
        assert_eq!(
            world.active_camera_uuid(),
            Some(world.scene.get(other).unwrap().uuid)
        );
        assert_eq!(independent.active_camera_uuid(), independent_camera);
        world.scene.remove_node(target);
        world.advance(0.02, &InputSnapshot::default());
        assert_eq!(world.status().phase, RuntimePhase::Running);
        world.stop();
        independent.stop();
        assert!(original.get(camera).unwrap().game_camera.is_some());
        assert_eq!(original.get(target).unwrap().position, Vec3::ZERO);
    }
    #[test]
    fn camera_late_hook_observes_physics_and_free_camera_rotates() {
        let fixture=Fixture::new("fn on_start(){let c=entity(\"Camera\"); c.add_camera(); activate_camera(c);} fn on_late_update(dt){let c=get_active_camera(); let t=entity(\"Body\"); c.follow(t,[0.0,2.0,8.0],[0.0,0.0,0.0],0.0,dt);}");
        let mut scene = SceneGraph::new();
        let body = scene.add_root("Body");
        let camera = scene.add_root("Camera");
        scene
            .get_mut(camera)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let b = &mut scene.get_mut(body).unwrap().rigid_body;
        b.enabled = true;
        b.body_type = raf_core::scene::RigidBodyType::Dynamic;
        b.use_gravity = false;
        b.damping = 0.0;
        b.velocity = Vec3::X * 6.0;
        let mut world = fixture.world(scene);
        world.settings.enable_physics = true;
        world.physics = PhysicsWorld::prepare(&world.scene).unwrap();
        world.start();
        world.advance(0.02, &InputSnapshot::default());
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        assert!((world.scene.get(camera).unwrap().position.x - 0.1).abs() < 1e-5);
        let fixture = Fixture::new(include_str!("../../../examples/runtime/free_camera.rhai"));
        let mut scene = SceneGraph::new();
        let camera = scene.add_root_with_primitive("Camera", Primitive::Cube);
        scene
            .get_mut(camera)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let mut world = fixture.world(scene);
        world.start();
        world.advance(
            0.02,
            &InputSnapshot {
                keys_held: vec!["left".into(), "w".into()],
                ..Default::default()
            },
        );
        assert!(world.scene.get(camera).unwrap().rotation.y > 0.0);
        assert!(world.scene.get(camera).unwrap().position.z < 0.0);
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
    }
    fn graph_node(
        graph: &mut raf_nodes::NodeGraph,
        slug: &str,
        props: &[(&str, &str)],
    ) -> raf_nodes::NodeId {
        let mut node = raf_nodes::catalog::create(slug).unwrap();
        for (key, value) in props {
            node.properties
                .iter_mut()
                .find(|p| p.key == *key)
                .unwrap()
                .value = (*value).into();
        }
        graph.add_node(node)
    }
    fn graph_link(
        graph: &mut raf_nodes::NodeGraph,
        a: raf_nodes::NodeId,
        out: &str,
        b: raf_nodes::NodeId,
        input: &str,
    ) {
        let output = graph
            .node(a)
            .unwrap()
            .pins
            .iter()
            .find(|p| p.name == out)
            .unwrap()
            .id;
        let input = graph
            .node(b)
            .unwrap()
            .pins
            .iter()
            .find(|p| p.name == input)
            .unwrap()
            .id;
        graph.try_connect(a, output, b, input).unwrap();
    }
    #[test]
    fn nodes_snapshot_uses_shared_camera_hierarchy_api_and_safe_missing_follow() {
        let fixture = Fixture::new("");
        let mut scene = SceneGraph::new();
        let root = scene.add_root("World");
        let camera = scene.add_root_with_primitive("Camera", Primitive::Cube);
        let mut graph = raf_nodes::NodeGraph::new("Camera");
        let start = graph_node(&mut graph, "on-start", &[]);
        let get = graph_node(&mut graph, "get-entity", &[("reference", "Camera")]);
        let add = graph_node(&mut graph, "add-camera", &[]);
        let lens = graph_node(
            &mut graph,
            "set-camera-fov",
            &[("entity", "Camera"), ("fov_degrees", "75")],
        );
        let activate = graph_node(&mut graph, "activate-camera", &[("entity", "Camera")]);
        let parent = graph_node(
            &mut graph,
            "set-parent",
            &[("entity", "Camera"), ("target", "World")],
        );
        let late = graph_node(&mut graph, "on-late-update", &[]);
        let follow = graph_node(
            &mut graph,
            "follow-camera",
            &[("entity", "Camera"), ("target", "Missing")],
        );
        graph_link(&mut graph, start, "Out", add, "In");
        graph_link(&mut graph, get, "Result", add, "Entity");
        graph_link(&mut graph, add, "Out", lens, "In");
        graph_link(&mut graph, lens, "Out", activate, "In");
        graph_link(&mut graph, activate, "Out", parent, "In");
        graph_link(&mut graph, late, "Out", follow, "In");
        let encoded = ron::to_string(&graph).unwrap();
        let restored = ron::from_str(&encoded).unwrap();
        let mut world = fixture.world(scene.clone());
        world.attach_graph(&restored).unwrap();
        world.start();
        world.advance(0.02, &InputSnapshot::default());
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        assert_eq!(world.scene.get(camera).unwrap().parent, Some(root));
        assert_eq!(world.camera_pose().unwrap().projection.fov_degrees, 75.0);
        assert!(scene.get(camera).unwrap().game_camera.is_none());
        assert_eq!(world.status().script_instances, 1);
    }
    #[test]
    fn nodes_loops_delay_and_invalid_hardware_have_real_bounded_behavior() {
        let fixture = Fixture::new("");
        let mut graph = raf_nodes::NodeGraph::new("Flow");
        let start = graph_node(&mut graph, "on-start", &[]);
        let loop_node = graph_node(&mut graph, "for-loop", &[("end", "3")]);
        let print = graph_node(&mut graph, "print", &[("message", "body")]);
        let delay = graph_node(&mut graph, "delay", &[("seconds", "0.03")]);
        let after = graph_node(&mut graph, "print", &[("message", "after")]);
        graph_link(&mut graph, start, "Out", loop_node, "In");
        graph_link(&mut graph, loop_node, "Loop Body", print, "In");
        graph_link(&mut graph, loop_node, "Completed", delay, "In");
        graph_link(&mut graph, delay, "Out", after, "In");
        let mut world = fixture.world(SceneGraph::new());
        world.attach_graph(&graph).unwrap();
        world.start();
        let logs = world.drain_diagnostic_events();
        assert_eq!(
            logs.iter()
                .filter(|event| event.message.ends_with("body"))
                .count(),
            3,
            "{logs:?}"
        );
        world.advance(0.04, &InputSnapshot::default());
        let logs = world.drain_diagnostic_events();
        assert_eq!(
            logs.iter()
                .filter(|event| event.message.ends_with("after"))
                .count(),
            1,
            "{logs:?}"
        );
        assert_eq!(world.status().phase, RuntimePhase::Running, "{logs:?}");
        let mut unsupported = raf_nodes::NodeGraph::new("Hardware");
        graph_node(&mut unsupported, "serial-read", &[]);
        assert!(raf_nodes::runtime_compiler::to_rhai(&unsupported).is_err());
        let mut bounded = raf_nodes::NodeGraph::new("Unbounded");
        let start = graph_node(&mut bounded, "on-start", &[]);
        let while_node = graph_node(&mut bounded, "while-loop", &[("condition", "true")]);
        graph_link(&mut bounded, start, "Out", while_node, "In");
        let mut world = fixture.world(SceneGraph::new());
        world.attach_graph(&bounded).unwrap();
        world.start();
        assert_eq!(world.status().phase, RuntimePhase::Paused);
        assert!(world.status().last_error.is_some());
    }
    #[test]
    fn physics_rhai_and_nodes_use_shared_api_events_before_late_update() {
        let fixture = Fixture::new(
            r#"
let enters=0; let stays=0;
fn on_start() {
    let me=self_node(); me.configure_body("dynamic",false,false,2.0,0.0);
    me.set_aabb_collider([-0.5,-0.5,-0.5],[0.5,0.5,0.5]);
    me.set_velocity([0.0,0.0,0.0]); me.apply_impulse([4.0,0.0,0.0]);
    me.set_property("speed",me.get_velocity()[0]);
    let rejected=false;
    try { me.configure_body("dynamic",false,false,0.0,0.0); } catch(e) { rejected=true; }
    if !rejected { throw "accepted invalid mass"; }
}
fn on_trigger_enter(other) { enters+=1; }
fn on_trigger_stay(other) { stays+=1; }
fn on_trigger_exit(other) { let me=self_node(); me.set_property("deleted_other",!is_valid(other)); }
fn on_late_update(dt) { let me=self_node(); me.set_property("enters",enters); me.set_property("stays",stays); }
"#,
        );
        let mut scene = SceneGraph::new();
        let mover = scene.add_root("Mover");
        scene
            .get_mut(mover)
            .unwrap()
            .scripts
            .push("scripts/main.rhai".into());
        let zone = scene.add_root("Zone");
        let original = scene.clone();
        let mut graph = raf_nodes::NodeGraph::new("Physics");
        let start = graph_node(&mut graph, "on-start", &[]);
        let configure = graph_node(
            &mut graph,
            "configure-body",
            &[
                ("entity", "Zone"),
                ("body_type", "static"),
                ("gravity", "false"),
                ("trigger", "true"),
            ],
        );
        let shape = graph_node(&mut graph, "set-aabb-collider", &[("entity", "Zone")]);
        let event = graph_node(&mut graph, "on-trigger-enter", &[("entity", "Mover")]);
        let set = graph_node(&mut graph, "set-velocity", &[("velocity", "9,0,0")]);
        graph_link(&mut graph, start, "Out", configure, "In");
        graph_link(&mut graph, configure, "Out", shape, "In");
        graph_link(&mut graph, event, "Out", set, "In");
        graph_link(&mut graph, event, "Other", set, "Entity");
        let mut world = fixture.world(scene);
        world.settings.enable_physics = true;
        world.attach_graph(&graph).unwrap();
        world.start();
        world.advance(0.02, &InputSnapshot::default());
        assert_eq!(
            world.status().phase,
            RuntimePhase::Running,
            "{:?}",
            world.status().last_error
        );
        assert_eq!(
            world.scene.get(mover).unwrap().get_variable("speed"),
            Some(&VariableValue::Number(2.0))
        );
        assert_eq!(world.scene.get(mover).unwrap().rigid_body.mass, 2.0);
        assert_eq!(
            world.scene.get(mover).unwrap().get_variable("enters"),
            Some(&VariableValue::Number(1.0))
        );
        assert_eq!(world.scene.get(zone).unwrap().rigid_body.velocity.x, 9.0);
        world.control(RuntimeControl::Pause);
        world.control(RuntimeControl::Step);
        assert_eq!(
            world.scene.get(mover).unwrap().get_variable("stays"),
            Some(&VariableValue::Number(1.0))
        );
        world.scene.remove_node(zone);
        world.control(RuntimeControl::Step);
        assert_eq!(
            world
                .scene
                .get(mover)
                .unwrap()
                .get_variable("deleted_other"),
            Some(&VariableValue::Bool(true))
        );
        world.stop();
        assert_eq!(original.get(mover).unwrap().position, Vec3::ZERO);
        assert!(!original.get(mover).unwrap().rigid_body.enabled);
        assert!(original.is_valid_node(zone));
    }

    /// Terrain page workers finish on wall-clock time, so streaming counters
    /// are observably different between two identical runs. The fixed-tick
    /// contract covers the authored terrain and chunk projection, not worker
    /// scheduling; normalize the transient counters before comparing.
    fn deterministic_terrain_snapshot(mut snapshot: TerrainSetSnapshot) -> TerrainSetSnapshot {
        for node in &mut snapshot.nodes {
            node.resident_pages = 0;
            node.in_flight = 0;
            node.builds_last_update = 0;
            node.bytes = 0;
            node.disk_hits = 0;
            node.disk_misses = 0;
            node.worker_queue = 0;
            node.stats = Default::default();
        }
        snapshot
    }

    #[test]
    fn terrain_fixed_ticks_update_once_and_are_deterministic() {
        use raf_core::terrain::{TerrainAssetRef, TerrainComponent};
        let fixture = Fixture::new("");
        let manifest = raf_assets::terrain::TerrainManifest {
            seed: 0xABCD_1234_5678_0001,
            size_m: 128.0,
            chunk_size_m: 64.0,
            height_resolution_m: 1.0,
            height_scale_m: 6.0,
            base_height_m: 0.0,
            collision: true,
            ..raf_assets::terrain::TerrainManifest::default()
        };
        let path = fixture.0.join("assets").join("terrain/test.rterrain");
        manifest.save_json(&path).unwrap();
        let build_scene = || {
            let mut scene = SceneGraph::new();
            let id = scene.add_root("Terrain");
            let node = scene.get_mut(id).unwrap();
            node.terrain = Some(TerrainComponent {
                asset: TerrainAssetRef::new("terrain/test.rterrain"),
                view_distance_m: 96.0,
                collision: true,
                ..TerrainComponent::default()
            });
            node.uuid = Uuid::from_u128(0x1234_5678_9abc_def0_0000_0000_0000_0001);
            scene
        };
        let run = || {
            let mut world = fixture.world(build_scene());
            world.start();
            world.advance_fixed(6, &InputSnapshot::default());
            let snapshot = world.terrain_snapshot();
            world.stop();
            snapshot
        };
        let first = run();
        let second = run();
        assert_eq!(
            deterministic_terrain_snapshot(first.clone()),
            deterministic_terrain_snapshot(second)
        );
        assert_eq!(first.update, 6);
        assert_eq!(first.nodes.len(), 1);
        assert!(
            first.nodes[0].builds_last_update <= crate::terrain::TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE
        );
        assert!(first.nodes[0].critical_pages > 0);
    }

    #[test]
    fn terrain_runtime_world_is_send() {
        fn require_send<T: Send>() {}
        require_send::<RuntimeWorld>();
    }
}

mod starter;
pub use starter::{InteractionMode, InteractionPrompt};
