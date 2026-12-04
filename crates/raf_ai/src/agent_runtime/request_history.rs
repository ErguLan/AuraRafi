//! Select provider context without rewriting the user's transcript.

use crate::chat::{ChatMessage, MessageRole};

const RECENT_PAYLOAD_BYTES: usize = 96 * 1024;
const RECENT_MESSAGES: usize = 96;
const HISTORICAL_USER_MESSAGES: usize = 8;

pub(super) fn provider_history(messages: &[ChatMessage]) -> Vec<usize> {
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
            && (bytes.saturating_add(group_bytes) > RECENT_PAYLOAD_BYTES
                || messages.len() - cursor > RECENT_MESSAGES)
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
    fn compaction_keeps_the_brief_and_complete_recent_tool_exchanges() {
        let mut result = ChatMessage::assistant(&"x".repeat(RECENT_PAYLOAD_BYTES / 2 + 1));
        result.role = MessageRole::Tool;
        let history = [
            ChatMessage::system("contract"),
            ChatMessage::user("build a parkour"),
            ChatMessage::assistant("older tool call"),
            result.clone(),
            ChatMessage::assistant("latest tool call"),
            result,
        ];
        assert_eq!(provider_history(&history), [0, 1, 4, 5]);
    }
}
