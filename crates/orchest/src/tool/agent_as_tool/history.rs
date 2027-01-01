//! A fork inherits complete conversational turns, never parent instructions.
use crate::model::{ContentBlock, Message, Role};
use std::collections::HashSet;

fn has_result(message: &Message) -> bool {
    message
        .content
        .iter()
        .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
}

fn has_call(message: &Message) -> bool {
    message
        .content
        .iter()
        .any(|b| matches!(b, ContentBlock::ToolUse { .. }))
}

// The projection normally coalesces all results into one User message.
// Accept split result messages too, but fail closed on partial/duplicate IDs.
fn complete(call: &Message, results: &[Message]) -> bool {
    if call.role != Role::Assistant || has_result(call) {
        return false;
    }
    let mut pending = HashSet::new();
    for block in &call.content {
        if let ContentBlock::ToolUse { id, .. } = block {
            if id.is_empty() || !pending.insert(id) {
                return false;
            }
        }
    }
    for result in results {
        if !matches!(result.role, Role::User | Role::Tool) {
            return false;
        }
        for block in &result.content {
            match block {
                ContentBlock::ToolResult { tool_use_id, .. } if pending.remove(tool_use_id) => (),
                _ => return false,
            }
        }
    }
    pending.is_empty()
}

pub(super) fn inherit(history: &[Message], depth: usize) -> Vec<Message> {
    // During sequential execution some siblings may already have returned.
    // Remove that entire in-flight group before applying the depth limit.
    let mut end = history.len();
    let mut results = end;
    while results > 0 && has_result(&history[results - 1]) {
        results -= 1;
    }
    if results > 0 {
        let call = &history[results - 1];
        if has_call(call) && !complete(call, &history[results..]) {
            end = results - 1;
        }
    }

    let window = &history[end.saturating_sub(depth)..end];
    let mut messages = Vec::new();
    let mut i = 0;
    while i < window.len() {
        let start = i;
        let first = &window[i];
        i += 1;
        if has_call(first) {
            while i < window.len() && has_result(&window[i]) {
                i += 1;
            }
            if !complete(first, &window[start + 1..i]) {
                continue;
            }
        } else if !matches!(first.role, Role::User | Role::Assistant) || has_result(first) {
            continue;
        }
        let group = &window[start..i];
        if !group
            .iter()
            .flat_map(|m| &m.content)
            .any(|b| matches!(b, ContentBlock::MidConvSystem(_)))
        {
            messages.extend_from_slice(group);
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn call(id: &str) -> ContentBlock {
        ContentBlock::ToolUse {
            id: id.into(),
            name: "read".into(),
            input: json!({}),
        }
    }
    fn result(id: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: id.into(),
                content: json!(1),
            }],
        }
    }
    #[test]
    fn parallel_group_is_atomic_at_both_boundaries() {
        let mut history = vec![
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text("keep".into())],
            },
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text("mixed".into()), call("a"), call("b")],
            },
            result("b"),
        ];
        assert_eq!(inherit(&history, 1), history[..1]);
        history.push(result("a"));
        assert!(inherit(&history, 2).is_empty());
        assert_eq!(inherit(&history, 3), history[1..]);
        history.push(Message {
            role: Role::Assistant,
            content: vec![call("child")],
        });
        assert_eq!(inherit(&history, 3), history[1..4]);
    }

    #[test]
    fn malformed_results_and_private_instructions_are_not_inherited() {
        for ids in [["a", "a"], ["a", "unknown"]] {
            let history = vec![
                Message {
                    role: Role::System,
                    content: vec![ContentBlock::Text("parent".into())],
                },
                Message {
                    role: Role::Assistant,
                    content: vec![call("a"), call("b")],
                },
                result(ids[0]),
                result(ids[1]),
                Message {
                    role: Role::User,
                    content: vec![ContentBlock::MidConvSystem("private".into())],
                },
            ];
            assert!(inherit(&history, 10).is_empty());
        }
    }
}
