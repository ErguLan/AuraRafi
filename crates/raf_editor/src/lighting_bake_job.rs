//! Bounded background worker for lighting bakes.
//!
//! The editor never traces lightmaps on the render thread. A single named
//! worker owns one running bake and one coalesced pending bake; the panel reads
//! atomics and a non-blocking receiver once per frame.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use raf_assets::lighting::{bake_scene, BakeControl, BakePhase};
use raf_core::scene::SceneGraph;

use crate::commands::lighting_bake::{summarize_report, LightingBakeRequest, LightingBakeSummary};

/// Stable status shown by the lighting bake panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightingBakeJobStatus {
    #[default]
    Idle,
    Running,
    Success,
    Error,
    Cancelled,
}

impl LightingBakeJobStatus {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Success => "success",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Coarse bake stage mirrored from the asset bake control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightingBakePhase {
    #[default]
    Idle,
    Queued,
    Collecting,
    BuildingBvh,
    Packing,
    Rasterizing,
    Encoding,
    Probing,
    Writing,
    Finalizing,
}

impl LightingBakePhase {
    const fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Queued => 1,
            Self::Collecting => 2,
            Self::BuildingBvh => 3,
            Self::Packing => 4,
            Self::Rasterizing => 5,
            Self::Encoding => 6,
            Self::Probing => 7,
            Self::Writing => 8,
            Self::Finalizing => 9,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Queued,
            2 => Self::Collecting,
            3 => Self::BuildingBvh,
            4 => Self::Packing,
            5 => Self::Rasterizing,
            6 => Self::Encoding,
            7 => Self::Probing,
            8 => Self::Writing,
            9 => Self::Finalizing,
            _ => Self::Idle,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Queued => "queued",
            Self::Collecting => "collecting",
            Self::BuildingBvh => "bvh",
            Self::Packing => "packing",
            Self::Rasterizing => "rasterizing",
            Self::Encoding => "encoding",
            Self::Probing => "probing",
            Self::Writing => "writing",
            Self::Finalizing => "finalizing",
        }
    }

    const fn from_bake_phase(phase: BakePhase) -> Self {
        match phase {
            BakePhase::Collecting => Self::Collecting,
            BakePhase::BuildingBvh => Self::BuildingBvh,
            BakePhase::Packing => Self::Packing,
            BakePhase::Rasterizing => Self::Rasterizing,
            BakePhase::Encoding => Self::Encoding,
            BakePhase::Probing => Self::Probing,
            BakePhase::Writing => Self::Writing,
        }
    }
}

/// Lock-free progress shared by the worker and panel.
#[derive(Debug, Default)]
pub struct LightingBakeProgress {
    phase: AtomicU8,
    completed: AtomicU64,
    total: AtomicU64,
    cancelled: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightingBakeProgressSnapshot {
    pub phase: LightingBakePhase,
    pub completed: u64,
    pub total: u64,
}

impl LightingBakeProgress {
    fn new() -> Self {
        Self::default()
    }

    fn set_phase(&self, phase: LightingBakePhase) {
        self.phase.store(phase.code(), Ordering::Release);
    }

    fn update(&self, phase: BakePhase, completed: u64, total: u64) {
        self.phase.store(
            LightingBakePhase::from_bake_phase(phase).code(),
            Ordering::Release,
        );
        self.completed.store(completed, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancelled)
    }

    fn snapshot(&self) -> LightingBakeProgressSnapshot {
        LightingBakeProgressSnapshot {
            phase: LightingBakePhase::from_code(self.phase.load(Ordering::Acquire)),
            completed: self.completed.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
        }
    }
}

/// Finished payload handed back to the editor thread.
pub struct LightingBakeJobFinished {
    pub outcome: Result<LightingBakeSummary, String>,
    pub elapsed_ms: u64,
    pub reference: String,
    pub scene: String,
}

/// Compact read-only job state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightingBakeJobSnapshot {
    pub status: LightingBakeJobStatus,
    pub phase: LightingBakePhase,
    pub progress: f32,
    pub completed: u64,
    pub total: u64,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

struct WorkerJob {
    request: LightingBakeRequest,
    scene: SceneGraph,
    progress: Arc<LightingBakeProgress>,
    sender: Sender<LightingBakeJobFinished>,
    started: Instant,
}

#[derive(Default)]
struct WorkerState {
    pending: Option<WorkerJob>,
    running: Option<Arc<LightingBakeProgress>>,
    stopped: bool,
}

/// One persistent worker for the lifetime of the lighting authoring owner.
pub struct LightingBakeWorker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    available: bool,
}

