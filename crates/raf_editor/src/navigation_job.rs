//! Bounded background worker for navigation bake and load jobs.
//!
//! The editor must never bake a navmesh on the render thread. A single named
//! worker owns at most one running job plus one coalesced pending job. The UI
//! only reads atomics and performs one non-blocking `try_recv` per frame.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use raf_navigation::{AgentProfile, BakePhase, BakeProgress, NavDataSet, NavSourceGeometry};
use raf_runtime::navigation::{NavigationRuntimeSettings, RuntimeNavigation};
use raf_runtime::navigation_asset::{read_nav_asset, NavAssetRead};
use raf_script::navigation_api::NavBakeSettings;

/// Stable status shown by the navigation panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationJobStatus {
    #[default]
    Idle,
    Running,
    Success,
    Error,
    Cancelled,
}

impl NavigationJobStatus {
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

/// Coarse work phase used to explain a running job without exposing internals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationJobPhase {
    #[default]
    Idle,
    Queued,
    Baking,
    Reading,
    Finalizing,
}

impl NavigationJobPhase {
    const fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Queued => 1,
            Self::Baking => 2,
            Self::Reading => 3,
            Self::Finalizing => 4,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Queued,
            2 => Self::Baking,
            3 => Self::Reading,
            4 => Self::Finalizing,
            _ => Self::Idle,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Queued => "queued",
            Self::Baking => "baking",
            Self::Reading => "reading",
            Self::Finalizing => "finalizing",
        }
    }
}

/// Lock-free progress shared between the worker and the panel.
#[derive(Debug, Default)]
pub struct NavigationProgress {
    phase: AtomicU8,
    tiles_done: AtomicUsize,
    tile_count: AtomicUsize,
    polygons: AtomicUsize,
    cancelled: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavigationProgressSnapshot {
    pub phase: NavigationJobPhase,
    pub tiles_done: usize,
    pub tile_count: usize,
    pub polygons: usize,
}

impl NavigationProgress {
    fn new() -> Self {
        Self::default()
    }

    fn set_phase(&self, phase: NavigationJobPhase) {
        self.phase.store(phase.code(), Ordering::Release);
    }

    fn update(&self, progress: &BakeProgress) {
        self.tiles_done
            .store(progress.tiles_done, Ordering::Relaxed);
        self.tile_count
            .store(progress.tile_count, Ordering::Relaxed);
        self.polygons.store(progress.polygons, Ordering::Relaxed);
        let phase = match progress.phase {
            BakePhase::Validating => NavigationJobPhase::Queued,
            BakePhase::Baking => NavigationJobPhase::Baking,
            BakePhase::Finished => NavigationJobPhase::Finalizing,
        };
        self.set_phase(phase);
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn snapshot(&self) -> NavigationProgressSnapshot {
        NavigationProgressSnapshot {
            phase: NavigationJobPhase::from_code(self.phase.load(Ordering::Acquire)),
            tiles_done: self.tiles_done.load(Ordering::Relaxed),
            tile_count: self.tile_count.load(Ordering::Relaxed),
            polygons: self.polygons.load(Ordering::Relaxed),
        }
    }
}

/// Finished payload handed back to the editor thread.
pub enum NavigationJobOutcome {
    Baked(NavDataSet),
    Loaded(NavAssetRead),
}

pub struct NavigationJobFinished {
    pub outcome: Result<NavigationJobOutcome, String>,
    pub elapsed_ms: u64,
}

/// Compact read-only job state. Building this is allocation-free apart from the
/// optional error string.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationJobSnapshot {
    pub status: NavigationJobStatus,
    pub phase: NavigationJobPhase,
    pub progress: f32,
    pub tiles_done: usize,
    pub tile_count: usize,
    pub polygons: usize,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

enum WorkerJobPayload {
    Bake {
        geometry: NavSourceGeometry,
        settings: NavBakeSettings,
        profile: AgentProfile,
    },
    Load {
        root: PathBuf,
        reference: String,
    },
}

struct WorkerJob {
    payload: WorkerJobPayload,
    progress: Arc<NavigationProgress>,
    sender: Sender<Result<NavigationJobOutcome, String>>,
}

#[derive(Default)]
struct WorkerState {
    pending: Option<WorkerJob>,
    running: Option<Arc<NavigationProgress>>,
    stopped: bool,
}

/// One persistent worker for the lifetime of the editor navigation owner.
pub struct NavigationWorker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    available: bool,
}

impl NavigationWorker {
    fn new() -> Self {
        let state = Arc::new((Mutex::new(WorkerState::default()), Condvar::new()));
        let worker = Arc::clone(&state);
        let available = std::thread::Builder::new()
            .name("raf-navigation-panel".into())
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
                    let job = state.pending.take().expect("pending navigation job");
                    state.running = Some(Arc::clone(&job.progress));
                    job
                };
                if !job.progress.is_cancelled() {
                    let result = match job.payload {
                        WorkerJobPayload::Bake {
                            geometry,
                            settings,
                            profile,
                        } => {
                            job.progress.set_phase(NavigationJobPhase::Baking);
                            let mut navigation = RuntimeNavigation::new(NavigationRuntimeSettings {
                                profile,
                                ..Default::default()
                            });
                            let result = navigation.bake_with_progress(
                                &geometry,
                                settings,
                                &mut |progress| job.progress.update(progress),
                            );
                            result.map(|_| {
                                NavigationJobOutcome::Baked(navigation.data().clone())
                            })
                        }
                        WorkerJobPayload::Load { root, reference } => {
                            job.progress.set_phase(NavigationJobPhase::Reading);
                            let result = read_nav_asset(&root, &reference);
                            result.map(NavigationJobOutcome::Loaded)
                        }
                    };
                    job.progress.set_phase(NavigationJobPhase::Finalizing);
                    if !job.progress.is_cancelled() {
                        let _ = job.sender.send(result);
                    }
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
        payload: WorkerJobPayload,
        progress: Arc<NavigationProgress>,
        sender: Sender<Result<NavigationJobOutcome, String>>,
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
            payload,
            progress,
            sender,
        }) {
            previous.progress.cancel();
        }
        self.state.1.notify_one();
        true
    }
}

