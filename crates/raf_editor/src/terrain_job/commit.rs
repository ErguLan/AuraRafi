//! Ordered interactive-stroke committer.
//!
//! Append-only sculpt dabs mutate pages in memory. This worker owns the
//! deadline that ends a stroke, encodes and writes its pages exactly once,
//! records the single undo entry and confirms the editor caches. Running the
//! commit here means persistence never depends on the editor receiving another
//! frame: releasing the pointer and doing nothing still saves the stroke.
//!
//! One thread processes deadlines and explicit flushes in order, so a later
//! stroke can never be written before an earlier one that touches the same
//! page. Shutdown closes the queue and joins the worker; the pending stroke is
//! committed before the join returns.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use raf_core::terrain::ChunkCoord;

/// Longest the worker sleeps before re-checking its queue state.
const TERRAIN_COMMIT_IDLE_POLL: Duration = Duration::from_secs(1);

enum CommitRequest {
    /// Extend the stroke deadline; the worker commits when it expires.
    Schedule {
        stroke_id: String,
        deadline: Instant,
    },
    /// Commit one stroke (or every open stroke when `None`) now. `ack` lets a
    /// caller that must observe the files (bake ordering) wait for completion.
    Commit {
        stroke_id: Option<String>,
        ack: Option<Sender<()>>,
    },
}

/// One committed stroke reported back to the editor.
#[derive(Debug, Clone)]
pub struct TerrainStrokeCommitFinished {
    pub reference: String,
    pub label: String,
    pub mode: String,
    pub chunks: Vec<ChunkCoord>,
    pub pages: usize,
    pub bytes: u64,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub undo_token: Option<String>,
    pub error: Option<String>,
    pub elapsed_ms: u64,
}

struct Channel {
    sender: Sender<CommitRequest>,
    receiver: Receiver<TerrainStrokeCommitFinished>,
    handle: JoinHandle<()>,
}

/// Editor-owned stroke committer.
#[derive(Default)]
pub struct TerrainStrokeCommitState {
    channel: Option<Channel>,
}

impl TerrainStrokeCommitState {
    fn ensure_channel(&mut self) -> Option<&mut Channel> {
        if self.channel.is_none() {
            let (request_tx, request_rx) = mpsc::channel::<CommitRequest>();
            let (finished_tx, finished_rx) = mpsc::channel::<TerrainStrokeCommitFinished>();
            let handle = std::thread::Builder::new()
                .name("raf-terrain-commit".into())
                .spawn(move || run_committer(request_rx, finished_tx))
                .ok()?;
            self.channel = Some(Channel {
                sender: request_tx,
                receiver: finished_rx,
                handle,
            });
        }
        self.channel.as_mut()
    }

    /// Extend the deadline of one open stroke.
    pub fn schedule(&mut self, stroke_id: &str, deadline: Instant) {
        let Some(channel) = self.ensure_channel() else {
            return;
        };
        let _ = channel.sender.send(CommitRequest::Schedule {
            stroke_id: stroke_id.to_string(),
            deadline,
        });
    }

    /// Commit one stroke immediately, or every open stroke when `None`.
    pub fn commit_now(&mut self, stroke_id: Option<String>) {
        let Some(channel) = self.ensure_channel() else {
            return;
        };
        let _ = channel.sender.send(CommitRequest::Commit {
            stroke_id,
            ack: None,
        });
    }

    /// Commit every open stroke and wait for the worker to finish writing.
    ///
    /// Used only by explicit actions whose ordering depends on the files
    /// already being on disk (bake). Interactive paths never wait.
    pub fn commit_all_blocking(&mut self) -> Result<(), String> {
        let Some(channel) = self.ensure_channel() else {
            return Err("terrain commit worker is unavailable".to_string());
        };
        let (ack_tx, ack_rx) = mpsc::channel::<()>();
        channel
            .sender
            .send(CommitRequest::Commit {
                stroke_id: None,
                ack: Some(ack_tx),
            })
            .map_err(|_| "terrain commit worker stopped unexpectedly".to_string())?;
        ack_rx
            .recv_timeout(Duration::from_secs(30))
            .map_err(|_| "terrain stroke commit did not finish in time".to_string())
    }

