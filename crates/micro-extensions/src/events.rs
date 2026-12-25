use micro_types::ContentBlock;
use micro_types::Message;
use micro_types::StopReason;
use micro_types::Usage;
use serde_json::json;
use serde_json::Value;

/// A message as an extension handed it back.
pub fn message_from_json(value: &Value) -> Option<Message> {
    let timestamp = || {
        value
            .get("timestamp")
            .and_then(Value::as_i64)
            .unwrap_or_else(micro_types::now_ms)
    };
    let content = || -> Vec<ContentBlock> {
        value
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| blocks.iter().filter_map(content_from_json).collect())
            .unwrap_or_default()
    };

    match value.get("role").and_then(Value::as_str)? {
        "user" => Some(Message::User {
            content: content(),
            timestamp: timestamp(),
        }),
        "assistant" => Some(Message::Assistant(micro_types::AssistantMessage {
            charged: None,
            content: content(),
            provider: text(value, "provider"),
            model: text(value, "model"),
            usage: usage_from_json(value.get("usage")),
            stop_reason: stop_reason_from_json(value.get("stopReason").and_then(Value::as_str)),
            error: value
                .get("errorMessage")
                .and_then(Value::as_str)
                .map(str::to_string),
            timestamp: timestamp(),
        })),
        "toolResult" => Some(Message::ToolResult {
            tool_call_id: value.get("toolCallId")?.as_str()?.to_string(),
            tool_name: value.get("toolName")?.as_str()?.to_string(),
            content: content(),
            is_error: value
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            timestamp: timestamp(),
            nested_calls: None,
            usage: value
                .get("usage")
                .is_some()
                .then(|| usage_from_json(value.get("usage"))),
        }),
        _ => None,
    }
}

/// A content block as an extension handed it back.
pub fn content_from_json(value: &Value) -> Option<ContentBlock> {
    match value.get("type").and_then(Value::as_str)? {
        "text" => Some(ContentBlock::Text {
            text: text(value, "text"),
        }),
        "thinking" if value.get("redacted").and_then(Value::as_bool) == Some(true) => {
            Some(ContentBlock::RedactedThinking {
                data: text(value, "thinkingSignature"),
            })
        }
        "thinking" => Some(ContentBlock::Thinking {
            thinking: text(value, "thinking"),
            signature: value
                .get("thinkingSignature")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        "file" => Some(ContentBlock::File {
            attachment: serde_json::from_value(value.get("attachment")?.clone()).ok()?,
        }),
        "image" => Some(ContentBlock::Image {
            data: text(value, "data"),
            mime_type: text(value, "mimeType"),
        }),
        "toolCall" => Some(ContentBlock::ToolCall {
            id: text(value, "id"),
            name: text(value, "name"),
            arguments: value.get("arguments").cloned().unwrap_or_else(|| json!({})),
            signature: None,
        }),
        _ => None,
    }
}

fn text(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn usage_from_json(value: Option<&Value>) -> Usage {
    let field = |name: &str| {
        value
            .and_then(|value| value.get(name))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    Usage {
        input: field("input"),
        output: field("output"),
        cache_read: field("cacheRead"),
        cache_write: field("cacheWrite"),
    }
}

fn stop_reason_from_json(value: Option<&str>) -> StopReason {
    match value {
        Some("length") => StopReason::Length,
        Some("toolUse") => StopReason::ToolUse,
        Some("error") => StopReason::Error,
        Some("aborted") => StopReason::Aborted,

        _ => StopReason::Stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unrecognized_role_does_not_parse() {
        assert_eq!(message_from_json(&json!({ "role": "system" })), None);
        assert_eq!(message_from_json(&json!({})), None);
    }
}