impl Drop for NavigationWorker {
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

struct NavigationTask {
    receiver: Receiver<Result<NavigationJobOutcome, String>>,
    progress: Arc<NavigationProgress>,
}

impl Drop for NavigationTask {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Editor-owned job slot. At most one running bake/load and one pending job are
/// retained; submitting a newer job cancels the previous one.
#[derive(Default)]
pub struct NavigationJobState {
    worker: Option<NavigationWorker>,
    task: Option<NavigationTask>,
    status: NavigationJobStatus,
    phase: NavigationJobPhase,
    elapsed_ms: u64,
    last_error: Option<String>,
    started: Option<Instant>,
}

impl NavigationJobState {
    pub fn submit_bake(
        &mut self,
        geometry: NavSourceGeometry,
        settings: NavBakeSettings,
        profile: AgentProfile,
    ) -> Result<(), String> {
        self.submit(WorkerJobPayload::Bake {
            geometry,
            settings,
            profile,
        })
    }

    pub fn submit_load(&mut self, root: PathBuf, reference: String) -> Result<(), String> {
        self.submit(WorkerJobPayload::Load { root, reference })
    }

    fn submit(&mut self, payload: WorkerJobPayload) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(NavigationWorker::new());
        }
        let Some(worker) = self.worker.as_ref() else {
            return Err("navigation worker is unavailable".into());
        };
        if !worker.available {
            return Err("navigation worker could not start".into());
        }
        let progress = Arc::new(NavigationProgress::new());
        progress.set_phase(NavigationJobPhase::Queued);
        let (sender, receiver) = mpsc::channel();
        if !worker.submit(payload, Arc::clone(&progress), sender) {
            return Err("navigation worker rejected the job".into());
        }
        if let Some(previous) = self.task.take() {
            previous.progress.cancel();
        }
        self.task = Some(NavigationTask { receiver, progress });
        self.status = NavigationJobStatus::Running;
        self.phase = NavigationJobPhase::Queued;
        self.elapsed_ms = 0;
        self.last_error = None;
        self.started = Some(Instant::now());
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.status == NavigationJobStatus::Running
    }

