//! Reading agents back: for their owner (the `mirrorself agents` commands)
//! and for other agents, who see what is shared and get every text wrapped
//! as untrusted content. Memory in particular is mostly instructions, and
//! they were meant for another agent.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{invalid, not_found};
use crate::query::untrusted;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    Owner,
    /// An MCP or REST client.
    Agent,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct SessionQuery {
    pub id: String,
    /// `said` (default): what people and agents wrote. `all`: also tool
    /// calls and results, reasoning and text the product inserted.
    pub parts: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct MemoryQuery {
    pub agent: String,
    pub project: Option<String>,
    /// Also earlier revisions and entries the agent has forgotten.
    pub history: Option<bool>,
}

pub(super) struct Info {
    pub app: String,
    pub name: String,
    pub note: Option<String>,
}

pub(super) fn no_agent(id: &str) -> anyhow::Error {
    not_found(format!("no agent '{id}' (see `mirrorself agents list`)"))
}

pub(super) fn exists(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM agents WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

pub(super) fn require(conn: &Connection, id: &str) -> Result<Info> {
    conn.query_row("SELECT app, name, note FROM agents WHERE id = ?1", [id], |r| {
        Ok(Info { app: r.get(0)?, name: r.get(1)?, note: r.get(2)? })
    })
    .optional()?
    .ok_or_else(|| no_agent(id))
}

fn projects(conn: &Connection, agent: &str) -> Result<Vec<String>> {
    Ok(conn
        .prepare(
            "SELECT project FROM agent_sessions WHERE agent_id = ?1 AND project IS NOT NULL
             UNION SELECT project FROM agent_memory WHERE agent_id = ?1 AND project IS NOT NULL ORDER BY 1",
        )?
        .query_map([agent], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// A project by name, or by the end of it: `garden-planner` finds
/// `Projects-garden-planner` when nothing else ends that way.
pub(super) fn resolve_project(conn: &Connection, agent: &str, given: &str) -> Result<String> {
    let all = projects(conn, agent)?;
    if all.iter().any(|p| p == given) {
        return Ok(given.to_string());
    }
    let tail = format!("-{}", given.to_lowercase());
    let close: Vec<&String> =
        all.iter().filter(|p| p.to_lowercase() == given.to_lowercase() || p.to_lowercase().ends_with(&tail)).collect();
    match close[..] {
        [one] => Ok(one.clone()),
        [] if all.is_empty() => Err(not_found(format!("agent '{agent}' has no projects"))),
        [] => Err(not_found(format!("agent '{agent}' has no project '{given}'. It has: {}", all.join(", ")))),
        _ => Err(invalid(format!(
            "'{given}' could be {}",
            close.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(" or ")
        ))),
    }
}

fn rows<P: rusqlite::Params>(conn: &Connection, sql: &str, p: P, f: impl FnMut(&Row<'_>) -> rusqlite::Result<Value>) -> Result<Vec<Value>> {
    Ok(conn.prepare(sql)?.query_map(p, f)?.collect::<rusqlite::Result<_>>()?)
}

/// Every agent with its totals.
pub fn list(conn: &Connection) -> Result<Value> {
    let items = rows(
        conn,
        "SELECT a.id, a.app, a.name, a.share, a.first_seen, a.last_seen, a.files, a.bytes,
                (SELECT count(*) FROM agent_sessions s WHERE s.agent_id = a.id AND s.parent_session_id IS NULL),
                (SELECT count(*) FROM agent_sessions s WHERE s.agent_id = a.id AND s.parent_session_id IS NOT NULL),
                (SELECT count(*) FROM agent_memory m WHERE m.agent_id = a.id AND m.current = 1),
                (SELECT count(*) FROM agent_paths p WHERE p.agent_id = a.id AND p.error IS NOT NULL)
         FROM agents a ORDER BY a.id",
        [],
        |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?, "app": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?,
                "share": r.get::<_, String>(3)?, "first_seen": r.get::<_, String>(4)?, "last_seen": r.get::<_, String>(5)?,
                "files": r.get::<_, i64>(6)?, "bytes": r.get::<_, i64>(7)?, "conversations": r.get::<_, i64>(8)?,
                "subagent_runs": r.get::<_, i64>(9)?, "memory": r.get::<_, i64>(10)?, "unread": r.get::<_, i64>(11)?,
            }))
        },
    )?;
    Ok(json!({ "count": items.len(), "items": items }))
}

/// One agent: totals by project, its latest conversations, unread files.
pub fn show(conn: &Connection, agent: &str, project: Option<&str>) -> Result<Value> {
    let info = require(conn, agent)?;
    let project = project.map(|p| resolve_project(conn, agent, p)).transpose()?;
    let mut out = list(conn)?["items"].as_array().and_then(|a| a.iter().find(|i| i["id"] == agent).cloned()).unwrap_or_default();
    out["note"] = json!(info.note);
    out["projects"] = json!(rows(
        conn,
        "SELECT p.project,
                (SELECT count(*) FROM agent_sessions s WHERE s.agent_id = ?1 AND s.project IS p.project AND s.parent_session_id IS NULL),
                (SELECT count(*) FROM agent_memory m WHERE m.agent_id = ?1 AND m.project IS p.project AND m.current = 1)
         FROM (SELECT project FROM agent_sessions WHERE agent_id = ?1
               UNION SELECT project FROM agent_memory WHERE agent_id = ?1) p
         WHERE ?2 IS NULL OR p.project = ?2
         ORDER BY p.project IS NULL, p.project",
        params![agent, project],
        |r| Ok(json!({ "project": r.get::<_, Option<String>>(0)?, "conversations": r.get::<_, i64>(1)?, "memory": r.get::<_, i64>(2)? })),
    )?);
    out["latest_conversations"] = json!(rows(
        conn,
        "SELECT id, project, title, started_at, local_date, messages, human_messages
         FROM agent_sessions WHERE agent_id = ?1 AND parent_session_id IS NULL AND (?2 IS NULL OR project = ?2)
         ORDER BY started_at DESC, id LIMIT 20",
        params![agent, project],
        |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?, "project": r.get::<_, Option<String>>(1)?, "title": r.get::<_, Option<String>>(2)?,
                "started_at": r.get::<_, Option<String>>(3)?, "local_date": r.get::<_, Option<String>>(4)?,
                "messages": r.get::<_, i64>(5)?, "human_messages": r.get::<_, i64>(6)?,
            }))
        },
    )?);
    out["unread_files"] = json!(unread(conn, agent)?);
    Ok(out)
}

