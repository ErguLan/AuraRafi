//! Select provider context without rewriting the user's transcript.
//!
//! By default every stored message is sent: the harness imposes no local
//! history ceiling. Compaction only runs when the user explicitly enables it
//! in the optional harness settings.

use super::state::HistoryCompaction;
use crate::chat::{ChatMessage, MessageRole};

const HISTORICAL_USER_MESSAGES: usize = 8;

/// Returns the message indices to send to the provider. With `None` every
/// message is included in order (no local byte/message cap).
pub(super) fn provider_history(
    messages: &[ChatMessage],
    compaction: Option<&HistoryCompaction>,
) -> Vec<usize> {
    let Some(compaction) = compaction else {
        return (0..messages.len()).collect();
    };
    let max_bytes = compaction.max_bytes.max(1);
    let max_messages = compaction.max_messages.max(1);
    let mut bytes = 0usize;
    let mut start = messages.len();
    let mut cursor = messages.len();
    while cursor > 0 {
        let end = cursor;
        cursor -= 1;
        // Assistant calls and their following tool results are one exchange.
        while cursor > 0 && messages[cursor].role == MessageRole::Tool {
            cursor -= 1;
        }
        let group_bytes = messages[cursor..end]
            .iter()
            .map(payload_bytes)
            .sum::<usize>();
        if start != messages.len()
            && (bytes.saturating_add(group_bytes) > max_bytes
                || messages.len() - cursor > max_messages)
        {
            break;
        }
        bytes = bytes.saturating_add(group_bytes);
        start = cursor;
    }
    let mut indices = Vec::new();
    if start > 0 && messages[0].role == MessageRole::System {
        indices.push(0);
    }
    let historic: Vec<_> = messages[..start]
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == MessageRole::User)
        .map(|(index, _)| index)
        .collect();
    if let Some(first) = historic.first() {
        indices.push(*first);
        let tail = historic
            .len()
            .saturating_sub(HISTORICAL_USER_MESSAGES)
            .max(1);
        indices.extend_from_slice(&historic[tail..]);
    }
    indices.extend(start..messages.len());
    indices
}

fn payload_bytes(message: &ChatMessage) -> usize {
    message.content.len()
        + message
            .tool_calls
            .as_ref()
            .map_or(0, |calls| calls.to_string().len())
        + message.reasoning.as_ref().map_or(0, |reasoning| {
            reasoning.text.len()
                + reasoning
                    .details
                    .iter()
                    .map(|detail| detail.to_string().len())
                    .sum::<usize>()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_history_keeps_every_message_without_local_limits() {
        let mut messages = Vec::new();
        messages.push(ChatMessage::system("contract"));
        for index in 0..140 {
            messages.push(ChatMessage::user(&format!("turn {index}")));
            let mut tool = ChatMessage::assistant(&"x".repeat(4_000));
            tool.role = MessageRole::Tool;
            messages.push(tool);
        }
        let history = provider_history(&messages, None);
        assert_eq!(history.len(), messages.len());
        assert_eq!(history.first(), Some(&0));
        assert_eq!(history.last(), Some(&(messages.len() - 1)));
    }

    #[test]
    fn optional_compaction_keeps_the_brief_and_complete_recent_tool_exchanges() {
        let compaction = HistoryCompaction {
            max_bytes: 4,
            max_messages: 4,
        };
        let mut result = ChatMessage::assistant(&"x".repeat(3));
        result.role = MessageRole::Tool;
        let history = [
            ChatMessage::system("contract"),
            ChatMessage::user("build a parkour"),
            ChatMessage::assistant("older tool call"),
            result.clone(),
            ChatMessage::assistant("latest tool call"),
            result,
        ];
        let indices = provider_history(&history, Some(&compaction));
        assert_eq!(indices.first(), Some(&0));
        assert!(indices.contains(&5));
        assert!(!indices.contains(&2));
    }
}
