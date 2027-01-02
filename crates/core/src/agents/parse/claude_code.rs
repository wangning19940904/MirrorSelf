//! Claude Code transcripts: `<session>.jsonl`, and one file per subagent in
//! `<session>/subagents/` with a `.meta.json` naming the call that started it.
//!
//! Most rows are bookkeeping (attachments, request logs, snapshots). Only
//! `user`, `assistant` and `custom-title` rows are read.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use super::{block_text, input_text, lines, stamp, user_text, Author, FileCtx, Kind, Parsed, Part, Session};

/// Enough of a row to decide whether to read the rest.
#[derive(Deserialize)]
struct Head<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<std::borrow::Cow<'a, str>>,
}

pub(super) fn parse(content: &[u8], ctx: &FileCtx<'_>) -> Parsed {
    let is_subagent = ctx.path.contains("/subagents/");
    let mut out = Parsed::default();
    let mut titles: HashMap<String, String> = HashMap::new();
    // Call id → tool name, to name the tool on its result.
    let mut tools: HashMap<String, String> = HashMap::new();
    let mut briefed = false;

    for (n, line) in lines(content) {
        let Ok(head) = serde_json::from_slice::<Head<'_>>(line) else { continue };
        let kind = head.kind.as_deref().unwrap_or_default();
        if !matches!(kind, "user" | "assistant" | "custom-title") {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else { continue };
        let Some(top) = row["sessionId"].as_str() else { continue };
        if kind == "custom-title" {
            if let Some(t) = row["customTitle"].as_str() {
                titles.insert(top.to_string(), t.to_string());
            }
            continue;
        }
        let session = match row["agentId"].as_str() {
            Some(agent) if is_subagent => format!("{top}/{agent}"),
            _ => top.to_string(),
        };
        if !out.sessions.iter().any(|s| s.native == session) {
            let sub = session != top;
            let side = |k: &str| ctx.sidecar.filter(|_| sub).and_then(|m| m[k].as_str()).map(str::to_string);
            out.sessions.push(Session {
                native: session.clone(),
                title: side("description"),
                parent: sub.then(|| top.to_string()),
                parent_call: side("toolUseId"),
            });
        }

        let message = &row["message"];
        let model = message["model"].as_str();
        let text_block;
        let blocks: &[Value] = match &message["content"] {
            Value::String(s) => {
                text_block = [serde_json::json!({ "type": "text", "text": s })];
                &text_block
            }
            Value::Array(a) => a,
            _ => continue,
        };
        let sender = if kind == "assistant" {
            // Messages the product writes in the agent's place, such as an API error.
            if model == Some("<synthetic>") { Author::Harness } else { Author::Agent }
        } else {
            sender(&row, is_subagent && !briefed)
        };
        let compacted = row["isCompactSummary"].as_bool() == Some(true);

        let mut parts: Vec<Part> = Vec::new();
        for b in blocks {
            let block = b["type"].as_str().unwrap_or_default();
            let new = |author, kind, text: &str| Part::new(&session, n, author, kind, text);
            match block {
                "text" => {
                    let text = b["text"].as_str().unwrap_or_default();
                    if compacted {
                        parts.push(new(Author::Harness, Kind::Summary, text));
                    } else if kind == "user" {
                        briefed = true;
                        parts.extend(user_text(&session, n, sender, text));
                    } else if !text.trim().is_empty() {
                        parts.push(new(sender, Kind::Text, text));
                    }
                }
                "thinking" => {
                    // Often only a signature is stored.
                    let text = b["thinking"].as_str().unwrap_or_default();
                    if !text.trim().is_empty() {
                        parts.push(new(Author::Agent, Kind::Reasoning, text));
                    }
                }
                "tool_use" | "server_tool_use" => {
                    let (id, name) = (b["id"].as_str(), b["name"].as_str());
                    if let (Some(id), Some(name)) = (id, name) {
                        tools.insert(id.to_string(), name.to_string());
                    }
                    parts.push(Part {
                        tool: name.map(str::to_string),
                        call_id: id.map(str::to_string),
                        ..new(Author::Agent, Kind::ToolCall, &input_text(&b["input"]))
                    });
                }
                "image" | "document" => parts.push(new(sender, Kind::Attachment, "")),
                _ if block.ends_with("tool_result") => {
                    let id = b["tool_use_id"].as_str();
                    parts.push(Part {
                        tool: id.and_then(|i| tools.get(i).cloned()),
                        call_id: id.map(str::to_string),
                        is_error: Some(b["is_error"].as_bool().unwrap_or(false)),
                        ..new(Author::Tool, Kind::ToolResult, &block_text(&b["content"]))
                    });
                }
                _ => {}
            }
        }
        let ts = row["timestamp"].as_str().and_then(stamp);
        let native = row["uuid"].as_str();
        for (i, mut p) in parts.into_iter().enumerate() {
            p.part = i as u32;
            p.native = native.map(str::to_string);
            p.ts.clone_from(&ts);
            if kind == "assistant" {
                p.model = model.filter(|m| *m != "<synthetic>").map(str::to_string);
            }
            out.parts.push(p);
        }
    }
    for s in out.sessions.iter_mut().filter(|s| s.parent.is_none()) {
        s.title = titles.remove(&s.native);
    }
    out
}

/// Who sent a `user` row. `first` is the opening message of a subagent's
/// file: the brief from the agent that started it.
fn sender(row: &Value, first: bool) -> Author {
    let origin = row["origin"]["kind"].as_str();
    let turn = row["turnOrigin"].as_str();
    let injected = row["isMeta"].as_bool() == Some(true);
    if !injected && (origin == Some("human") || turn == Some("human")) {
        Author::Human
    } else if matches!(origin, Some("peer" | "coordinator")) || (first && !injected) {
        Author::Peer
    } else if injected || origin.is_some() || turn.is_some() {
        Author::Harness
    } else {
        Author::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_sender_needs_a_marker() {
        for (row, first, who) in [
            (json!({ "turnOrigin": "human" }), false, Author::Human),
            (json!({ "origin": { "kind": "human" } }), false, Author::Human),
            (json!({ "turnOrigin": "human", "isMeta": true }), false, Author::Harness),
            (json!({ "origin": { "kind": "peer" }, "isMeta": true }), false, Author::Peer),
            (json!({ "origin": { "kind": "task-notification" } }), false, Author::Harness),
            (json!({ "turnOrigin": "auto_continuation" }), false, Author::Harness),
            (json!({ "isMeta": true }), true, Author::Harness),
            (json!({}), true, Author::Peer),
            (json!({}), false, Author::Unknown),
        ] {
            assert_eq!(sender(&row, first), who, "{row}");
        }
    }
}