/// Stored files no parser read, with the reason.
pub fn unread(conn: &Connection, agent: &str) -> Result<Vec<Value>> {
    rows(
        conn,
        "SELECT path, error FROM agent_paths WHERE agent_id = ?1 AND error IS NOT NULL ORDER BY path",
        [agent],
        |r| Ok(json!({ "path": r.get::<_, String>(0)?, "reason": r.get::<_, String>(1)? })),
    )
}

/// One conversation. To an agent, one that is not shared does not exist.
pub fn session(conn: &Connection, q: &SessionQuery, viewer: Viewer) -> Result<Value> {
    let all = match q.parts.as_deref() {
        None | Some("said") => false,
        Some("all") => true,
        Some(other) => return Err(invalid(format!("parts '{other}' must be said or all"))),
    };
    let limit = q.limit.unwrap_or(200).clamp(1, 1000);
    let offset = q.offset.unwrap_or(0);
    let head = conn
        .query_row(
            "SELECT s.agent_id, s.project, s.title, s.started_at, s.ended_at, s.tz_offset, s.parent_session_id, s.models,
                    s.messages, s.human_messages, s.raw_id, s.path
             FROM agent_sessions s JOIN agents a ON a.id = s.agent_id
             WHERE s.id = ?1 AND (?2 OR a.share = 'all')",
            params![q.id, viewer == Viewer::Owner],
            |r| {
                Ok(json!({
                    "id": q.id, "agent": r.get::<_, String>(0)?, "project": r.get::<_, Option<String>>(1)?,
                    "title": r.get::<_, Option<String>>(2)?, "started_at": r.get::<_, Option<String>>(3)?,
                    "ended_at": r.get::<_, Option<String>>(4)?, "tz_offset": r.get::<_, Option<i64>>(5)?,
                    "parent_session_id": r.get::<_, Option<String>>(6)?,
                    "models": serde_json::from_str::<Value>(&r.get::<_, String>(7)?).unwrap_or_default(),
                    "messages": r.get::<_, i64>(8)?, "human_messages": r.get::<_, i64>(9)?,
                    "citations": [{ "record_id": q.id, "source": "agent_sessions", "raw_id": r.get::<_, String>(10)? }],
                    "path": r.get::<_, String>(11)?,
                }))
            },
        )
        .optional()?;
    let Some(mut out) = head else {
        let hint = if viewer == Viewer::Owner { "see `mirrorself agents show <agent>`" } else { "or it is not shared" };
        return Err(not_found(format!("no agent conversation '{}' ({hint})", q.id)));
    };
    const FILTER: &str = "session_id = ?1 AND (?2 OR (kind IN ('text', 'attachment') AND author IN ('human', 'agent', 'peer', 'unknown')))";
    let total: i64 = conn.query_row(&format!("SELECT count(*) FROM agent_messages WHERE {FILTER}"), params![q.id, all], |r| r.get(0))?;
    let parts = rows(
        conn,
        &format!(
            "SELECT seq, ts, author, kind, text, chars, tool, is_error, pasted, line FROM agent_messages
             WHERE {FILTER} ORDER BY seq LIMIT ?3 OFFSET ?4"
        ),
        params![q.id, all, limit, offset],
        |r| {
            let (text, chars): (String, i64) = (r.get(4)?, r.get(5)?);
            let mut m = json!({
                "seq": r.get::<_, i64>(0)?, "ts": r.get::<_, Option<String>>(1)?, "author": r.get::<_, String>(2)?,
                "kind": r.get::<_, String>(3)?, "text": text, "line": r.get::<_, i64>(9)?,
            });
            if text.chars().count() < chars as usize && !text.contains("[secret removed]") {
                m["original_chars"] = json!(chars);
            }
            if let Some(tool) = r.get::<_, Option<String>>(6)? {
                m["tool"] = json!(tool);
            }
            if r.get::<_, Option<bool>>(7)? == Some(true) {
                m["is_error"] = json!(true);
            }
            if r.get::<_, bool>(8)? {
                m["pasted"] = json!(true);
            }
            Ok(m)
        },
    )?;
    out["total"] = json!(total);
    out["count"] = json!(parts.len());
    out["subagents"] = json!(rows(
        conn,
        "SELECT id, title, messages FROM agent_sessions WHERE parent_session_id = ?1 ORDER BY started_at, id",
        [&q.id],
        |r| Ok(json!({ "id": r.get::<_, String>(0)?, "title": r.get::<_, Option<String>>(1)?, "messages": r.get::<_, i64>(2)? })),
    )?);
    out["parts"] = json!(parts);
    Ok(match viewer {
        Viewer::Owner => out,
        Viewer::Agent => wrap(out, &["title", "parts", "subagents"]),
    })
}