    /// Drain committed strokes without blocking.
    pub fn poll(&mut self) -> Vec<TerrainStrokeCommitFinished> {
        let mut finished = Vec::new();
        let Some(channel) = self.channel.as_mut() else {
            return finished;
        };
        loop {
            match channel.receiver.try_recv() {
                Ok(result) => finished.push(result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        finished
    }
}

impl Drop for TerrainStrokeCommitState {
    fn drop(&mut self) {
        let Some(channel) = self.channel.take() else {
            return;
        };
        drop(channel.sender);
        let _ = channel.handle.join();
    }
}

fn run_committer(requests: Receiver<CommitRequest>, finished: Sender<TerrainStrokeCommitFinished>) {
    let mut pending: Option<(String, Instant)> = None;
    loop {
        let timeout = pending
            .as_ref()
            .map(|(_, deadline)| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(TERRAIN_COMMIT_IDLE_POLL)
            .max(Duration::from_millis(1));
        match requests.recv_timeout(timeout) {
            Ok(CommitRequest::Schedule {
                stroke_id,
                deadline,
            }) => {
                let different = pending
                    .as_ref()
                    .is_some_and(|(pending_id, _)| pending_id != &stroke_id);
                if different {
                    if let Some((finished_id, _)) = pending.take() {
                        commit_stroke(&finished_id, &finished);
                    }
                }
                let deadline = deadline.max(Instant::now());
                pending = match pending {
                    Some((current, previous)) if current == stroke_id => {
                        Some((current, previous.max(deadline)))
                    }
                    _ => Some((stroke_id, deadline)),
                };
            }
            Ok(CommitRequest::Commit { stroke_id, ack }) => {
                match stroke_id {
                    Some(stroke_id) => {
                        if pending
                            .as_ref()
                            .is_some_and(|(pending_id, _)| pending_id == &stroke_id)
                        {
                            pending = None;
                        }
                        commit_stroke(&stroke_id, &finished);
                    }
                    None => {
                        if let Some((pending_id, _)) = pending.take() {
                            commit_stroke(&pending_id, &finished);
                        }
                        commit_all(&finished);
                    }
                }
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some((stroke_id, _)) = pending.take() {
                    commit_stroke(&stroke_id, &finished);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some((stroke_id, _)) = pending.take() {
                    commit_stroke(&stroke_id, &finished);
                }
                commit_all(&finished);
                break;
            }
        }
    }
}

fn commit_stroke(stroke_id: &str, finished: &Sender<TerrainStrokeCommitFinished>) {
    let outcome = crate::commands::terrain::commit_interactive_stroke(stroke_id);
    for error in outcome.errors {
        let _ = finished.send(TerrainStrokeCommitFinished {
            reference: String::new(),
            label: String::new(),
            mode: String::new(),
            chunks: Vec::new(),
            pages: 0,
            bytes: 0,
            min_height_m: 0.0,
            max_height_m: 0.0,
            undo_token: None,
            error: Some(error),
            elapsed_ms: 0,
        });
    }
    for commit in outcome.commits {
        persist(commit, finished);
    }
}

fn commit_all(finished: &Sender<TerrainStrokeCommitFinished>) {
    let outcome = crate::commands::terrain::commit_all_interactive_strokes();
    for error in outcome.errors {
        let _ = finished.send(TerrainStrokeCommitFinished {
            reference: String::new(),
            label: String::new(),
            mode: String::new(),
            chunks: Vec::new(),
            pages: 0,
            bytes: 0,
            min_height_m: 0.0,
            max_height_m: 0.0,
            undo_token: None,
            error: Some(error),
            elapsed_ms: 0,
        });
    }
    for commit in outcome.commits {
        persist(commit, finished);
    }
}

fn persist(
    commit: crate::commands::terrain::stroke::TerrainStrokeCommit,
    finished: &Sender<TerrainStrokeCommitFinished>,
) {
    let (_, error) = crate::commands::terrain::stroke::write_commit(&commit);
    let _ = finished.send(TerrainStrokeCommitFinished {
        reference: commit.reference,
        label: commit.label,
        mode: commit.mode,
        chunks: commit.chunks,
        pages: commit.pages,
        bytes: commit.bytes,
        min_height_m: commit.min_height_m,
        max_height_m: commit.max_height_m,
        undo_token: commit.undo_token,
        error,
        elapsed_ms: commit.elapsed_ms,
    });
}