impl LightingBakeWorker {
    fn new() -> Self {
        let state = Arc::new((Mutex::new(WorkerState::default()), Condvar::new()));
        let worker = Arc::clone(&state);
        let available = std::thread::Builder::new()
            .name("raf-lighting-bake".into())
            .spawn(move || loop {
                let job = {
                    let (lock, wake) = &*worker;
                    let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
                    while state.pending.is_none() && !state.stopped {
                        state = wake.wait(state).unwrap_or_else(|error| error.into_inner());
                    }
                    if state.stopped {
                        break;
                    }
                    let job = state.pending.take().expect("pending lighting job");
                    state.running = Some(Arc::clone(&job.progress));
                    job
                };
                if !job.progress.is_cancelled() {
                    job.progress.set_phase(LightingBakePhase::Collecting);
                    if job.request.bakeset_path.is_file() && !job.request.overwrite {
                        let error = format!(
                            "Bakeset '{}' already exists; pass overwrite=true to replace it.",
                            job.request.reference
                        );
                        job.progress.set_phase(LightingBakePhase::Finalizing);
                        let elapsed_ms = job.started.elapsed().as_millis() as u64;
                        let _ = job.sender.send(LightingBakeJobFinished {
                            outcome: Err(error),
                            elapsed_ms,
                            reference: job.request.reference.clone(),
                            scene: job.request.config.scene_name.clone(),
                        });
                        worker
                            .0
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .running = None;
                        continue;
                    }
                    let progress = Arc::clone(&job.progress);
                    let cancel = job.progress.cancel_flag();
                    let control = BakeControl::with_cancel_flag(cancel).with_progress(
                        move |progress_update| {
                            progress.update(
                                progress_update.phase,
                                progress_update.completed,
                                progress_update.total,
                            );
                        },
                    );
                    let control = job.request.control(control);
                    let result = bake_scene(
                        &job.scene,
                        Some(job.request.assets_root.as_path()),
                        &job.request.assets_root,
                        &job.request.prefix,
                        &job.request.config,
                        &control,
                    )
                    .map_err(|error| format!("Lighting bake failed: {error}"))
                    .and_then(|report| {
                        summarize_report(&job.request.assets_root, &report)
                            .map_err(|error| format!("Lighting bake output is invalid: {error}"))
                    });
                    job.progress.set_phase(LightingBakePhase::Finalizing);
                    let elapsed_ms = job.started.elapsed().as_millis() as u64;
                    let _ = job.sender.send(LightingBakeJobFinished {
                        outcome: result,
                        elapsed_ms,
                        reference: job.request.reference.clone(),
                        scene: job.request.config.scene_name.clone(),
                    });
                }
                worker
                    .0
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .running = None;
            })
            .is_ok();
        Self { state, available }
    }

    fn submit(
        &self,
        request: LightingBakeRequest,
        scene: SceneGraph,
        progress: Arc<LightingBakeProgress>,
        sender: Sender<LightingBakeJobFinished>,
    ) -> bool {
        if !self.available {
            return false;
        }
        let mut state = self
            .state
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(running) = state.running.as_ref() {
            running.cancel();
        }
        if let Some(previous) = state.pending.replace(WorkerJob {
            request,
            scene,
            progress,
            sender,
            started: Instant::now(),
        }) {
            previous.progress.cancel();
        }
        self.state.1.notify_one();
        true
    }
}

