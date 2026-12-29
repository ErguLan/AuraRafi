//! Per-attachment Rhai lifecycle. This module has no window or editor dependency.
use crate::backends::{
    rhai_backend::{self, CompiledRhai},
    ExecutionResult, ScriptLogLevel,
};
use crate::host_api::{
    AudioCommand, AudioCommandQueue, InputSnapshot, ScriptContext, ScriptEventQueue, TimeInfo,
};
use crate::navigation_api::NavigationHost;
use raf_core::scene::{SceneGraph, SceneNodeId};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);
const REPORT_LIMIT: usize = 256;

mod contacts;
mod schedule;

#[derive(Debug, Clone)]
pub struct ScriptRuntimeOptions {
    /// True for the runtime manifest's exact root; false retains legacy assets-root callers.
    pub root_is_project: bool,
    pub max_operations: u64,
    /// Aggregate wall-clock budget for one lifecycle pass, not per attachment.
    pub max_time_ms: u64,
    pub max_entities: usize,
    pub max_instances: usize,
    pub max_source_bytes: usize,
    pub allow_rhai: bool,
    pub allow_wasm: bool,
    pub allow_nodes: bool,
    pub cancellation: Arc<AtomicBool>,
}
impl Default for ScriptRuntimeOptions {
    fn default() -> Self {
        Self {
            root_is_project: false,
            max_operations: 100_000,
            max_time_ms: 10,
            max_entities: 10_000,
            max_instances: 1024,
            max_source_bytes: 256 * 1024,
            allow_rhai: true,
            allow_wasm: false,
            allow_nodes: false,
            cancellation: Arc::new(AtomicBool::new(false)),
        }
    }
}
/// Script output with the path and lifecycle hook that produced it.
///
/// `script_file` is the authored attachment path, not a resolved absolute
/// path, so the console can display a stable project-relative source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRuntimeLog {
    pub level: ScriptLogLevel,
    pub script_file: String,
    pub owner: String,
    pub hook: String,
    pub message: String,
}

