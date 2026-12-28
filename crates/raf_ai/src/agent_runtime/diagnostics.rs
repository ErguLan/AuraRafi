//! Bounded, redacted diagnostics for one Agent run.
//!
//! Only structural metadata is retained: provider/model identity, turn and
//! tool counts, the last finish reason and short anomaly excerpts. Credentials
//! and full provider payloads are never stored.

use serde_json::{json, Value};

const MAX_ANOMALIES: usize = 4;
const MAX_ERRORS: usize = 3;
const MAX_TEXT_CHARS: usize = 240;

#[derive(Debug, Clone, Default)]
pub(super) struct RunDiagnostics {
    provider: String,
    model: String,
    turns: usize,
    tool_calls: usize,
    finish_reason: Option<String>,
    text_tool_call_anomalies: Vec<String>,
    http_errors: Vec<String>,
    turn_started_ms: Option<u128>,
    last_turn_ms: Option<u128>,
}

impl RunDiagnostics {
    pub(super) fn begin(&mut self, provider: &str, model: &str) {
        *self = Self::default();
        self.provider = provider.trim().to_string();
        self.model = model.trim().to_string();
    }

    pub(super) fn start_turn(&mut self) {
        self.turns = self.turns.saturating_add(1);
        self.turn_started_ms = Some(now_millis());
    }

    pub(super) fn tool_call(&mut self) {
        self.tool_calls = self.tool_calls.saturating_add(1);
    }

    pub(super) fn finish_turn(&mut self, finish_reason: Option<&str>, had_tool_calls: bool) {
        if let Some(reason) = finish_reason {
            self.finish_reason = Some(reason.chars().take(48).collect());
        }
        if let Some(started) = self.turn_started_ms.take() {
            self.last_turn_ms = Some(now_millis().saturating_sub(started));
        }
        if had_tool_calls && self.finish_reason.is_none() {
            self.finish_reason = Some("tool_calls".to_string());
        }
    }

    pub(super) fn record_anomaly(&mut self, detail: impl Into<String>) {
        let bounded: String = detail.into().chars().take(MAX_TEXT_CHARS).collect();
        if self.text_tool_call_anomalies.len() >= MAX_ANOMALIES {
            self.text_tool_call_anomalies.remove(0);
        }
        self.text_tool_call_anomalies.push(bounded);
    }

    pub(super) fn record_http_error(&mut self, error: &str) {
        let bounded: String = error.chars().take(MAX_TEXT_CHARS).collect();
        if self.http_errors.len() >= MAX_ERRORS {
            self.http_errors.remove(0);
        }
        self.http_errors.push(bounded);
    }

    pub(super) fn snapshot(&self) -> Value {
        json!({
            "provider": self.provider,
            "model": self.model,
            "turns": self.turns,
            "tool_calls": self.tool_calls,
            "finish_reason": self.finish_reason,
            "text_tool_call_anomalies": self.text_tool_call_anomalies,
            "http_errors": self.http_errors,
            "last_turn_ms": self.last_turn_ms,
        })
    }
}

fn now_millis() -> u128 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}
