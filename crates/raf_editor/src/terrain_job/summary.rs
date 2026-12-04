//! Bounded background worker for the cached terrain summary.
//!
//! Entering sculpt mode (Ctrl+T) or refreshing the shelf must never parse the
//! manifest or stat pages inside a redraw. The editor adopts the last cached
//! projection immediately and asks this worker for a fresh one; the worker
//! loads the manifest once and performs a single directory census, then the
//! result is published on the next poll.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Instant, SystemTime};

use crate::commands::terrain::TerrainAssetSummary;
use crate::terrain_authoring::TerrainManifestProjection;

/// Identity of the manifest bytes a summary was derived from.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSummaryKey {
    pub manifest_path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl TerrainSummaryKey {
    /// True when both keys describe the same manifest bytes.
    pub fn is_same_file(&self, other: &Self) -> bool {
        self.manifest_path == other.manifest_path
            && self.len == other.len
            && self.modified == other.modified
    }

    pub fn read(manifest_path: &Path) -> Self {
        let metadata = std::fs::metadata(manifest_path).ok();
        Self {
            manifest_path: manifest_path.to_path_buf(),
            len: metadata.as_ref().map_or(0, |metadata| metadata.len()),
            modified: metadata.and_then(|metadata| metadata.modified().ok()),
        }
    }
}

/// Manifest-derived summary plus the panel projection.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSummaryPayload {
    pub key: TerrainSummaryKey,
    pub summary: TerrainAssetSummary,
    pub projection: TerrainManifestProjection,
}

/// One completed summary request.
#[derive(Debug)]
pub struct TerrainSummaryFinished {
    pub reference: String,
    pub payload: Result<TerrainSummaryPayload, String>,
    pub elapsed_ms: u64,
}

struct SummaryRequest {
    project_root: PathBuf,
    reference: String,
}

struct Channel {
    sender: Sender<SummaryRequest>,
    receiver: Receiver<TerrainSummaryFinished>,
}

/// Editor-owned summary worker slot. At most one request per reference is in
/// flight; a repeated refresh before the result arrives is a no-op.
#[derive(Default)]
pub struct TerrainSummaryState {
    channel: Option<Channel>,
    in_flight: Option<String>,
}

impl TerrainSummaryState {
    fn ensure_channel(&mut self) -> Option<&mut Channel> {
        if self.channel.is_none() {
            let (request_tx, request_rx) = mpsc::channel::<SummaryRequest>();
            let (finished_tx, finished_rx) = mpsc::channel::<TerrainSummaryFinished>();
            std::thread::Builder::new()
                .name("raf-terrain-summary".into())
                .spawn(move || {
                    while let Ok(request) = request_rx.recv() {
                        let started = Instant::now();
                        let payload =
                            crate::commands::terrain::describe_asset_projection(
                                &request.project_root,
                                &request.reference,
                            )
                            .map(|description| TerrainSummaryPayload {
                                key: TerrainSummaryKey::read(&description.manifest_path),
                                summary: description.summary,
                                projection: crate::terrain_authoring::project_manifest(
                                    &description.manifest,
                                ),
                            });
                        let finished = TerrainSummaryFinished {
                            reference: request.reference,
                            payload,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        };
                        if finished_tx.send(finished).is_err() {
                            break;
                        }
                    }
                })
                .ok()?;
            self.channel = Some(Channel {
                sender: request_tx,
                receiver: finished_rx,
            });
        }
        self.channel.as_mut()
    }

    /// Queue a refresh. Returns `false` while a request for the same reference
    /// is still running so the caller does not flood the worker.
    pub fn submit(
        &mut self,
        project_root: PathBuf,
        reference: impl Into<String>,
    ) -> Result<bool, String> {
        let reference = reference.into();
        if self.in_flight.as_deref() == Some(reference.as_str()) {
            return Ok(false);
        }
        let Some(channel) = self.ensure_channel() else {
            return Err("terrain summary worker is unavailable".to_string());
        };
        channel
            .sender
            .send(SummaryRequest {
                project_root,
                reference: reference.clone(),
            })
            .map_err(|_| "terrain summary worker stopped unexpectedly".to_string())?;
        self.in_flight = Some(reference);
        Ok(true)
    }

    /// Drain completed requests without blocking.
    pub fn poll(&mut self) -> Vec<TerrainSummaryFinished> {
        let mut finished = Vec::new();
        let Some(channel) = self.channel.as_mut() else {
            return finished;
        };
        loop {
            match channel.receiver.try_recv() {
                Ok(result) => {
                    if self.in_flight.as_deref() == Some(result.reference.as_str()) {
                        self.in_flight = None;
                    }
                    finished.push(result);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.in_flight = None;
                    finished.push(TerrainSummaryFinished {
                        reference: String::new(),
                        payload: Err("terrain summary worker stopped unexpectedly".to_string()),
                        elapsed_ms: 0,
                    });
                    break;
                }
            }
        }
        finished
    }

    pub fn is_pending(&self, reference: &str) -> bool {
        self.in_flight.as_deref() == Some(reference)
    }
}
