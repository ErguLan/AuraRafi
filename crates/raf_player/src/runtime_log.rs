//! Bounded structured runtime log shared by the shell and the inline console.
//!
//! Script, preparation and world messages all arrive as `RuntimeDiagnostic`
//! values. This buffer never invents a second logging pipeline; it only keeps
//! a display-sized window over the diagnostics the runtime already emits.

use raf_runtime::wire::{RuntimeDiagnostic, RuntimeDiagnosticSeverity};
use std::collections::VecDeque;

/// Default number of retained lines for the inline console.
pub const RUNTIME_LOG_CAPACITY: usize = 256;
const MESSAGE_LIMIT: usize = 4096;

/// Which entries the inline console is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuntimeLogFilter {
    #[default]
    All,
    Scripts,
    Errors,
}

impl RuntimeLogFilter {
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "runtime.console.filter_all",
            Self::Scripts => "runtime.console.filter_scripts",
            Self::Errors => "runtime.console.filter_errors",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Scripts => "scripts",
            Self::Errors => "errors",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "all" => Some(Self::All),
            "scripts" => Some(Self::Scripts),
            "errors" => Some(Self::Errors),
            _ => None,
        }
    }
}

/// Visible console surface state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuntimeConsolePresentation {
    /// Hidden; only the header badge and shell button remain.
    #[default]
    Closed,
    /// A single-line strip at the bottom of the window.
    Strip,
    /// The full drawer with the entry list and filters.
    Open,
}

/// One display-ready runtime line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLogEntry {
    pub at_ms: u64,
    pub level: RuntimeDiagnosticSeverity,
    pub source: String,
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
}

impl RuntimeLogEntry {
    pub fn is_script(&self) -> bool {
        self.code.starts_with("runtime.script.")
            || self.source.ends_with(".rhai")
            || self.source.ends_with(".wasm")
            || self.source.starts_with("session:")
    }

    pub fn is_error(&self) -> bool {
        self.level == RuntimeDiagnosticSeverity::Error
    }

    pub fn time_label(&self) -> String {
        let total = self.at_ms / 1000;
        let minutes = total / 60;
        let seconds = total % 60;
        format!("{minutes:02}:{seconds:02}")
    }

    pub fn line_for_clipboard(&self) -> String {
        let mut line = format!(
            "{} {:?} {}: {}",
            self.time_label(),
            self.level,
            self.source,
            self.message
        );
        if let Some(detail) = self.detail.as_deref().filter(|detail| !detail.is_empty()) {
            line.push_str(" · ");
            line.push_str(detail);
        }
        line
    }
}

/// Bounded, chronological runtime log.
#[derive(Debug, Default)]
pub struct RuntimeLogBuffer {
    entries: VecDeque<RuntimeLogEntry>,
    capacity: usize,
    revision: u64,
}

impl RuntimeLogBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            capacity: capacity.max(1),
            revision: 0,
        }
    }

    pub fn push(&mut self, diagnostic: RuntimeDiagnostic, fallback_at_ms: u64) {
        let mut message = diagnostic.message.replace('\n', " ").replace('\r', " ");
        if message.len() > MESSAGE_LIMIT {
            let mut end = MESSAGE_LIMIT;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
        }
        let entry = RuntimeLogEntry {
            at_ms: if diagnostic.at_ms > 0 {
                diagnostic.at_ms
            } else {
                fallback_at_ms
            },
            level: diagnostic.severity,
            source: if diagnostic.source.is_empty() {
                "runtime".into()
            } else {
                diagnostic.source
            },
            code: diagnostic.code,
            message,
            detail: diagnostic.detail,
        };
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn error_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_error()).count()
    }

    pub fn warning_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.level == RuntimeDiagnosticSeverity::Warning)
            .count()
    }

    pub fn script_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.is_script())
            .count()
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.error_count(),
            self.warning_count(),
            self.script_count(),
        )
    }

    pub fn visible(&self, filter: RuntimeLogFilter) -> Vec<&RuntimeLogEntry> {
        self.entries
            .iter()
            .filter(|entry| match filter {
                RuntimeLogFilter::All => true,
                RuntimeLogFilter::Scripts => entry.is_script(),
                RuntimeLogFilter::Errors => entry.is_error(),
            })
            .collect()
    }

    pub fn visible_tail(&self, filter: RuntimeLogFilter, limit: usize) -> Vec<&RuntimeLogEntry> {
        let mut visible = self.visible(filter);
        if visible.len() > limit {
            visible.drain(..visible.len() - limit);
        }
        visible
    }

    /// Owned tail for surface builders that outlive the buffer borrow.
    pub fn tail(&self, filter: RuntimeLogFilter, limit: usize) -> Vec<RuntimeLogEntry> {
        self.visible_tail(filter, limit)
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn format_for_clipboard(&self) -> String {
        let mut text = String::new();
        for entry in &self.entries {
            text.push_str(&entry.line_for_clipboard());
            text.push('\n');
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(
        level: RuntimeDiagnosticSeverity,
        source: &str,
        message: &str,
    ) -> RuntimeDiagnostic {
        RuntimeDiagnostic::new("runtime.script.log", level, source, message)
    }

    #[test]
    fn buffer_is_bounded_and_keeps_chronological_order() {
        let mut buffer = RuntimeLogBuffer::new(3);
        for index in 0..5 {
            buffer.push(
                diagnostic(
                    RuntimeDiagnosticSeverity::Info,
                    "player.rhai",
                    &format!("line {index}"),
                ),
                0,
            );
        }
        let messages: Vec<_> = buffer
            .visible(RuntimeLogFilter::All)
            .into_iter()
            .map(|entry| entry.message.as_str())
            .collect();
        assert_eq!(messages, vec!["line 2", "line 3", "line 4"]);
        assert_eq!(buffer.len(), 3);
    }

    #[test]
    fn filters_separate_script_output_from_errors() {
        let mut buffer = RuntimeLogBuffer::new(16);
        buffer.push(
            diagnostic(RuntimeDiagnosticSeverity::Info, "player.rhai", "started"),
            10,
        );
        buffer.push(
            diagnostic(RuntimeDiagnosticSeverity::Warning, "player.rhai", "slow"),
            20,
        );
        buffer.push(
            RuntimeDiagnostic::error("runtime.error", "runtime", "gpu lost"),
            30,
        );
        assert_eq!(buffer.script_count(), 2);
        assert_eq!(buffer.error_count(), 1);
        assert_eq!(
            buffer.visible(RuntimeLogFilter::Scripts).len(),
            2,
            "script files are selected by source, not only by code"
        );
        assert_eq!(buffer.visible(RuntimeLogFilter::Errors).len(), 1);
    }

    #[test]
    fn clipboard_lines_include_time_source_and_detail() {
        let mut buffer = RuntimeLogBuffer::new(4);
        let event = RuntimeDiagnostic::error("runtime.script.error", "player.rhai", "boom")
            .detail("owner 2 / on_update")
            .at_ms(65_000);
        buffer.push(event, 0);
        let text = buffer.format_for_clipboard();
        assert!(text.contains("01:05"));
        assert!(text.contains("player.rhai: boom"));
        assert!(text.contains("owner 2 / on_update"));
    }
}