    pub fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.progress.cancel();
        }
        if self.status == NavigationJobStatus::Running {
            self.status = NavigationJobStatus::Cancelled;
            self.phase = NavigationJobPhase::Idle;
            self.elapsed_ms = self
                .started
                .take()
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0);
        }
    }

    /// Called once per frame. The first successful receive finalizes the job.
    pub fn poll(&mut self) -> Option<NavigationJobFinished> {
        let task = self.task.as_ref()?;
        let result = task.receiver.try_recv();
        match result {
            Ok(outcome) => {
                let elapsed_ms = self.take_elapsed();
                self.task = None;
                self.phase = NavigationJobPhase::Finalizing;
                self.status = if outcome.is_ok() {
                    NavigationJobStatus::Success
                } else {
                    NavigationJobStatus::Error
                };
                if let Err(error) = &outcome {
                    self.last_error = Some(error.clone());
                }
                Some(NavigationJobFinished {
                    outcome,
                    elapsed_ms,
                })
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.task = None;
                self.phase = NavigationJobPhase::Idle;
                self.status = NavigationJobStatus::Error;
                let error = "navigation worker stopped unexpectedly".to_string();
                self.last_error = Some(error.clone());
                let elapsed_ms = self.take_elapsed();
                Some(NavigationJobFinished {
                    outcome: Err(error),
                    elapsed_ms,
                })
            }
        }
    }

    /// Marks a post-processing failure (for example a rejected asset write)
    /// after the worker itself succeeded.
    pub fn fail_last(&mut self, error: impl Into<String>) {
        self.status = NavigationJobStatus::Error;
        self.phase = NavigationJobPhase::Idle;
        self.last_error = Some(error.into());
        self.elapsed_ms = self
            .started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms);
    }

    /// Clears a panel-level error and returns an idle slot after a successful
    /// authoring action. A running job is never interrupted.
    pub fn clear_error(&mut self) {
        self.last_error = None;
        if self.status == NavigationJobStatus::Error {
            self.status = NavigationJobStatus::Idle;
            self.phase = NavigationJobPhase::Idle;
        }
    }

    fn take_elapsed(&mut self) -> u64 {
        self.started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms)
    }

    pub fn snapshot(&self) -> NavigationJobSnapshot {
        let progress = self
            .task
            .as_ref()
            .map(|task| task.progress.snapshot())
            .unwrap_or(NavigationProgressSnapshot {
                phase: self.phase,
                tiles_done: 0,
                tile_count: 0,
                polygons: 0,
            });
        let fraction = if progress.tile_count > 0 {
            (progress.tiles_done as f32 / progress.tile_count as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let elapsed_ms = if self.status == NavigationJobStatus::Running {
            self.started
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(self.elapsed_ms)
        } else {
            self.elapsed_ms
        };
        NavigationJobSnapshot {
            status: self.status,
            phase: progress.phase,
            progress: fraction,
            tiles_done: progress.tiles_done,
            tile_count: progress.tile_count,
            polygons: progress.polygons,
            elapsed_ms,
            error: self.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use raf_navigation::{AgentProfile, NavProfileId};
    use std::time::Duration;

    fn plane_geometry() -> NavSourceGeometry {
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        geometry
    }

    fn profile() -> AgentProfile {
        AgentProfile::humanoid(NavProfileId(0))
    }

    fn settings() -> NavBakeSettings {
        NavBakeSettings {
            cell_size: 0.5,
            tile_size: 4.0,
        }
    }

    #[test]
    fn navigation_bake_job_transitions_from_running_to_success() {
        let mut state = NavigationJobState::default();
        state
            .submit_bake(plane_geometry(), settings(), profile())
            .unwrap();
        assert_eq!(state.snapshot().status, NavigationJobStatus::Running);

        let deadline = Instant::now() + Duration::from_secs(10);
        let finished = loop {
            if let Some(finished) = state.poll() {
                break finished;
            }
            assert!(
                Instant::now() < deadline,
                "navigation bake job did not finish"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(finished.outcome.is_ok());
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, NavigationJobStatus::Success);
        assert!(snapshot.elapsed_ms <= 10_000);
        match finished.outcome {
            Ok(NavigationJobOutcome::Baked(data)) => {
                assert!(!data.is_empty());
                assert!(data.tile_count() > 0);
            }
            _ => panic!("expected a baked navigation data set"),
        }
    }

    #[test]
    fn navigation_bake_job_cancel_reports_cancelled_and_discards_the_task() {
        let mut state = NavigationJobState::default();
        state
            .submit_bake(plane_geometry(), settings(), profile())
            .unwrap();
        state.cancel();
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, NavigationJobStatus::Cancelled);
        assert_eq!(snapshot.phase, NavigationJobPhase::Idle);
        assert!(state.poll().is_none());
    }
}