impl Drop for LightingBakeWorker {
    fn drop(&mut self) {
        let mut state = self
            .state
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.stopped = true;
        if let Some(running) = state.running.take() {
            running.cancel();
        }
        if let Some(pending) = state.pending.take() {
            pending.progress.cancel();
        }
        self.state.1.notify_one();
    }
}

struct LightingBakeTask {
    receiver: Receiver<LightingBakeJobFinished>,
    progress: Arc<LightingBakeProgress>,
}

impl Drop for LightingBakeTask {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Editor-owned job slot. Submitting a newer bake cancels the previous one.
#[derive(Default)]
pub struct LightingBakeJobState {
    worker: Option<LightingBakeWorker>,
    task: Option<LightingBakeTask>,
    status: LightingBakeJobStatus,
    phase: LightingBakePhase,
    elapsed_ms: u64,
    last_error: Option<String>,
    started: Option<Instant>,
    reference: String,
    scene: String,
    last_progress: LightingBakeProgressSnapshot,
}

impl LightingBakeJobState {
    pub fn submit(
        &mut self,
        request: LightingBakeRequest,
        scene: SceneGraph,
    ) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(LightingBakeWorker::new());
        }
        let Some(worker) = self.worker.as_ref() else {
            return Err("lighting bake worker is unavailable".into());
        };
        if !worker.available {
            return Err("lighting bake worker could not start".into());
        }
        let progress = Arc::new(LightingBakeProgress::new());
        progress.set_phase(LightingBakePhase::Queued);
        let (sender, receiver) = mpsc::channel();
        self.reference = request.reference.clone();
        self.scene = request.config.scene_name.clone();
        if !worker.submit(request, scene, Arc::clone(&progress), sender) {
            return Err("lighting bake worker rejected the job".into());
        }
        if let Some(previous) = self.task.take() {
            previous.progress.cancel();
        }
        self.task = Some(LightingBakeTask { receiver, progress });
        self.status = LightingBakeJobStatus::Running;
        self.phase = LightingBakePhase::Queued;
        self.elapsed_ms = 0;
        self.last_error = None;
        self.started = Some(Instant::now());
        self.last_progress = LightingBakeProgressSnapshot::default();
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.status == LightingBakeJobStatus::Running
    }

    pub fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.progress.cancel();
        }
        if self.status == LightingBakeJobStatus::Running {
            self.status = LightingBakeJobStatus::Cancelled;
            self.phase = LightingBakePhase::Idle;
            self.elapsed_ms = self
                .started
                .take()
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0);
        }
    }

    /// Called once per frame. The first received result finalizes the job.
    pub fn poll(&mut self) -> Option<LightingBakeJobFinished> {
        let task = self.task.as_ref()?;
        let result = task.receiver.try_recv();
        match result {
            Ok(finished) => {
                let elapsed_ms = self.take_elapsed().max(finished.elapsed_ms);
                if let Some(task) = self.task.as_ref() {
                    self.last_progress = task.progress.snapshot();
                }
                self.task = None;
                self.phase = LightingBakePhase::Finalizing;
                self.status = if finished.outcome.is_ok() {
                    LightingBakeJobStatus::Success
                } else {
                    LightingBakeJobStatus::Error
                };
                if let Err(error) = &finished.outcome {
                    self.last_error = Some(error.clone());
                }
                let mut finished = finished;
                finished.elapsed_ms = elapsed_ms;
                Some(finished)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.task = None;
                self.phase = LightingBakePhase::Idle;
                self.status = LightingBakeJobStatus::Error;
                let error = "lighting bake worker stopped unexpectedly".to_string();
                self.last_error = Some(error.clone());
                Some(LightingBakeJobFinished {
                    outcome: Err(error),
                    elapsed_ms: self.take_elapsed(),
                    reference: self.reference.clone(),
                    scene: self.scene.clone(),
                })
            }
        }
    }

    pub fn fail_last(&mut self, error: impl Into<String>) {
        self.status = LightingBakeJobStatus::Error;
        self.phase = LightingBakePhase::Idle;
        self.last_error = Some(error.into());
        self.elapsed_ms = self
            .started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms);
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
        if self.status == LightingBakeJobStatus::Error {
            self.status = LightingBakeJobStatus::Idle;
            self.phase = LightingBakePhase::Idle;
        }
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    fn take_elapsed(&mut self) -> u64 {
        self.started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms)
    }

    pub fn snapshot(&self) -> LightingBakeJobSnapshot {
        let progress = self
            .task
            .as_ref()
            .map(|task| task.progress.snapshot())
            .unwrap_or(LightingBakeProgressSnapshot {
                phase: self.phase,
                ..self.last_progress
            });
        let fraction = if progress.total > 0 {
            (progress.completed as f32 / progress.total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let elapsed_ms = if self.status == LightingBakeJobStatus::Running {
            self.started
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(self.elapsed_ms)
        } else {
            self.elapsed_ms
        };
        LightingBakeJobSnapshot {
            status: self.status,
            phase: progress.phase,
            progress: fraction,
            completed: progress.completed,
            total: progress.total,
            elapsed_ms,
            error: self.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::{Primitive, SceneLight};
    use std::time::Duration;

    fn project() -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("raf-editor-light-job-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets/lightmaps")).unwrap();
        root
    }

    fn scene() -> SceneGraph {
        let mut scene = SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = glam::Vec3::new(4.0, 1.0, 4.0);
        let lamp = scene.add_root("Lamp");
        {
            let node = scene.get_mut(lamp).unwrap();
            node.position = glam::Vec3::new(0.0, 3.0, 0.0);
            node.light = Some(SceneLight {
                baked: true,
                intensity: 4.0,
                range: 10.0,
                ..SceneLight::default()
            });
        }
        scene
    }

    fn request(root: &std::path::Path) -> LightingBakeRequest {
        use crate::commands::lighting_bake::LightingBakeQuality;
        use raf_assets::lighting::BakeConfig;
        let mut settings = LightingBakeQuality::Low.settings();
        settings.rays = 0;
        settings.sky_rays = 0;
        settings.atlas_page_size = 128;
        settings.probe_spacing = 2.0;
        let prefix = "lightmaps/job".to_string();
        LightingBakeRequest {
            assets_root: root.join("assets"),
            reference: "lightmaps/job.raflight.ron".to_string(),
            prefix: prefix.clone(),
            bakeset_path: root.join("assets/lightmaps/job.raflight.ron"),
            config: BakeConfig {
                scene_name: "scene".to_string(),
                region: None,
                settings,
                budgets: Default::default(),
            },
            quality: LightingBakeQuality::Low,
            overwrite: true,
            hardware_rays: false,
        }
    }

    #[test]
    fn lighting_bake_job_transitions_from_running_to_success() {
        let root = project();
        let mut state = LightingBakeJobState::default();
        state.submit(request(&root), scene()).unwrap();
        assert_eq!(state.snapshot().status, LightingBakeJobStatus::Running);
        let deadline = Instant::now() + Duration::from_secs(20);
        let finished = loop {
            if let Some(finished) = state.poll() {
                break finished;
            }
            assert!(
                Instant::now() < deadline,
                "lighting bake job did not finish"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let summary = finished.outcome.expect("bake should succeed");
        assert_eq!(summary.reference, "lightmaps/job.raflight.ron");
        assert!(summary.pages >= 1);
        assert!(summary.bytes > 0);
        assert_eq!(summary.input_hash.len(), 32);
        assert!(root.join("assets/lightmaps/job.raflight.ron").is_file());
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, LightingBakeJobStatus::Success);
        assert!(snapshot.progress >= 0.0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lighting_bake_job_cancel_reports_cancelled_and_discards_the_task() {
        let root = project();
        let mut state = LightingBakeJobState::default();
        state.submit(request(&root), scene()).unwrap();
        state.cancel();
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, LightingBakeJobStatus::Cancelled);
        assert_eq!(snapshot.phase, LightingBakePhase::Idle);
        assert!(state.poll().is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
