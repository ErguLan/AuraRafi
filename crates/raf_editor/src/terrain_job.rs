//! Bounded background worker for terrain bake jobs.
//!
//! Full bakes can write thousands of pages, so the panel submits them here and
//! polls one non-blocking receiver per frame. The same module owns the bounded
//! summary worker (manifest census off the redraw) and the ordered stroke
//! committer that persists interactive strokes without blocking the editor
//! thread and without depending on a future frame.

pub mod commit;
pub mod summary;

pub use commit::{TerrainStrokeCommitFinished, TerrainStrokeCommitState};
pub use summary::{
    TerrainSummaryFinished, TerrainSummaryKey, TerrainSummaryPayload, TerrainSummaryState,
};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use raf_assets::terrain::{terrain_chunks_dir, TerrainManifest};

use crate::commands::terrain::{bake_pages, TerrainBakeApplyReport, TerrainBakePlan};

/// Stable status shown by the terrain panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerrainJobStatus {
    #[default]
    Idle,
    Running,
    Success,
    Error,
    Cancelled,
}

impl TerrainJobStatus {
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

/// Coarse work phase used to explain a running bake.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerrainJobPhase {
    #[default]
    Idle,
    Queued,
    Loading,
    Baking,
    Finalizing,
}

impl TerrainJobPhase {
    const fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Queued => 1,
            Self::Loading => 2,
            Self::Baking => 3,
            Self::Finalizing => 4,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Queued,
            2 => Self::Loading,
            3 => Self::Baking,
            4 => Self::Finalizing,
            _ => Self::Idle,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Queued => "queued",
            Self::Loading => "loading",
            Self::Baking => "baking",
            Self::Finalizing => "finalizing",
        }
    }
}

/// Lock-free progress shared by the worker and panel.
#[derive(Debug, Default)]
pub struct TerrainProgress {
    phase: AtomicU8,
    pages_done: AtomicUsize,
    page_count: AtomicUsize,
    height_pages: AtomicUsize,
    layer_pages: AtomicUsize,
    bytes: AtomicUsize,
    cancelled: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerrainProgressSnapshot {
    pub phase: TerrainJobPhase,
    pub pages_done: usize,
    pub page_count: usize,
    pub height_pages: usize,
    pub layer_pages: usize,
    pub bytes: usize,
}

impl TerrainProgress {
    fn new() -> Self {
        Self::default()
    }

    fn set_phase(&self, phase: TerrainJobPhase) {
        self.phase.store(phase.code(), Ordering::Release);
    }

    fn set_total(&self, total: usize) {
        self.page_count.store(total, Ordering::Relaxed);
    }

    fn update(&self, done: usize, total: usize) {
        self.pages_done.store(done, Ordering::Relaxed);
        self.page_count.store(total, Ordering::Relaxed);
    }