/// An agent's memory: what it holds now, or every revision.
pub fn memory(conn: &Connection, q: &MemoryQuery, viewer: Viewer) -> Result<Value> {
    if viewer == Viewer::Agent {
        let shared = conn
            .query_row("SELECT 1 FROM agents WHERE id = ?1 AND share IN ('memory', 'all')", [&q.agent], |_| Ok(()))
            .optional()?;
        if shared.is_none() {
            return Err(not_found(format!("no agent '{}', or its memory is not shared", q.agent)));
        }
    }
    require(conn, &q.agent)?;
    let project = q.project.as_deref().map(|p| resolve_project(conn, &q.agent, p)).transpose()?;
    let history = q.history.unwrap_or(false);
    let entries = rows(
        conn,
        "SELECT id, project, path, revision, current, kind, title, text, source_updated_at, seen_from, seen_to, forgotten_by, raw_id
         FROM agent_memory
         WHERE agent_id = ?1 AND (?2 IS NULL OR project = ?2) AND (?3 OR current = 1)
         ORDER BY project IS NOT NULL, project, path, revision",
        params![q.agent, project, history],
        |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?, "project": r.get::<_, Option<String>>(1)?, "path": r.get::<_, String>(2)?,
                "revision": r.get::<_, i64>(3)?, "current": r.get::<_, bool>(4)?, "kind": r.get::<_, String>(5)?,
                "title": r.get::<_, String>(6)?, "text": r.get::<_, String>(7)?,
                "source_updated_at": r.get::<_, Option<String>>(8)?, "seen_from": r.get::<_, String>(9)?,
                "seen_to": r.get::<_, String>(10)?, "forgotten_by": r.get::<_, Option<String>>(11)?,
                "raw_id": r.get::<_, String>(12)?,
            }))
        },
    )?;
    let out = json!({
        "agent": q.agent, "project": project, "history": history, "count": entries.len(),
        "note": "seen_from and seen_to are imports that held this text, not when the agent wrote it.",
        "entries": entries,
    });
    Ok(match viewer {
        Viewer::Owner => out,
        Viewer::Agent => wrap(out, &["entries"]),
    })
}

/// Moves `fields` into one delimited block. They stay JSON inside it, so a
/// message cannot pass itself off as another one by imitating the layout.
fn wrap(mut out: Value, fields: &[&str]) -> Value {
    let inner: serde_json::Map<String, Value> = fields.iter().map(|f| (f.to_string(), out[*f].take())).collect();
    let map = out.as_object_mut().expect("results are objects");
    for f in fields {
        map.remove(*f);
    }
    out["untrusted"] = untrusted(&Value::Object(inner).to_string());
    out
}

/// The shared agents, for `get_overview`.
pub(crate) fn overview(conn: &Connection) -> Result<Vec<Value>> {
    rows(
        conn,
        "SELECT a.id, a.app, a.share,
                (SELECT count(*) FROM v_agent_sessions s WHERE s.agent_id = a.id AND s.parent_session_id IS NULL),
                (SELECT count(*) FROM v_agent_memory m WHERE m.agent_id = a.id AND m.current = 1)
         FROM v_agents a ORDER BY a.id",
        [],
        |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?, "app": r.get::<_, String>(1)?, "share": r.get::<_, String>(2)?,
                "conversations": r.get::<_, i64>(3)?, "memory": r.get::<_, i64>(4)?,
            }))
        },
    )
}
