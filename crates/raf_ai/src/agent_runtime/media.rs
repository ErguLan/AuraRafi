use std::path::Path;

use serde_json::{json, Value};

use crate::chat::MessageRole;
use crate::chat_media::{image_part, ChatImage, ImageDelivery, ImageDeliveryState as State};
use crate::openai_client::OpenAiMessage;

const MAX_ENCODED_MEDIA_BYTES: usize = 50 * 1024 * 1024;
pub(super) type PreparedDelivery = (MessageRole, ImageDelivery);

pub(super) fn prepare_media(
    messages: &mut Vec<OpenAiMessage>,
    root: Option<&Path>,
    user_images: Option<(usize, Vec<ChatImage>)>,
    evidence: Vec<ChatImage>,
    supports_images: bool,
    limit: Option<usize>,
) -> Vec<PreparedDelivery> {
    let mut bytes_left = MAX_ENCODED_MEDIA_BYTES;
    let mut receipts = Vec::new();
    let mut encode = |images: Vec<ChatImage>,
                      parts: &mut Vec<Value>,
                      label: &str,
                      source: MessageRole,
                      limit: Option<usize>| {
        for (index, image) in images.into_iter().enumerate() {
            let token = crate::chat_media::reference_token(&image.file);
            let reference = format!("{label} {} {token} ({})", index + 1, image.file);
            let state = if !supports_images {
                State::TextOnly
            } else if limit.is_some_and(|limit| index >= limit) || bytes_left == 0 {
                State::Limited
            } else if let Some(part) = root.and_then(|root| image_part(root, &image).ok()) {
                let bytes = part
                    .pointer("/image_url/url")
                    .and_then(Value::as_str)
                    .map_or(0, str::len);
                if bytes > bytes_left {
                    State::Limited
                } else {
                    bytes_left -= bytes;
                    parts.push(json!({"type":"text", "text":reference}));
                    parts.push(part);
                    State::Sent
                }
            } else {
                State::Unreadable
            };
            if state != State::Sent {
                parts.push(json!({
                    "type":"text",
                    "text":format!("{reference} — visible_to_model: false ({state:?}). Tell the user if their request requires seeing this image.")
                }));
            }
            receipts.push((source, ImageDelivery { image, state }));
        }
    };
    if let Some((index, images)) = user_images {
        let message = &mut messages[index];
        let mut parts = vec![json!({"type":"text", "text":message.content.as_str().unwrap_or("")})];
        encode(
            images,
            &mut parts,
            "Image / Imagen",
            MessageRole::User,
            limit,
        );
        message.content = message_content(parts);
    }
    if !evidence.is_empty() {
        let mut parts = vec![
            json!({"type":"text", "text":"Tool evidence. Use only images actually delivered for visual claims."}),
        ];
        encode(evidence, &mut parts, "Evidence", MessageRole::Tool, None);
        messages.push(OpenAiMessage {
            role: "user".into(),
            content: message_content(parts),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            reasoning: None,
            reasoning_details: Vec::new(),
            finish_reason: None,
        });
    }
    receipts
}

fn message_content(parts: Vec<Value>) -> Value {
    if parts.iter().any(|part| part["type"] == "image_url") {
        Value::Array(parts)
    } else {
        Value::String(
            parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}

pub(super) fn retry_with_fewer_images(
    error: &str,
    messages: &mut [OpenAiMessage],
    receipts: &mut [PreparedDelivery],
) -> bool {
    let error = error.to_ascii_lowercase();
    let count_rejection = [
        "too many images",
        "maximum number of images",
        "image count limit",
        "at most one image",
        "only one image",
        "supports a single image",
    ]
    .iter()
    .any(|phrase| error.contains(phrase));
    let sent = receipts
        .iter()
        .filter(|(_, receipt)| receipt.state == State::Sent)
        .count();
    if !count_rejection || sent == 0 {
        return false;
    }
    let keep = if error.contains("one image") || error.contains("single image") {
        sent.saturating_sub(1).min(1)
    } else if sent <= 4 {
        sent - 1
    } else {
        sent / 2
    };
    let mut count = 0;
    for message in messages {
        let Value::Array(parts) = &mut message.content else {
            continue;
        };
        for part in parts.iter_mut().filter(|part| part["type"] == "image_url") {
            if count >= keep {
                *part =
                    json!({"type":"text", "text":"[image omitted: provider image count limit]"});
            }
            count += 1;
        }
        message.content = message_content(std::mem::take(parts));
    }
    for (_, receipt) in receipts
        .iter_mut()
        .filter(|(_, receipt)| receipt.state == State::Sent)
        .skip(keep)
    {
        receipt.state = State::Limited;
    }
    true
}

pub(super) fn review_deliveries(data: &Value) -> Vec<ImageDelivery> {
    if !matches!(data["status"].as_str(), Some("reviewed" | "unstructured")) {
        return Vec::new();
    }
    data["images"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| {
            Some(ImageDelivery {
                image: ChatImage {
                    file: file.as_str()?.into(),
                    width: 0,
                    height: 0,
                },
                state: State::Sent,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_provider_count_retry_updates_only_omitted_images() {
        let mut messages = Vec::new();
        let images = (0..6)
            .map(|index| ChatImage {
                file: format!("frame-{index}.png"),
                width: 1,
                height: 1,
            })
            .collect();
        let mut receipts = prepare_media(&mut messages, None, None, images, false, None);
        assert!(messages[0]
            .content
            .as_str()
            .unwrap()
            .contains("visible_to_model: false"));
        assert!(receipts
            .iter()
            .all(|(role, item)| *role == MessageRole::Tool && item.state == State::TextOnly));
        for (_, item) in &mut receipts {
            item.state = State::Sent;
        }
        messages[0].content = Value::Array(vec![json!({"type":"image_url"}); 6]);
        assert!(!retry_with_fewer_images(
            "invalid image format",
            &mut messages,
            &mut receipts
        ));
        assert!(retry_with_fewer_images(
            "only one image supported",
            &mut messages,
            &mut receipts
        ));
        assert_eq!(receipts[0].1.state, State::Sent);
        assert!(receipts[1..]
            .iter()
            .all(|(_, item)| item.state == State::Limited));
        assert_eq!(
            messages[0]
                .content
                .as_array()
                .unwrap()
                .iter()
                .filter(|part| part["type"] == "image_url")
                .count(),
            1
        );
    }
}