/// One measured hook call for profiling. Paths are project-relative script
/// keys; timings are wall-clock durations of the host call.
#[derive(Debug, Clone)]
pub struct ScriptTiming {
    pub path: String,
    pub hook: String,
    pub owner: SceneNodeId,
    pub success: bool,
    pub duration_ms: f64,
}
/// Cumulative per-script/hook profile since the runtime started.
#[derive(Debug, Clone)]
pub struct ScriptProfileEntry {
    pub path: String,
    pub hook: String,
    pub calls: u64,
    pub total_ms: f64,
    pub max_ms: f64,
}
#[derive(Debug, Clone, Default)]
pub struct ScriptRuntimeReport {
    /// Legacy formatted lines. New consumers read `log_entries`.
    pub logs: Vec<String>,
    /// Per-call hook timings (bounded). */
    pub timings: Vec<ScriptTiming>,
    /// Structured, severity-aware script output.
    pub log_entries: Vec<ScriptRuntimeLog>,
    pub errors: Vec<String>,
    pub loaded_scripts: usize,
    pub skipped_scripts: usize,
    pub compiled_files: usize,
}
impl ScriptRuntimeReport {
    fn push_execution(
        &mut self,
        path: &str,
        owner: SceneNodeId,
        hook: &str,
        result: ExecutionResult,
    ) -> bool {
        let mut scratch = None;
        self.push_execution_dedup(path, owner, hook, result, &mut scratch)
    }
    /// Runtime errors and timeouts are recoverable: the binding keeps running
    /// on later ticks. Repeated identical errors are reported once until the
    /// binding succeeds again, so a per-tick failure cannot flood the console.
    fn push_execution_dedup(
        &mut self,
        path: &str,
        owner: SceneNodeId,
        hook: &str,
        result: ExecutionResult,
        last_error: &mut Option<String>,
    ) -> bool {
        let success = result.success;
        let first_error = if success { None } else { result.errors.first().cloned() };
        let owner_label = if owner.0 == usize::MAX {
            "session graph".to_string()
        } else {
            format!("owner {}", owner.0)
        };
        for log in result.logs {
            if self.logs.len() < REPORT_LIMIT {
                self.logs
                    .push(format!("{path} [{owner_label} / {hook}]: {}", log.message));
                self.log_entries.push(ScriptRuntimeLog {
                    level: log.level,
                    script_file: path.to_string(),
                    owner: owner_label.clone(),
                    hook: hook.to_string(),
                    message: log.message,
                });
            }
        }
        // Dedup state is keyed by hook: scripts without on_fixed_update or
        // on_late_update still succeed for those no-op hooks and must not clear
        // a persistent on_update failure every tick.
        let key = first_error
            .as_ref()
            .map(|error| format!("{hook}\u{1f}{error}"));
        let repeated = key.is_some() && *last_error == key;
        if !repeated {
            for error in result.errors {
                self.error(path, format!("{owner_label} / {hook}: {error}"));
            }
        }
        if success {
            let prefix = format!("{hook}\u{1f}");
            if last_error
                .as_deref()
                .is_some_and(|value| value.starts_with(&prefix))
            {
                *last_error = None;
            }
        } else if key.is_some() {
            *last_error = key;
        }
        success
    }
    fn error(&mut self, path: &str, reason: impl Into<String>) {
        if self.errors.len() < REPORT_LIMIT {
            self.errors.push(format!("{path}: {}", reason.into()));
        }
    }
    fn merge(&mut self, other: Self) {
        self.loaded_scripts += other.loaded_scripts;
        self.skipped_scripts += other.skipped_scripts;
        self.compiled_files += other.compiled_files;
        self.logs.extend(
            other
                .logs
                .into_iter()
                .take(REPORT_LIMIT.saturating_sub(self.logs.len())),
        );
        self.log_entries.extend(
            other
                .log_entries
                .into_iter()
                .take(REPORT_LIMIT.saturating_sub(self.log_entries.len())),
        );
        self.errors.extend(
            other
                .errors
                .into_iter()
                .take(REPORT_LIMIT.saturating_sub(self.errors.len())),
        );
        self.timings.extend(
            other
                .timings
                .into_iter()
                .take(REPORT_LIMIT.saturating_sub(self.timings.len())),
        );
    }
}
#[derive(Debug, Clone)]
pub struct ScriptLoadProgress {
    pub completed: usize,
    pub total: usize,
    pub path: String,
    pub reused_compilation: bool,
}
struct RhaiScriptBinding {
    global: bool,
    path: String,
    file: PathBuf,
    owner: SceneNodeId,
    identity: Uuid,
    compiled: Arc<CompiledRhai>,
    scope: rhai::Scope<'static>,
    started: bool,
    disabled: bool,
    destroyed: bool,
    schedule: schedule::UpdateSchedule,
    /// Last reported runtime failure; cleared on the next successful hook.
    last_error: Option<String>,
}
pub struct RhaiScriptRuntime {
    pub view: crate::view::RuntimeViewState,
    engine: rhai::Engine,
    bindings: Vec<RhaiScriptBinding>,
    audio: AudioCommandQueue,
    events: ScriptEventQueue,
    elapsed: f32,
    instance_id: u64,
    options: ScriptRuntimeOptions,
    started: bool,
    stopped: bool,
    timestamps: HashMap<PathBuf, Option<SystemTime>>,
    tick_deadline: Option<Instant>,
    project_root: Option<PathBuf>,
    /// Optional host navigation shared by every hook invocation.
    navigation: Option<Arc<dyn NavigationHost + Send + Sync>>,
    /// Cumulative per-(path, hook) wall-clock profile.
    profile: std::collections::BTreeMap<(String, String), (u64, f64, f64)>,
}
impl RhaiScriptRuntime {
    pub fn load_from_scene(
        scene: &SceneGraph,
        root: Option<&Path>,
        options: ScriptRuntimeOptions,
    ) -> (Self, ScriptRuntimeReport) {
        Self::load_with_progress(scene, root, options, |_| {})
    }
    pub fn load_with_progress(
        scene: &SceneGraph,
        root: Option<&Path>,
        options: ScriptRuntimeOptions,
        mut progress: impl FnMut(ScriptLoadProgress),
    ) -> (Self, ScriptRuntimeReport) {
        let root = root.map(|base| {
            if !options.root_is_project
                && base.file_name().and_then(|s| s.to_str()) == Some("assets")
            {
                base.parent().unwrap_or(base)
            } else {
                base
            }
        });
        let mut runtime = Self {
            view: crate::view::RuntimeViewState::default(),
            engine: rhai_backend::create_engine_with_budget(
                options.max_operations,
                options.max_time_ms,
            ),
            bindings: Vec::new(),
            audio: AudioCommandQueue::default(),
            elapsed: 0.0,
            events: ScriptEventQueue::default(),
            instance_id: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            options,
            started: false,
            stopped: false,
            timestamps: HashMap::new(),
            tick_deadline: None,
            project_root: root.map(Path::to_path_buf),
            navigation: None,
            profile: std::collections::BTreeMap::new(),
        };
        runtime.view.project_root = runtime.project_root.clone();
        let mut report = ScriptRuntimeReport::default();
        let mut cache: HashMap<PathBuf, Result<Arc<CompiledRhai>, String>> = HashMap::new();
        let total = scene
            .iter()
            .filter(|(id, _)| scene.is_valid_node(*id))
            .map(|(_, n)| n.scripts.len())
            .sum();
        let mut completed = 0;
        let mut source_bytes = 0usize;
        'owners: for (owner, node) in scene.iter().filter(|(id, _)| scene.is_valid_node(*id)) {
            let mut attached = HashSet::new();
            for path in &node.scripts {
                if runtime.options.cancellation.load(Ordering::Relaxed) {
                    report.error(path, "compilation cancelled");
                    break 'owners;
                }
                completed += 1;
                if runtime.bindings.len() >= runtime.options.max_instances {
                    report.error(path, "script attachment limit exceeded");
                    break 'owners;
                }
                let extension = Path::new(path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if extension != "rhai" || !runtime.options.allow_rhai {
                    report.skipped_scripts += 1;
                    report.error(
                        path,
                        if extension == "rhai" {
                            "Rhai is disabled"
                        } else if extension == "wasm" && !runtime.options.allow_wasm {
                            "WASM is disabled; its permission does not install or register an executor"
                        } else if extension == "wasm" {
                            "WASM adapter contracts exist, but no executor is connected to local Play; installing a compiler alone is insufficient"
                        } else if matches!(extension.as_str(), "cpp" | "cc" | "cxx" | "rs") {
                            "compiled-language source is not directly executable; a future toolchain must produce WASM and an executor must be connected to local Play"
                        } else {
                            "only Rhai attachments are executable; session Nodes use the graph compiler, native attachments are unsupported"
                        },
                    );
                    progress(ScriptLoadProgress {
                        completed,
                        total,
                        path: path.clone(),
                        reused_compilation: false,
                    });
                    continue;
                }
                let file = match resolve_script_path(root, path) {
                    Ok(file) => file,
                    Err(error) => {
                        report.error(path, error);
                        continue;
                    }
                };
                if !attached.insert(file.clone()) {
                    continue;
                }
                let reused = cache.contains_key(&file);
                let compiled = cache.entry(file.clone()).or_insert_with(|| {
                    let source = read_source(&file, runtime.options.max_source_bytes)?;
                    source_bytes = source_bytes.saturating_add(source.len());
                    if source_bytes > 16 * 1024 * 1024 {
                        return Err("aggregate script source budget exceeded".into());
                    }
                    report.compiled_files += 1;
                    rhai_backend::compile_source(&runtime.engine, path, &source)
                        .map(Arc::new)
                        .map_err(|e| e.to_string())
                });
                match compiled {
                    Ok(compiled) => {
                        runtime.bindings.push(RhaiScriptBinding {
                            global: false,
                            path: path.clone(),
                            file: file.clone(),
                            owner,
                            identity: node.uuid,
                            compiled: compiled.clone(),
                            scope: rhai::Scope::new(),
                            started: false,
                            disabled: false,
                            destroyed: false,
                            schedule: schedule::UpdateSchedule::default(),
                            last_error: None,
                        });
                        runtime.timestamps.insert(file.clone(), modified(&file));
                        report.loaded_scripts += 1;
                    }
                    Err(error) => report.error(path, error.clone()),
                }
                progress(ScriptLoadProgress {
                    completed,
                    total,
                    path: path.clone(),
                    reused_compilation: reused,
                });
            }
        }
        (runtime, report)
    }
    pub fn script_count(&self) -> usize {
        self.bindings.len()
    }
    /// Attaches the runtime navigation host shared with every script hook.
    pub fn set_navigation_host(&mut self, host: Option<Arc<dyn NavigationHost + Send + Sync>>) {
        self.navigation = host;
    }
    pub fn navigation_host(&self) -> Option<&Arc<dyn NavigationHost + Send + Sync>> {
        self.navigation.as_ref()
    }
    /// A session graph has no implicit entity owner; it shares the Rhai sandbox.
    pub fn attach_graph(&mut self, graph: &raf_nodes::NodeGraph) -> ScriptRuntimeReport {
        let mut report = ScriptRuntimeReport::default();
        if !self.options.allow_nodes || graph.nodes.is_empty() {
            return report;
        }
        let result = raf_nodes::runtime_compiler::to_rhai(graph).and_then(|source| {
            rhai_backend::compile_source(&self.engine, "session:nodes", &source)
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(compiled) => {
                if self.bindings.len() >= self.options.max_instances {
                    report.error("session:nodes", "Script attachment limit exceeded");
                    return report;
                }
                self.bindings.push(RhaiScriptBinding {
                    global: true,
                    path: "session:nodes".into(),
                    file: PathBuf::new(),
                    owner: SceneNodeId(usize::MAX),
                    identity: Uuid::nil(),
                    compiled: Arc::new(compiled),
                    scope: rhai::Scope::new(),
                    started: false,
                    disabled: false,
                    destroyed: false,
                    schedule: schedule::UpdateSchedule::default(),
                            last_error: None,
                });
                report.loaded_scripts = 1;
                report.compiled_files = 1;
            }
            Err(error) => report.error("session:nodes", error),
        }
        report
    }
    pub fn active_script_count(&self) -> usize {
        self.bindings
            .iter()
            .filter(|b| b.started && !b.disabled && !b.destroyed)
            .count()
    }
    pub fn call_start(&mut self, scene: &mut SceneGraph) -> ScriptRuntimeReport {
        if self.started || self.stopped {
            return ScriptRuntimeReport::default();
        }
        self.started = true;
        self.run(scene, &InputSnapshot::default(), "on_start", 0.0)
    }
    pub fn update(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        input: &InputSnapshot,
    ) -> ScriptRuntimeReport {
        if !self.started || self.stopped {
            return ScriptRuntimeReport::default();
        }
        if !dt.is_finite() || dt < 0.0 {
            let mut report = ScriptRuntimeReport::default();
            report.error("runtime", "delta time must be finite and nonnegative");
            return report;
        }
        self.elapsed += dt;
        self.tick_deadline =
            Some(Instant::now() + Duration::from_millis(self.options.max_time_ms.clamp(1, 1000)));
        self.run(scene, input, "on_update", dt)
    }
    pub fn fixed_update(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        input: &InputSnapshot,
    ) -> ScriptRuntimeReport {
        if !self.started || self.stopped || !dt.is_finite() || dt <= 0.0 {
            return ScriptRuntimeReport::default();
        }
        let mut report = self.run(scene, input, "on_fixed_update", dt);
        report.merge(self.dispatch_events(scene, input, dt));
        report
    }
    pub fn late_update(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        input: &InputSnapshot,
    ) -> ScriptRuntimeReport {
        if !self.started || self.stopped || !dt.is_finite() || dt <= 0.0 {
            return ScriptRuntimeReport::default();
        }
        let report = self.run(scene, input, "on_late_update", dt);
        self.tick_deadline = None;
        report
    }
    pub fn call_destroy(&mut self, scene: &mut SceneGraph) -> ScriptRuntimeReport {
        if self.stopped {
            return ScriptRuntimeReport::default();
        }
        // Cancellation must not prevent bounded cleanup hooks.
        let mut report = self.run(scene, &InputSnapshot::default(), "on_destroy", 0.0);
        self.stopped = true;
        self.events.events.clear();
        report.logs.push("Script runtime stopped".into());
        report.log_entries.push(ScriptRuntimeLog {
            level: ScriptLogLevel::Info,
            script_file: "runtime".into(),
            owner: "scripts".into(),
            hook: "on_stop".into(),
            message: "Script runtime stopped".into(),
        });
        report
    }
    pub fn drain_audio(&mut self) -> Vec<AudioCommand> {
        self.audio.drain()
    }

    /// Cumulative profile of every hook executed since start.
    pub fn profile_snapshot(&self) -> Vec<ScriptProfileEntry> {
        self.profile
            .iter()
            .map(|((path, hook), (calls, total, max))| ScriptProfileEntry {
                path: path.clone(),
                hook: hook.clone(),
                calls: *calls,
                total_ms: *total,
                max_ms: *max,
            })
            .collect()
    }
    fn record_timing(
        &mut self,
        report: &mut ScriptRuntimeReport,
        path: &str,
        hook: &str,
        owner: SceneNodeId,
        success: bool,
        elapsed: Duration,
    ) {
        let ms = elapsed.as_secs_f64() * 1000.0;
        if report.timings.len() < 256 {
            report.timings.push(ScriptTiming {
                path: path.to_string(),
                hook: hook.to_string(),
                owner,
                success,
                duration_ms: ms,
            });
        }
        let entry = self
            .profile
            .entry((path.to_string(), hook.to_string()))
            .or_insert((0, 0.0, 0.0));
        entry.0 = entry.0.saturating_add(1);
        entry.1 += ms;
        if ms > entry.2 {
            entry.2 = ms;
        }
    }
    /// Moves due timers into the event queue. Timers keep running even when a
    /// script fails; they are capped by the queue budget.
    fn release_due_timers(&mut self) {
        if self.events.timers.is_empty() {
            return;
        }
        let now = f64::from(self.elapsed);
        let mut pending = Vec::new();
        let timers = std::mem::take(&mut self.events.timers);
        for timer in timers {
            if timer.at_seconds <= now && self.events.events.len() < 256 {
                self.events.events.push(crate::host_api::ScriptEvent {
                    name: timer.name,
                    target: None,
                    value: timer.value,
                });
            } else {
                pending.push(timer);
            }
        }
        self.events.timers = pending;
    }
    fn run(
        &mut self,
        scene: &mut SceneGraph,
        input: &InputSnapshot,
        hook: &str,
        dt: f32,
    ) -> ScriptRuntimeReport {
        let mut report = ScriptRuntimeReport::default();
        let mut timings: Vec<(String, String, SceneNodeId, bool, Duration)> = Vec::new();
        let cleanup = hook == "on_destroy";
        let indices: Vec<usize> = if cleanup {
            (0..self.bindings.len()).rev().collect()
        } else {
            (0..self.bindings.len()).collect()
        };
        for index in indices {
            let binding = &mut self.bindings[index];
            if binding.destroyed || (binding.disabled && !cleanup) {
                continue;
            }
            if !binding.global
                && (!scene.is_valid_node(binding.owner)
                    || scene.get(binding.owner).map(|n| n.uuid) != Some(binding.identity))
            {
                binding.disabled = true;
                binding.destroyed = true;
                continue;
            }
            if cleanup && !binding.started {
                binding.destroyed = true;
                continue;
            }
            let dt = if hook == "on_update" && binding.compiled.has_on_update {
                match binding.schedule.due(&binding.scope, dt) {
                    Ok(Some(dt)) => dt,
                    Ok(None) => continue,
                    Err(error) => {
                        report.error(&binding.path, error);
                        binding.disabled = true;
                        continue;
                    }
                }
            } else {
                dt
            };
            // Per-attachment budget: one heavy script must not starve the rest.
            let deadline =
                Instant::now() + Duration::from_millis(self.options.max_time_ms.clamp(1, 1000));
            let mut ctx = ScriptContext {
                view: &mut self.view,
                scene,
                input,
                audio: &mut self.audio,
                events: &mut self.events,
                time: TimeInfo {
                    elapsed: self.elapsed,
                    delta_time: dt,
                },
                instance_id: self.instance_id,
                owner: (!binding.global).then_some(binding.owner),
                behavior_source: (!binding.global).then_some(binding.path.as_str()),
                entity_limit: self.options.max_entities,
                cancellation: if cleanup {
                    None
                } else {
                    Some(&self.options.cancellation)
                },
                deadline: Some(deadline),
                navigation: self.navigation.clone(),
            };
            if hook == "on_start" && !binding.started {
                let started = Instant::now();
                let initialized = rhai_backend::initialize_scope(
                    &self.engine,
                    &binding.compiled,
                    &mut ctx,
                    &mut binding.scope,
                );
                let init_ok = report.push_execution_dedup(
                    &binding.path,
                    binding.owner,
                    "initialization",
                    initialized,
                    &mut binding.last_error,
                );
                let path = binding.path.clone();
                let owner = binding.owner;
                binding.started = true;
                timings.push((path, "initialization".to_string(), owner, init_ok, started.elapsed()));
                if !init_ok {
                    // A failed initializer must not freeze the rest of the world:
                    // keep the binding alive so later hooks can still run.
                    continue;
                }
            }
            let hook_started = Instant::now();
            let result = rhai_backend::call_hook(
                &self.engine,
                &binding.compiled,
                &mut ctx,
                &mut binding.scope,
                hook,
                dt,
            );
            let path = binding.path.clone();
            let owner = binding.owner;
            let ok = report.push_execution_dedup(&path, owner, hook, result, &mut binding.last_error);
            timings.push((path, hook.to_string(), owner, ok, hook_started.elapsed()));
            if cleanup {
                binding.destroyed = true;
            }
        }
        for (path, hook_name, owner, ok, elapsed) in timings {
            self.record_timing(&mut report, &path, &hook_name, owner, ok, elapsed);
        }
        report
    }
    pub fn emit_event(
        &mut self,
        name: &str,
        value: crate::value::ScriptValue,
    ) -> Result<(), String> {
        if self.events.events.len() >= 256 || name.is_empty() || name.len() > 128 {
            return Err("runtime event queue limit exceeded".into());
        }
        value
            .validate_event_payload()
            .map_err(|error| error.to_string())?;
        self.events.events.push(crate::host_api::ScriptEvent {
            name: name.into(),
            value,
            target: None,
        });
        Ok(())
    }
    fn dispatch_events(
        &mut self,
        scene: &mut SceneGraph,
        input: &InputSnapshot,
        dt: f32,
    ) -> ScriptRuntimeReport {
        self.release_due_timers();
        let events = std::mem::take(&mut self.events.events);
        let mut report = ScriptRuntimeReport::default();
        let mut timings: Vec<(String, String, SceneNodeId, bool, Duration)> = Vec::new();
        for event in events {
            for binding in &mut self.bindings {
                if !binding.compiled.has_on_event
                    || !binding.started
                    || binding.disabled
                    || binding.destroyed
                    || (!binding.global
                        && (!scene.is_valid_node(binding.owner)
                            || scene.get(binding.owner).map(|n| n.uuid) != Some(binding.identity)))
                {
                    continue;
                }
                match schedule::accepts_event(&binding.scope, &event.name) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        report.error(&binding.path, error);
                        binding.disabled = true;
                        continue;
                    }
                }
                let deadline =
                    Instant::now() + Duration::from_millis(self.options.max_time_ms.clamp(1, 1000));
                let mut ctx = ScriptContext {
                    view: &mut self.view,
                    scene,
                    input,
                    audio: &mut self.audio,
                    events: &mut self.events,
                    time: TimeInfo {
                        elapsed: self.elapsed,
                        delta_time: dt,
                    },
                    instance_id: self.instance_id,
                    owner: (!binding.global).then_some(binding.owner),
                    behavior_source: (!binding.global).then_some(binding.path.as_str()),
                    entity_limit: self.options.max_entities,
                    cancellation: Some(&self.options.cancellation),
                    deadline: Some(deadline),
                    navigation: self.navigation.clone(),
                };
                if event
                    .target
                    .is_some_and(|target| target.resolve(&ctx).ok() != Some(binding.owner))
                {
                    continue;
                }
                let hook_started = Instant::now();
                let result = rhai_backend::call_event(
                    &self.engine,
                    &binding.compiled,
                    &mut ctx,
                    &mut binding.scope,
                    &event.name,
                    event.value.clone(),
                );
                let path = binding.path.clone();
                let owner = binding.owner;
                let ok = report.push_execution_dedup(
                    &path,
                    owner,
                    "on_event",
                    result,
                    &mut binding.last_error,
                );
                timings.push((path, "on_event".to_string(), owner, ok, hook_started.elapsed()));
            }
        }
        for (path, hook_name, owner, ok, elapsed) in timings {
            self.record_timing(&mut report, &path, &hook_name, owner, ok, elapsed);
        }
        report
    }

    /// Called explicitly at a safe frame boundary, at most once a second by the host.
    /// Failed compilations keep the previous AST and persistent state.
    pub fn reload_changed(&mut self) -> ScriptRuntimeReport {
        let mut report = ScriptRuntimeReport::default();
        if self.stopped {
            return report;
        }
        let files: Vec<PathBuf> = self.timestamps.keys().cloned().collect();
        for file in files {
            let stamp = modified(&file);
            if self.timestamps.get(&file) == Some(&stamp) {
                continue;
            }
            self.timestamps.insert(file.clone(), stamp);
            let compiled =
                resolve_script_path(self.project_root.as_deref(), &file.to_string_lossy())
                    .and_then(|canonical| read_source(&canonical, self.options.max_source_bytes))
                    .and_then(|source| {
                        rhai_backend::compile_source(&self.engine, &file.to_string_lossy(), &source)
                            .map_err(|e| e.to_string())
                    });
            match compiled {
                Ok(compiled) => {
                    let compiled = Arc::new(compiled);
                    for binding in &mut self.bindings {
                        if binding.file == file && binding.started && !binding.destroyed {
                            binding.compiled = compiled.clone();
                            binding.disabled = false;
                        }
                    }
                    report.compiled_files += 1;
                    if report.logs.len() < REPORT_LIMIT {
                        let message = format!(
                            "Reloaded {} (persistent scope preserved; top-level initialization not rerun)",
                            file.display()
                        );
                        report.logs.push(message.clone());
                        report.log_entries.push(ScriptRuntimeLog {
                            level: ScriptLogLevel::Info,
                            script_file: file.to_string_lossy().into_owned(),
                            owner: "scripts".into(),
                            hook: "reload".into(),
                            message,
                        });
                    }
                }
                Err(error) => report.error(
                    &file.to_string_lossy(),
                    format!("reload rejected; previous code kept: {error}"),
                ),
            }
        }
        report
    }
}
fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}
fn read_source(path: &Path, limit: usize) -> Result<String, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut source = String::new();
    file.take(limit.min(256 * 1024) as u64 + 1)
        .read_to_string(&mut source)
        .map_err(|e| e.to_string())?;
    if source.len() > limit.min(256 * 1024) {
        return Err("script source size limit exceeded".into());
    }
    Ok(source)
}
pub fn resolve_script_path(base: Option<&Path>, script_path: &str) -> Result<PathBuf, String> {
    let base = base.ok_or("project root is required")?;
    let root = base
        .canonicalize()
        .map_err(|e| format!("project root unavailable: {e}"))?;
    let path = Path::new(script_path);
    let candidates = if path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        vec![root.join(path), root.join("assets").join(path)]
    };
    for candidate in candidates {
        if let Ok(canonical) = candidate.canonicalize() {
            if !canonical.starts_with(&root) {
                return Err("script path escapes the project root".into());
            }
            if canonical.is_file() {
                return Ok(canonical);
            }
        }
    }
    Err("script file not found inside project".into())
}
/// Static validation uses exactly the same confinement and compiler as Play.
pub fn validate_rhai_file(root: Option<&Path>, path: &str) -> Result<CompiledRhai, String> {
    let root = root.map(|base| {
        if base.file_name().and_then(|s| s.to_str()) == Some("assets") {
            base.parent().unwrap_or(base)
        } else {
            base
        }
    });
    let file = resolve_script_path(root, path)?;
    let source = read_source(&file, 256 * 1024)?;
    rhai_backend::compile_source(&rhai_backend::create_engine(100_000), path, &source)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::Primitive;
    struct ProjectFixture(PathBuf);
    #[test]
    fn owner_and_scoped_parameters_keep_uuid_references_and_do_not_retarget_deleted_entities() {
        use raf_core::scene::{SceneVariable, VariableValue};
        let fixture = ProjectFixture::new(
            r#"
            fn on_start() { owner().set_property("speed_seen", parameter("speed", 1.0)); }
            fn on_update(dt) {
                let target = entity_parameter("target");
                owner().set_property("target_valid", is_valid(target));
                if is_valid(target) { target.move_by(parameter("speed", 1.0) * dt, 0.0, 0.0); }
            }
        "#,
        );
        let mut scene = fixture.scene();
        let owners = scene.roots().to_vec();
        let mut targets = Vec::new();
        for (index, owner) in owners.iter().enumerate() {
            let target = scene.add_child(*owner, "Target");
            let uuid = scene.get(target).unwrap().uuid;
            let node = scene.get_mut(*owner).unwrap();
            node.set_variable("speed", VariableValue::Number(0.5));
            node.behavior_parameters.insert(
                "scripts/test.rhai".into(),
                vec![
                    SceneVariable {
                        name: "speed".into(),
                        value: VariableValue::Number((index + 1) as f32 * 2.0),
                    },
                    SceneVariable {
                        name: "target".into(),
                        value: VariableValue::Entity(Some(uuid)),
                    },
                ],
            );
            targets.push(target);
        }
        scene.get_mut(targets[0]).unwrap().name = "Renamed".into();
        let (mut runtime, report) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions::default(),
        );
        assert_eq!(report.compiled_files, 1);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(runtime.call_start(&mut scene).errors.is_empty());
        assert!(runtime
            .update(&mut scene, 0.5, &InputSnapshot::default())
            .errors
            .is_empty());
        assert_eq!(scene.get(targets[0]).unwrap().position.x, 1.0);
        assert_eq!(scene.get(targets[1]).unwrap().position.x, 2.0);
        scene.remove_node(targets[0]);
        let replacement = scene.add_child(owners[0], "Renamed");
        assert!(runtime
            .update(&mut scene, 0.5, &InputSnapshot::default())
            .errors
            .is_empty());
        assert_eq!(scene.get(replacement).unwrap().position.x, 0.0);
        assert_eq!(
            scene.get(owners[0]).unwrap().get_variable("target_valid"),
            Some(&VariableValue::Bool(false))
        );
        assert_eq!(scene.get(targets[1]).unwrap().position.x, 4.0);
        let references =
            crate::reference_analysis::analyze_rhai("entity_parameter(\"target\"); owner();");
        assert!(references.contains(&crate::reference_analysis::SceneReference::Owner));
        let lookup = crate::references::SceneLookup::new(&scene);
        let reference = references
            .iter()
            .find(|r| matches!(r, crate::reference_analysis::SceneReference::Parameter(_)))
            .unwrap();
        assert_eq!(
            reference.resolve_with_source(&lookup, owners[1], Some("scripts/test.rhai")),
            Some(targets[1])
        );
        assert_eq!(
            reference.resolve_with_source(&lookup, owners[0], Some("scripts/test.rhai")),
            None
        );
    }
    #[test]
    fn behavior_optional_signal_examples_execute_without_injected_entities() {
        let fixture = ProjectFixture::new(include_str!(
            "../../../examples/runtime/signal_emitter.rhai"
        ));
        fs::write(
            fixture.0.join("scripts/receiver.rhai"),
            include_str!("../../../examples/runtime/signal_receiver.rhai"),
        )
        .unwrap();
        let mut scene = SceneGraph::new();
        let emitter = scene.add_root("Emitter");
        let receiver = scene.add_root("Lamp");
        let receiver_uuid = scene.get(receiver).unwrap().uuid;
        scene.get_mut(emitter).unwrap().set_variable(
            "receiver",
            raf_core::scene::VariableValue::Entity(Some(receiver_uuid)),
        );
        scene
            .get_mut(emitter)
            .unwrap()
            .scripts
            .push("scripts/test.rhai".into());
        scene
            .get_mut(receiver)
            .unwrap()
            .scripts
            .push("scripts/receiver.rhai".into());
        let (mut runtime, loaded) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions::default(),
        );
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let started = runtime.call_start(&mut scene);
        assert!(started.errors.is_empty(), "{:?}", started.errors);
        let report = runtime.update(&mut scene, 0.25, &InputSnapshot::default());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let report = runtime.fixed_update(&mut scene, 0.016, &InputSnapshot::default());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            scene.get(receiver).unwrap().get_variable("signal"),
            Some(&raf_core::scene::VariableValue::Number(1.0))
        );
        assert_eq!(scene.len(), 2);
    }
    #[test]
    fn behavior_references_parameters_schedule_capabilities_and_structured_events() {
        let fixture = ProjectFixture::new(
            r#"
            let owner = script.parent;
            let behavior = #{ update_interval: 0.1, enabled: true, events: ["power.changed"] };
            let energy = parameter("energy", 2.0);
            let receiver = game["B"];
            fn on_start() {
                owner.set_capability("powered", true);
                owner.set_property("updates", 0.0);
                owner.set_property("received", 0.0);
                let child = owner.child("Marker");
                if is_valid(child) { child.set_property("bound", true); }
            }
            fn on_update(dt) {
                owner.set_property("updates", owner.get_property("updates") + 1.0);
                owner.set_property("elapsed_dt", dt);
                let matches = query_nearby("powered", [0.0,0.0,0.0], 100.0, 16);
                owner.set_property("matches", matches.len());
                send_event(receiver, "power.changed", #{ amount: energy, origin: node_uuid(owner), details: [true, #{mode:"local"}] });
            }
            fn on_event(name, payload) {
                owner.set_property("received", owner.get_property("received") + payload.amount);
            }
        "#,
        );
        let mut scene = fixture.scene();
        let owners = scene.roots().to_vec();
        for id in &owners {
            scene.add_child(*id, "Marker");
        }
        scene
            .get_mut(owners[0])
            .unwrap()
            .set_variable("energy", raf_core::scene::VariableValue::Number(3.0));
        let original = scene.clone();
        let (mut runtime, loaded) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions::default(),
        );
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert!(runtime.call_start(&mut scene).errors.is_empty());
        for _ in 0..4 {
            let report = runtime.update(&mut scene, 0.025, &InputSnapshot::default());
            assert!(report.errors.is_empty(), "{:?}", report.errors);
        }
        runtime
            .emit_event("unsubscribed", crate::ScriptValue::None)
            .unwrap();
        let report = runtime.fixed_update(&mut scene, 0.016, &InputSnapshot::default());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        for owner in &owners {
            assert_eq!(
                scene.get(*owner).unwrap().get_variable("updates"),
                Some(&raf_core::scene::VariableValue::Number(1.0))
            );
            assert_eq!(
                scene.get(*owner).unwrap().get_variable("matches"),
                Some(&raf_core::scene::VariableValue::Number(2.0))
            );
            assert!(original
                .get(*owner)
                .unwrap()
                .get_variable("updates")
                .is_none());
        }
        assert_eq!(
            scene.get(owners[1]).unwrap().get_variable("received"),
            Some(&raf_core::scene::VariableValue::Number(5.0))
        );
        assert_eq!(
            scene.get(owners[0]).unwrap().get_variable("received"),
            Some(&raf_core::scene::VariableValue::Number(0.0))
        );
        assert!(runtime
            .emit_event("unsafe", crate::ScriptValue::Handle(0))
            .is_err());
        assert!(runtime.call_destroy(&mut scene).errors.is_empty());
        assert!(runtime
            .update(&mut scene, 1.0, &InputSnapshot::default())
            .errors
            .is_empty());
    }
    #[test]
    fn exact_project_root_named_assets_cannot_escape_to_parent() {
        let fixture = ProjectFixture::new("fn on_update(dt) {}");
        let assets = fixture.0.join("assets");
        fs::create_dir(&assets).unwrap();
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("A", Primitive::Empty);
        scene
            .get_mut(id)
            .unwrap()
            .scripts
            .push("../scripts/test.rhai".into());
        let (runtime, report) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&assets),
            ScriptRuntimeOptions {
                root_is_project: true,
                ..Default::default()
            },
        );
        assert_eq!(runtime.script_count(), 0);
        assert!(report.errors.iter().any(|error| error.contains("escapes")));
    }
    impl ProjectFixture {
        fn new(source: &str) -> Self {
            let root = std::env::temp_dir().join(format!("raf-script-tests-{}", Uuid::new_v4()));
            fs::create_dir_all(root.join("scripts")).unwrap();
            fs::write(root.join("scripts/test.rhai"), source).unwrap();
            Self(root)
        }
        fn scene(&self) -> SceneGraph {
            let mut scene = SceneGraph::new();
            for name in ["A", "B"] {
                let id = scene.add_root_with_primitive(name, Primitive::Cube);
                scene
                    .get_mut(id)
                    .unwrap()
                    .scripts
                    .push("scripts/test.rhai".into());
            }
            scene
        }
    }
    impl Drop for ProjectFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn attachments_share_compilation_but_not_state_or_owner() {
        let fixture = ProjectFixture::new(
            r#"
let count = 0;
fn on_start() { let me = self_node(); me.set_property("started", true); }
fn on_update(dt) {
    count += 1;
    let me = self_node(); me.set_property("count", count); me.move_by(dt, 0.0, 0.0);
}
fn on_destroy() { let me = self_node(); me.set_property("destroyed", true); }
"#,
        );
        let source = fixture.scene();
        let mut scene = source.clone();
        let (mut runtime, loaded) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions::default(),
        );
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert_eq!(loaded.loaded_scripts, 2);
        assert_eq!(loaded.compiled_files, 1);
        assert!(runtime.call_start(&mut scene).errors.is_empty());
        assert!(runtime
            .update(&mut scene, 0.25, &InputSnapshot::default())
            .errors
            .is_empty());
        assert!(runtime
            .update(&mut scene, 0.25, &InputSnapshot::default())
            .errors
            .is_empty());
        for (id, node) in scene.iter() {
            assert_eq!(node.position.x, 0.5);
            assert_eq!(
                node.get_variable("count"),
                Some(&raf_core::scene::VariableValue::Number(2.0))
            );
            assert_eq!(source.get(id).unwrap().position.x, 0.0);
        }
        assert!(runtime.call_destroy(&mut scene).errors.is_empty());
        assert!(runtime.call_destroy(&mut scene).logs.is_empty());
        assert!(runtime
            .update(&mut scene, 1.0, &InputSnapshot::default())
            .logs
            .is_empty());
    }
    #[test]
    fn missing_reference_never_mutates_first_entity_and_disables_once() {
        let fixture = ProjectFixture::new(
            r#"fn on_update(dt) { let h = get_node("missing"); h.move_by(1.0, 0.0, 0.0); }"#,
        );
        let mut scene = fixture.scene();
        let (mut runtime, _) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions::default(),
        );
        runtime.call_start(&mut scene);
        assert_eq!(
            runtime
                .update(&mut scene, 0.1, &InputSnapshot::default())
                .errors
                .len(),
            2
        );
        assert!(runtime
            .update(&mut scene, 0.1, &InputSnapshot::default())
            .errors
            .is_empty());
        assert!(scene.iter().all(|(_, n)| n.position.x == 0.0));
    }
    #[test]
    fn infinite_script_is_bounded_and_cancel_prevents_loading() {
        let fixture = ProjectFixture::new("fn on_update(dt) { loop {} }");
        let mut scene = fixture.scene();
        let options = ScriptRuntimeOptions {
            max_operations: 1000,
            max_time_ms: 100,
            ..ScriptRuntimeOptions::default()
        };
        let (mut runtime, _) =
            RhaiScriptRuntime::load_from_scene(&scene, Some(&fixture.0), options.clone());
        runtime.call_start(&mut scene);
        let report = runtime.update(&mut scene, 0.1, &InputSnapshot::default());
        let error = report
            .errors
            .first()
            .expect("operation limit should stop the hook");
        assert!(error.contains("scripts/test.rhai"), "{error}");
        assert!(error.contains("owner 0 / on_update"), "{error}");
        assert!(error.contains("limit: 1000 operations"), "{error}");
        options.cancellation.store(true, Ordering::Relaxed);
        let (cancelled, report) =
            RhaiScriptRuntime::load_from_scene(&scene, Some(&fixture.0), options);
        assert_eq!(cancelled.script_count(), 0);
        assert!(!report.errors.is_empty());
    }
    #[test]
    fn rejects_outside_project_paths_and_deleted_handles() {
        let fixture = ProjectFixture::new("fn on_update(dt) {}");
        assert!(resolve_script_path(Some(&fixture.0), "../Cargo.toml").is_err());
        let mut scene = fixture.scene();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        let input = InputSnapshot::default();
        let id = scene.roots()[0];
        let mut ctx = ScriptContext {
            view: &mut crate::view::RuntimeViewState::default(),
            scene: &mut scene,
            input: &input,
            audio: &mut audio,
            events: &mut events,
            time: TimeInfo::default(),
            instance_id: 1,
            owner: Some(id),
            behavior_source: None,
            entity_limit: 100,
            cancellation: None,
            deadline: None,
            navigation: None,
        };
        let handle = ctx.self_node().unwrap();
        ctx.instance_id = 2;
        assert!(!handle.is_valid(&ctx));
        ctx.instance_id = 1;
        ctx.scene.remove_node(id);
        assert!(!handle.is_valid(&ctx));
    }
    #[test]
    fn hot_reload_preserves_scope_and_rejects_invalid_code_without_replacing_it() {
        let fixture = ProjectFixture::new("let count = 0; fn on_update(dt) { count += 1; let me = self_node(); me.set_property(\"count\", count); }");
        let mut scene = fixture.scene();
        let (mut runtime, _) = RhaiScriptRuntime::load_from_scene(
            &scene,
            Some(&fixture.0),
            ScriptRuntimeOptions {
                max_time_ms: 100,
                ..Default::default()
            },
        );
        assert!(runtime.call_start(&mut scene).errors.is_empty());
        assert!(runtime
            .update(&mut scene, 0.1, &InputSnapshot::default())
            .errors
            .is_empty());
        let file = fixture.0.join("scripts/test.rhai").canonicalize().unwrap();
        fs::write(&file, "fn on_update(dt) { count += 10; let me = self_node(); me.set_property(\"count\", count); }").unwrap();
        runtime.timestamps.insert(file.clone(), None);
        assert!(runtime.reload_changed().errors.is_empty());
        assert!(runtime
            .update(&mut scene, 0.1, &InputSnapshot::default())
            .errors
            .is_empty());
        fs::write(&file, "fn on_update(").unwrap();
        runtime.timestamps.insert(file, None);
        assert!(!runtime.reload_changed().errors.is_empty());
        assert!(runtime
            .update(&mut scene, 0.1, &InputSnapshot::default())
            .errors
            .is_empty());
        assert!(scene.iter().all(|(_, node)| node.get_variable("count")
            == Some(&raf_core::scene::VariableValue::Number(21.0))));
    }
}
