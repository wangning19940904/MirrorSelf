//! Codex transcripts (`rollout-*.jsonl`).
//!
//! `response_item` rows hold what went to and came from the model. Their
//! `user` role mixes what the person typed with context Codex adds, so each
//! text is compared with the person's messages as Codex records them: a
//! completed `UserMessage` item, or a `user_message` event in older files.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{block_text, input_text, lines, stamp, Author, FileCtx, Kind, Parsed, Part, Session};

pub(super) fn parse(content: &[u8], ctx: &FileCtx<'_>) -> Parsed {
    let rows: Vec<(usize, Value)> =
        lines(content).filter_map(|(n, l)| serde_json::from_slice(l).ok().map(|v| (n, v))).collect();

    let meta = rows.iter().find(|(_, r)| r["type"] == "session_meta").map_or(&Value::Null, |(_, r)| &r["payload"]);
    let session = meta["id"].as_str().unwrap_or(ctx.path).to_string();
    let parent = meta["source"]["subagent"]["thread_spawn"]["parent_thread_id"].as_str().map(str::to_string);
    // A thread another agent or a schedule started has no person typing in it.
    let typist = match meta["thread_source"].as_str() {
        _ if parent.is_some() => Author::Peer,
        None | Some("user") => Author::Human,
        Some("subagent") => Author::Peer,
        Some(_) => Author::Harness,
    };

    let mut typed: HashSet<&str> = HashSet::new();
    let mut marked = false;
    for (_, r) in &rows {
        let p = &r["payload"];
        if p["type"] == "item_completed" {
            marked = true;
            if p["item"]["type"] == "UserMessage" {
                typed.extend(p["item"]["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).map(str::trim));
            }
        } else if r["type"] == "event_msg" && p["type"] == "user_message" {
            marked = true;
            typed.extend(p["message"].as_str().map(str::trim));
        }
    }
    typed.remove("");

    let mut out = Parsed {
        sessions: vec![Session { native: session.clone(), parent, ..Session::default() }],
        parts: Vec::new(),
    };
    let mut model: Option<String> = None;
    let mut tools: HashMap<String, String> = HashMap::new();
    for (n, r) in &rows {
        let p = &r["payload"];
        let kind = p["type"].as_str().unwrap_or_default();
        let new = |author, kind, text: &str| Part::new(&session, *n, author, kind, text);
        let mut parts: Vec<Part> = Vec::new();
        match r["type"].as_str() {
            Some("turn_context") => {
                model = p["model"].as_str().map(str::to_string).or(model);
                continue;
            }
            Some("compacted") => {
                if let Some(t) = p["message"].as_str().filter(|t| !t.trim().is_empty()) {
                    parts.push(new(Author::Harness, Kind::Summary, t));
                }
            }
            Some("response_item") => match kind {
                "message" => {
                    let blocks = p["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                    let is_typed = |b: &Value| b["text"].as_str().is_some_and(|t| typed.contains(t.trim()));
                    let role = p["role"].as_str().unwrap_or_default();
                    let sender = |mine: bool| match role {
                        "assistant" => Author::Agent,
                        "user" if mine => typist,
                        "user" if !marked => Author::Unknown,
                        _ => Author::Harness,
                    };
                    let any_typed = blocks.iter().any(is_typed);
                    for b in blocks {
                        match b["text"].as_str() {
                            Some(t) if !t.trim().is_empty() => parts.push(new(sender(is_typed(b)), Kind::Text, t)),
                            Some(_) => {}
                            None => parts.push(new(sender(any_typed), Kind::Attachment, "")),
                        }
                    }
                }
                "reasoning" => {
                    // The full text is encrypted; a summary may not be.
                    let text = block_text(&p["summary"]);
                    if !text.trim().is_empty() {
                        parts.push(new(Author::Agent, Kind::Reasoning, &text));
                    }
                }
                _ if kind.ends_with("_call") => {
                    let id = p["call_id"].as_str().or(p["id"].as_str());
                    let name = p["name"].as_str().unwrap_or(kind.trim_end_matches("_call"));
                    if let Some(id) = id {
                        tools.insert(id.to_string(), name.to_string());
                    }
                    let input = ["arguments", "input", "action"].iter().map(|k| &p[*k]).find(|v| !v.is_null()).unwrap_or(&Value::Null);
                    parts.push(Part {
                        tool: Some(name.to_string()),
                        call_id: id.map(str::to_string),
                        ..new(Author::Agent, Kind::ToolCall, &input_text(input))
                    });
                }
                _ if kind.ends_with("_output") => {
                    let id = p["call_id"].as_str();
                    let output = if p["output"].is_null() { &p["tools"] } else { &p["output"] };
                    parts.push(Part {
                        tool: id.and_then(|i| tools.get(i).cloned()),
                        call_id: id.map(str::to_string),
                        ..new(Author::Tool, Kind::ToolResult, &block_text(output))
                    });
                }
                _ => {}
            },
            _ => continue,
        }
        let ts = r["timestamp"].as_str().and_then(stamp);
        for (i, mut part) in parts.into_iter().enumerate() {
            part.part = i as u32;
            part.native = p["id"].as_str().map(str::to_string);
            part.ts.clone_from(&ts);
            if part.author == Author::Agent {
                part.model.clone_from(&model);
            }
            out.parts.push(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn who(rows: &[Value]) -> Vec<(&'static str, String)> {
        let text = rows.iter().map(|r| r.to_string() + "\n").collect::<String>();
        let parsed = parse(text.as_bytes(), &FileCtx { path: "conversations/x.jsonl", sidecar: None });
        parsed.parts.into_iter().map(|p| (p.author.as_str(), p.text)).collect()
    }

    fn user(text: &str) -> Value {
        json!({ "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": text }] } })
    }

    fn typed(text: &str) -> Value {
        json!({ "type": "event_msg", "payload": { "type": "item_completed", "item": { "type": "UserMessage", "content": [{ "type": "text", "text": text }] } } })
    }

    fn meta(extra: Value) -> Value {
        let mut payload = json!({ "id": "s" });
        payload.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({ "type": "session_meta", "payload": payload })
    }

    #[test]
    fn only_recorded_user_messages_are_human() {
        let rows = [meta(json!({})), user("<environment_context>"), user("hello "), typed("hello")];
        assert_eq!(who(&rows), [("harness", "<environment_context>".into()), ("human", "hello ".into())]);
        // No record of user messages at all: nobody can tell.
        assert_eq!(who(&[meta(json!({})), user("hello")]), [("unknown", "hello".into())]);
        // The older event.
        let old = json!({ "type": "event_msg", "payload": { "type": "user_message", "message": "hello" } });
        assert_eq!(who(&[meta(json!({})), old, user("hello")]), [("human", "hello".into())]);
    }

    #[test]
    fn threads_nobody_typed_in_have_no_human() {
        for (extra, author) in [
            (json!({ "thread_source": "user" }), "human"),
            (json!({ "thread_source": "subagent" }), "peer"),
            (json!({ "thread_source": "automation" }), "harness"),
            (json!({ "source": { "subagent": { "thread_spawn": { "parent_thread_id": "p" } } } }), "peer"),
        ] {
            assert_eq!(who(&[meta(extra.clone()), typed("go"), user("go")]), [(author, "go".into())], "{extra}");
        }
    }
}