    fn finish(&self, report: &TerrainBakeApplyReport) {
        self.height_pages
            .store(report.height_pages, Ordering::Relaxed);
        self.layer_pages
            .store(report.layer_pages, Ordering::Relaxed);
        self.bytes.store(
            (report.height_bytes + report.layer_bytes).min(usize::MAX as u64) as usize,
            Ordering::Relaxed,
        );
        self.pages_done
            .store(report.height_pages + report.layer_pages, Ordering::Relaxed);
        self.page_count.store(
            (report.height_pages + report.layer_pages).max(1),
            Ordering::Relaxed,
        );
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

    fn snapshot(&self) -> TerrainProgressSnapshot {
        TerrainProgressSnapshot {
            phase: TerrainJobPhase::from_code(self.phase.load(Ordering::Acquire)),
            pages_done: self.pages_done.load(Ordering::Relaxed),
            page_count: self.page_count.load(Ordering::Relaxed),
            height_pages: self.height_pages.load(Ordering::Relaxed),
            layer_pages: self.layer_pages.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
        }
    }
}

/// Finished payload handed back to the editor thread.
pub struct TerrainJobFinished {
    pub outcome: Result<TerrainBakeApplyReport, String>,
    pub elapsed_ms: u64,
    pub reference: String,
}

/// Compact read-only job state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainJobSnapshot {
    pub status: TerrainJobStatus,
    pub phase: TerrainJobPhase,
    pub progress: f32,
    pub pages_done: usize,
    pub page_count: usize,
    pub height_pages: usize,
    pub layer_pages: usize,
    pub bytes: usize,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

struct WorkerJob {
    reference: String,
    manifest_path: PathBuf,
    plan: TerrainBakePlan,
    progress: Arc<TerrainProgress>,
    sender: Sender<TerrainJobFinished>,
    started: Instant,
}

#[derive(Default)]
struct WorkerState {
    pending: Option<WorkerJob>,
    running: Option<Arc<TerrainProgress>>,
    stopped: bool,
}

/// One persistent worker for the lifetime of the terrain authoring owner.
pub struct TerrainWorker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    available: bool,
}

impl TerrainWorker {
    fn new() -> Self {
        let state = Arc::new((Mutex::new(WorkerState::default()), Condvar::new()));
        let worker = Arc::clone(&state);
        let available = std::thread::Builder::new()
            .name("raf-terrain-panel".into())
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
                    let job = state.pending.take().expect("pending terrain job");
                    state.running = Some(Arc::clone(&job.progress));
                    job
                };
                if !job.progress.is_cancelled() {
                    job.progress.set_phase(TerrainJobPhase::Loading);
                    let result = (|| -> Result<TerrainBakeApplyReport, String> {
                        let manifest = TerrainManifest::load(&job.manifest_path)
                            .map_err(|error| format!("Cannot load terrain manifest: {error}"))?;
                        let chunks_dir = terrain_chunks_dir(&job.manifest_path);
                        job.progress.set_phase(TerrainJobPhase::Baking);
                        job.progress.set_total(
                            job.plan
                                .chunks
                                .len()
                                .saturating_mul(job.plan.lods.len())
                                .saturating_mul(
                                    if job.plan.include_layers && !manifest.layers.is_empty() {
                                        2
                                    } else {
                                        1
                                    },
                                ),
                        );
                        let progress = Arc::clone(&job.progress);
                        let cancel = job.progress.cancel_flag();
                        let mut report = bake_pages(
                            &manifest,
                            &chunks_dir,
                            &job.plan,
                            false,
                            &cancel,
                            &mut |done, total| progress.update(done, total),
                        )?;
                        job.progress.finish(&report);
                        report.dry_run = false;
                        Ok(report)
                    })();
                    job.progress.set_phase(TerrainJobPhase::Finalizing);
                    let elapsed_ms = job.started.elapsed().as_millis() as u64;
                    let _ = job.sender.send(TerrainJobFinished {
                        outcome: result,
                        elapsed_ms,
                        reference: job.reference,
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
        reference: String,
        manifest_path: PathBuf,
        plan: TerrainBakePlan,
        progress: Arc<TerrainProgress>,
        sender: Sender<TerrainJobFinished>,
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
            reference,
            manifest_path,
            plan,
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

impl Drop for TerrainWorker {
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

struct TerrainTask {
    receiver: Receiver<TerrainJobFinished>,
    progress: Arc<TerrainProgress>,
}

impl Drop for TerrainTask {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Editor-owned job slot. At most one running bake and one pending bake are
/// retained; submitting a newer job cancels the previous one.
#[derive(Default)]
pub struct TerrainJobState {
    worker: Option<TerrainWorker>,
    task: Option<TerrainTask>,
    status: TerrainJobStatus,
    phase: TerrainJobPhase,
    elapsed_ms: u64,
    last_error: Option<String>,
    started: Option<Instant>,
    reference: String,
    last_progress: TerrainProgressSnapshot,
}

impl TerrainJobState {
    pub fn submit(
        &mut self,
        reference: impl Into<String>,
        manifest_path: PathBuf,
        plan: TerrainBakePlan,
    ) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(TerrainWorker::new());
        }
        let Some(worker) = self.worker.as_ref() else {
            return Err("terrain worker is unavailable".into());
        };
        if !worker.available {
            return Err("terrain worker could not start".into());
        }
        let reference = reference.into();
        let progress = Arc::new(TerrainProgress::new());
        progress.set_phase(TerrainJobPhase::Queued);
        let (sender, receiver) = mpsc::channel();
        if !worker.submit(
            reference.clone(),
            manifest_path,
            plan,
            Arc::clone(&progress),
            sender,
        ) {
            return Err("terrain worker rejected the job".into());
        }
        if let Some(previous) = self.task.take() {
            previous.progress.cancel();
        }
        self.task = Some(TerrainTask { receiver, progress });
        self.status = TerrainJobStatus::Running;
        self.phase = TerrainJobPhase::Queued;
        self.elapsed_ms = 0;
        self.last_error = None;
        self.started = Some(Instant::now());
        self.reference = reference;
        self.last_progress = TerrainProgressSnapshot::default();
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.status == TerrainJobStatus::Running
    }

    pub fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.progress.cancel();
        }
        if self.status == TerrainJobStatus::Running {
            self.status = TerrainJobStatus::Cancelled;
            self.phase = TerrainJobPhase::Idle;
            self.elapsed_ms = self
                .started
                .take()
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0);
        }
    }

    /// Called once per frame. The first received result finalizes the job.
    pub fn poll(&mut self) -> Option<TerrainJobFinished> {
        let task = self.task.as_ref()?;
        let result = task.receiver.try_recv();
        match result {
            Ok(finished) => {
                let elapsed_ms = self.take_elapsed().max(finished.elapsed_ms);
                if let Some(task) = self.task.as_ref() {
                    self.last_progress = task.progress.snapshot();
                }
                self.task = None;
                self.phase = TerrainJobPhase::Finalizing;
                self.status = if finished.outcome.is_ok() {
                    TerrainJobStatus::Success
                } else {
                    TerrainJobStatus::Error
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
                self.phase = TerrainJobPhase::Idle;
                self.status = TerrainJobStatus::Error;
                let error = "terrain worker stopped unexpectedly".to_string();
                self.last_error = Some(error.clone());
                Some(TerrainJobFinished {
                    outcome: Err(error),
                    elapsed_ms: self.take_elapsed(),
                    reference: self.reference.clone(),
                })
            }
        }
    }

    pub fn fail_last(&mut self, error: impl Into<String>) {
        self.status = TerrainJobStatus::Error;
        self.phase = TerrainJobPhase::Idle;
        self.last_error = Some(error.into());
        self.elapsed_ms = self
            .started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms);
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
        if self.status == TerrainJobStatus::Error {
            self.status = TerrainJobStatus::Idle;
            self.phase = TerrainJobPhase::Idle;
        }
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    fn take_elapsed(&mut self) -> u64 {
        self.started
            .take()
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(self.elapsed_ms)
    }

    pub fn snapshot(&self) -> TerrainJobSnapshot {
        let progress = self
            .task
            .as_ref()
            .map(|task| task.progress.snapshot())
            .unwrap_or(TerrainProgressSnapshot {
                phase: self.phase,
                ..self.last_progress
            });
        let fraction = if progress.page_count > 0 {
            (progress.pages_done as f32 / progress.page_count as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let elapsed_ms = if self.status == TerrainJobStatus::Running {
            self.started
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(self.elapsed_ms)
        } else {
            self.elapsed_ms
        };
        TerrainJobSnapshot {
            status: self.status,
            phase: progress.phase,
            progress: fraction,
            pages_done: progress.pages_done,
            page_count: progress.page_count,
            height_pages: progress.height_pages,
            layer_pages: progress.layer_pages,
            bytes: progress.bytes,
            elapsed_ms,
            error: self.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::terrain::TerrainBakePlan;
    use raf_core::terrain::ChunkCoord;
    use std::path::Path;
    use std::time::Duration;

    fn project() -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("raf-editor-terrain-job-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets/terrain")).unwrap();
        root
    }

    fn write_manifest(root: &Path) -> PathBuf {
        let mut manifest = TerrainManifest::default();
        manifest.name = "Job".into();
        manifest.size_m = 32.0;
        manifest.chunk_size_m = 16.0;
        manifest.height_resolution_m = 4.0;
        manifest.height_scale_m = 4.0;
        let path = root.join("assets/terrain/job.rterrain");
        std::fs::write(&path, manifest.to_json_string_pretty().unwrap()).unwrap();
        path
    }

    fn plan() -> TerrainBakePlan {
        TerrainBakePlan {
            chunks: vec![ChunkCoord::new(0, 0), ChunkCoord::new(1, 0)],
            lods: vec![0],
            include_layers: false,
        }
    }

    #[test]
    fn terrain_bake_job_transitions_from_running_to_success() {
        let root = project();
        let manifest_path = write_manifest(&root);
        let mut state = TerrainJobState::default();
        state
            .submit("terrain/job.rterrain", manifest_path.clone(), plan())
            .unwrap();
        assert_eq!(state.snapshot().status, TerrainJobStatus::Running);
        let deadline = Instant::now() + Duration::from_secs(10);
        let finished = loop {
            if let Some(finished) = state.poll() {
                break finished;
            }
            assert!(Instant::now() < deadline, "terrain bake job did not finish");
            std::thread::sleep(Duration::from_millis(5));
        };
        let report = finished.outcome.expect("bake should succeed");
        assert_eq!(report.height_pages, 2);
        assert!(report.height_bytes > 0);
        let chunks_dir = terrain_chunks_dir(&manifest_path);
        assert!(chunks_dir.join("chunk_0_0_lod0.rth").is_file());
        assert!(chunks_dir.join("chunk_1_0_lod0.rth").is_file());
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, TerrainJobStatus::Success);
        assert_eq!(snapshot.height_pages, 2);
        assert!(snapshot.elapsed_ms <= 10_000);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn terrain_bake_job_cancel_reports_cancelled_and_discards_the_task() {
        let root = project();
        let manifest_path = write_manifest(&root);
        let mut state = TerrainJobState::default();
        state
            .submit("terrain/job.rterrain", manifest_path, plan())
            .unwrap();
        state.cancel();
        let snapshot = state.snapshot();
        assert_eq!(snapshot.status, TerrainJobStatus::Cancelled);
        assert_eq!(snapshot.phase, TerrainJobPhase::Idle);
        assert!(state.poll().is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
