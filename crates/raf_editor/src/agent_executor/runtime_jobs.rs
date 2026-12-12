//! Await real capture receipts without stalling the editor or the model.

use std::collections::HashMap;
use std::sync::mpsc::TryRecvError;

use raf_ai::agent_runtime::AgentToolResult;
use raf_core::EngineCommandResponse;
use serde_json::{json, Value};

use crate::native_attached_executor::{submit_headless_capture, RuntimeCaptureTicket};

use super::AgentToolExecutor;

struct PendingCapture {
    ticket: RuntimeCaptureTicket,
    revision: u64,
    scene_revision: u64,
    action: String,
    requested_live: bool,
}

#[derive(Default)]
pub(crate) struct AgentRuntimeCaptures {
    pending: HashMap<String, PendingCapture>,
    images: HashMap<String, std::sync::mpsc::Receiver<Result<raf_ai::chat_media::ChatImage, String>>>,
}

impl AgentRuntimeCaptures {
    pub(crate) fn is_pending(&self, id: &str) -> bool {
        self.pending.contains_key(id) || self.images.contains_key(id)
    }

    pub(crate) fn retain_pending(&mut self, calls: &[raf_ai::agent_runtime::PendingToolCall]) {
        self.pending.retain(|id, _| {
            calls
                .iter()
                .any(|call| &call.id == id && call.result.is_none())
        });
        self.images.retain(|id, _| calls.iter().any(|call| &call.id == id && call.result.is_none()));
    }

    pub(super) fn poll(
        &mut self,
        id: &str,
        revision: u64,
        scene_revision: u64,
        language: raf_core::Language,
    ) -> Option<Result<AgentToolResult, String>> {
        if let Some(image) = self.images.get(id) {
            let result = match image.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("Image worker disconnected.".into()),
                Ok(result) => result,
            };
            self.images.remove(id);
            return Some(result.map(|image| {
                let mut result = AgentToolResult::success(
                    raf_core::i18n::t("agent.media.project_image_opened", language),
                    json!({"visual_evidence": [image]}),
                );
                result.revision = Some(revision);
                result
            }));
        }
        let response = self.pending.get(id)?.ticket.receiver.try_recv();
        let response = match response {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Runtime capture worker disconnected.".into()),
            Ok(response) => Ok(response),
        };
        let capture = self.pending.remove(id)?;
        let current = (capture.revision, capture.scene_revision) == (revision, scene_revision);
        Some(response.map(|response| capture_result(response, capture, current)))
    }
}

impl AgentToolExecutor<'_> {
    pub(super) fn queue_image_open(&mut self, id: &str, path: &str) -> Result<AgentToolResult, String> {
        let project = self.project.as_ref().ok_or("An active project is required.")?;
        self.runtime_captures.images.insert(id.to_string(),
            crate::agent_media::open_project_image_job(project.root.clone(), path.to_string(), self.language));
        Ok(AgentToolResult::success(
            raf_core::i18n::t("agent.media.preparing", self.language),
            json!({"status": "queued"}),
        ))
    }
    pub(super) fn queue_runtime_capture(
        &mut self,
        id: &str,
        action: &str,
        params: Value,
    ) -> Result<AgentToolResult, String> {
        let project = self
            .project_info
            .ok_or("A Game project must be open for runtime capture.")?;
        let revision = self.ledger.revision();
        let requested_live = params.get("headless").and_then(Value::as_bool) == Some(false);
        let (session, nodes) = self.runtime_document.unzip();
        let ticket = submit_headless_capture(
            project,
            self.scene,
            nodes,
            session,
            self.engine_settings,
            revision,
            params,
        )?;
        let result = AgentToolResult::success(
            "Runtime capture queued.",
            json!({"job_id": ticket.job_id, "output_dir": ticket.output_dir, "queued": true}),
        );
        self.runtime_captures.pending.insert(
            id.to_string(),
            PendingCapture {
                ticket,
                revision,
                scene_revision: self.scene.document_revision(),
                action: action.to_string(),
                requested_live,
            },
        );
        Ok(result)
    }
}

fn capture_result(
    response: EngineCommandResponse,
    capture: PendingCapture,
    current: bool,
) -> AgentToolResult {
    let mut data = response.data;
    if !data.is_object() {
        data = json!({});
    }
    let summary = response.lines.first().cloned().unwrap_or(response.title);
    data["job_id"] = json!(&capture.ticket.job_id);
    data["capture_revision"] = json!(capture.revision);
    data["action"] = json!(capture.action);
    data["mode"] = json!("headless");
    data["evidence_current"] = json!(current && response.ok);
    if !response.ok {
        data["error"] = json!({"code": "runtime_capture_failed", "message": summary});
    }

    let frames = response.artifacts;
    let count = frames.len();
    let limit = count.min(raf_ai::chat_media::MAX_IMAGES);
    // Keep both ends of the sequence, with evenly spaced evidence between.
    let selected: Vec<_> = (0..limit)
        .map(|index| {
            let position = if limit == 1 {
                0
            } else {
                index * (count - 1) / (limit - 1)
            };
            &frames[position]
        })
        .collect();
    data["frames"] = json!(selected.iter().map(|frame| &frame.uri).collect::<Vec<_>>());
    data["frame_count"] = json!(count);
    data["visual_evidence"] = json!(selected
        .iter()
        .map(|frame| json!({
            "file": frame.uri,
            "label": frame.label,
            "width": data["width"],
            "height": data["height"],
        }))
        .collect::<Vec<_>>());

    let mut result = AgentToolResult::success(summary, data);
    result.ok = response.ok;
    result.warnings = response.warnings;
    result.revision = Some(capture.revision);
    result.artifacts = selected.iter().map(|frame| json!(frame)).collect();
    if capture.requested_live {
        result.warnings.push("The native Agent ran a bounded headless playtest because a live runtime is unavailable through this tool.".into());
    }
    if !current {
        result.warnings.push(
            "The document changed during capture. Review this replay, then capture the current revision before claiming verification.".into(),
        );
    }
    result
}
