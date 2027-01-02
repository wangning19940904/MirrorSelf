//! From stored lists to the index: which agent owns each file, the messages
//! in each transcript, and how each memory entry changed over time.
//!
//! The result depends only on the set of lists and decisions, never on the
//! order they were processed in, so a rebuild reproduces it. Two rules keep
//! it so: every version of a transcript that a later one does not continue
//! is read, oldest first, and when two files hold the same message the one
//! with the smaller path keeps it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{bail, Context, Result};
use chrono::DateTime;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::decisions::Decisions;
use super::parse::{self, FileCtx, Parsed};
use super::secrets::redact;
use super::store::{index_list, read_file};
use super::{check_id, Area, BundleList, Place, FORMAT};
use crate::ids::{fingerprint, stable_id};
use crate::importers::files::{
    clean_line, file_stem, first_heading, front_matter_value, split_front_matter, truncate_chars, MAX_TEXT_CHARS, MAX_TITLE_CHARS,
};
use crate::pipeline::Processor;
use crate::sources::{generic_file_kind, GlobalCtx, RawCtx, KIND_FILE_TEXT};
use crate::time::utc_string;
use crate::vault::Vault;

/// Covers the parsers and the removal of credentials as well: bump it when
/// the output of any of them changes, and every transcript is read again.
pub(super) const INDEX: Processor = Processor { name: "agents.index", version: "1.0.0" };

/// Files whose name marks them as written for the agent by its user.
const INSTRUCTIONS: &[&str] = &["CLAUDE.md", "AGENTS.md", "GEMINI.md"];

// ---- lists ----------------------------------------------------------------

/// The `agents.bundle` processor.
pub(super) fn load_list(conn: &Connection, ctx: &RawCtx<'_>, content: &[u8]) -> Result<Value> {
    let list: BundleList = serde_json::from_slice(content).context("not an agent list")?;
    if list.format != FORMAT {
        bail!("agent list format {} is not supported", list.format);
    }
    check_id(&list.agent.id)?;
    index_list(conn, ctx.raw_id, &ctx.meta.received_at, &list)?;
    Ok(json!({ "agent": list.agent.id, "files": list.files.len() }))
}

pub(super) fn clear_lists(conn: &Connection, _processor: &str) -> Result<()> {
    conn.execute_batch("DELETE FROM agent_files; DELETE FROM agent_bundles;")?;
    Ok(())
}

// ---- what each agent holds ------------------------------------------------

struct List {
    raw_id: String,
    agent: String,
    app: String,
    name: Option<String>,
    note: Option<String>,
    taken_utc: String,
    offset: i32,
    received_at: String,
    format: Option<String>,
    complete: Vec<Option<String>>,
}

#[derive(Clone)]
struct Version {
    sha256: String,
    bytes: i64,
    chunks: Vec<String>,
}

/// Every version of one file under `conversations/`.
struct History {
    /// In the order they were last seen.
    versions: Vec<Version>,
    /// Offset of the place it was first imported, for times given in UTC.
    offset: i32,
    format: Option<String>,
}

struct Revision {
    version: Version,
    seen_from: String,
    seen_to: String,
    forgotten_by: Option<String>,
}

/// (project, path inside it)
type EntryKey = (Option<String>, String);

#[derive(Default)]
struct Agent {
    app: String,
    name: Option<String>,
    note: Option<String>,
    first_seen: String,
    last_seen: String,
    transcripts: BTreeMap<String, History>,
    memory: BTreeMap<EntryKey, Vec<Revision>>,
}

fn read_lists(conn: &Connection) -> Result<Vec<List>> {
    let mut stmt = conn.prepare(
        "SELECT raw_id, agent_id, app, name, note, taken_at, taken_utc, received_at, conversations_format, memory_complete
         FROM agent_bundles ORDER BY taken_utc, received_at, raw_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let taken_at: String = r.get(5)?;
        out.push(List {
            raw_id: r.get(0)?,
            agent: r.get(1)?,
            app: r.get(2)?,
            name: r.get(3)?,
            note: r.get(4)?,
            taken_utc: r.get(6)?,
            offset: DateTime::parse_from_rfc3339(&taken_at)?.offset().local_minus_utc(),
            received_at: r.get(7)?,
            format: r.get(8)?,
            complete: serde_json::from_str(&r.get::<_, String>(9)?)?,
        });
    }
    Ok(out)
}

/// Replays the lists, oldest first, into what each agent holds.
fn replay(conn: &Connection, lists: &[List], decisions: &Decisions) -> Result<BTreeMap<String, Agent>> {
    let mut agents: BTreeMap<String, Agent> = BTreeMap::new();
    let mut files = conn.prepare("SELECT path, sha256, bytes, chunks FROM agent_files WHERE bundle_id = ?1 ORDER BY path")?;
    for l in lists {
        // Owner → the projects this list covers completely, and its memory.
        let mut complete: BTreeMap<&str, BTreeSet<&Option<String>>> = BTreeMap::new();
        for p in &l.complete {
            let owner = decisions.owner(&l.agent, p.as_deref());
            if !decisions.gone(owner, &l.received_at) {
                complete.entry(owner).or_default().insert(p);
            }
        }
        let mut present: HashSet<(String, EntryKey)> = HashSet::new();
        let mut owners: BTreeSet<String> = complete.keys().map(|o| o.to_string()).collect();

        let mut rows = files.query([&l.raw_id])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(0)?;
            let Some(place) = Place::parse(&path) else { continue };
            let owner = decisions.owner(&l.agent, place.project.as_deref());
            if decisions.gone(owner, &l.received_at) {
                continue;
            }
            let version = Version { sha256: r.get(1)?, bytes: r.get(2)?, chunks: serde_json::from_str(&r.get::<_, String>(3)?)? };
            owners.insert(owner.to_string());
            let agent = agents.entry(owner.to_string()).or_default();
            if place.area == Area::Conversations {
                let h = agent.transcripts.entry(path).or_insert_with(|| History { versions: Vec::new(), offset: l.offset, format: None });
                h.versions.retain(|v| v.sha256 != version.sha256);
                h.versions.push(version);
                h.format = l.format.clone().or(h.format.take());
            } else {
                let key = (place.project, place.rest);
                let revisions = agent.memory.entry(key.clone()).or_default();
                match revisions.last_mut() {
                    Some(r) if r.version.sha256 == version.sha256 && r.forgotten_by.is_none() => r.seen_to.clone_from(&l.taken_utc),
                    _ => revisions.push(Revision {
                        version,
                        seen_from: l.taken_utc.clone(),
                        seen_to: l.taken_utc.clone(),
                        forgotten_by: None,
                    }),
                }
                present.insert((owner.to_string(), key));
            }
        }

        for owner in owners {
            let agent = agents.entry(owner.clone()).or_default();
            if agent.first_seen.is_empty() {
                agent.first_seen.clone_from(&l.taken_utc);
            }
            agent.last_seen.clone_from(&l.taken_utc);
            agent.app.clone_from(&l.app);
            // A project split off has its own id and not its old agent's name.
            if owner == l.agent {
                agent.name.clone_from(&l.name);
                agent.note.clone_from(&l.note);
            }
            let Some(covered) = complete.get(owner.as_str()) else { continue };
            for (key, revisions) in &mut agent.memory {
                let last = revisions.last_mut().expect("an entry has a revision");
                if covered.contains(&key.0) && last.forgotten_by.is_none() && !present.contains(&(owner.clone(), key.clone())) {
                    last.forgotten_by = Some(l.taken_utc.clone());
                }
            }
        }
    }
    for agent in agents.values_mut() {
        for h in agent.transcripts.values_mut() {
            let all = h.versions.clone();
            h.versions.retain(|v| !all.iter().any(|o| o.chunks.len() > v.chunks.len() && o.chunks.starts_with(&v.chunks)));
        }
    }
    Ok(agents)
}

// ---- the stage ------------------------------------------------------------

/// The `agents.index` stage. Reads only the transcripts that changed.
pub(super) fn run(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    let decisions = Decisions::read(conn)?;
    let lists = read_lists(conn)?;
    let mut parts = vec![INDEX.version];
    let decided = decisions.fingerprint();
    parts.push(&decided);
    parts.extend(lists.iter().map(|l| l.raw_id.as_str()));
    let key = fingerprint(&parts);
    let built: Option<String> = conn.query_row("SELECT key FROM agent_index", [], |r| r.get(0)).optional()?;
    let mut read = 0u64;
    if built.as_deref() != Some(key.as_str()) {
        let agents = replay(conn, &lists, &decisions)?;
        let known: Vec<String> = conn.prepare("SELECT id FROM agents ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in known.iter().filter(|id| !agents.contains_key(*id)) {
            clear_agent(conn, id)?;
            conn.execute("DELETE FROM agents WHERE id = ?1", [id])?;
        }
        for (id, agent) in &agents {
            write_agent(conn, id, agent, decisions.share(id))?;
            read += write_transcripts(conn, ctx.vault, id, agent)?;
            write_memory(conn, ctx.vault, id, agent)?;
        }
        conn.execute("DELETE FROM agent_index", [])?;
        conn.execute("INSERT INTO agent_index (key) VALUES (?1)", [&key])?;
    }
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0));
    Ok(json!({
        "agents": count("SELECT count(*) FROM agents")?,
        "sessions": count("SELECT count(*) FROM agent_sessions")?,
        "messages": count("SELECT count(*) FROM agent_messages")?,
        "memory": count("SELECT count(*) FROM agent_memory WHERE current = 1")?,
        "transcripts_read": read,
        "unread": count("SELECT count(*) FROM agent_paths WHERE error IS NOT NULL")?,
    }))
}

fn clear_agent(conn: &Connection, id: &str) -> Result<()> {
    for table in ["agent_messages", "agent_sessions", "agent_memory", "agent_paths"] {
        conn.execute(&format!("DELETE FROM {table} WHERE agent_id = ?1"), [id])?;
    }
    Ok(())
}

fn write_agent(conn: &Connection, id: &str, a: &Agent, share: &str) -> Result<()> {
    let newest = a.transcripts.values().filter_map(|h| h.versions.last());
    let current = a.memory.values().filter_map(|r| r.last()).filter(|r| r.forgotten_by.is_none()).map(|r| &r.version);
    let (files, bytes) = newest.chain(current).fold((0i64, 0i64), |(n, b), v| (n + 1, b + v.bytes));
    conn.execute(
        "INSERT OR REPLACE INTO agents (id, app, name, note, share, first_seen, last_seen, files, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![id, a.app, a.name.as_deref().unwrap_or(id), a.note, share, a.first_seen, a.last_seen, files, bytes],
    )?;
    Ok(())
}

const SIDECAR: &str = ".meta.json";

/// The sidecar that belongs to a subagent's transcript.
fn sidecar<'a>(agent: &'a Agent, path: &str) -> Option<&'a Version> {
    let stem = path.strip_suffix(".jsonl").filter(|p| p.contains("/subagents/"))?;
    agent.transcripts.get(&format!("{stem}{SIDECAR}"))?.versions.last()
}

fn write_transcripts(conn: &Connection, vault: &Vault, id: &str, agent: &Agent) -> Result<u64> {
    let is_sidecar = |p: &str| p.ends_with(SIDECAR) && p.contains("/subagents/");
    let mut stored: BTreeMap<String, String> = conn
        .prepare("SELECT path, plan FROM agent_paths WHERE agent_id = ?1")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // A file that left (a project was split off) may have owned messages
    // another file holds too; start this agent over.
    if stored.keys().any(|p| p.starts_with("conversations/") && !agent.transcripts.contains_key(p)) {
        clear_agent(conn, id)?;
        stored.clear();
    }
    let mut read = 0;
    for (path, h) in agent.transcripts.iter().filter(|(p, _)| !is_sidecar(p)) {
        let side = sidecar(agent, path);
        let offset = h.offset.to_string();
        let mut plan = vec![INDEX.version, &offset, h.format.as_deref().unwrap_or(""), side.map_or("", |v| &v.sha256)];
        plan.extend(h.versions.iter().map(|v| v.sha256.as_str()));
        let plan = fingerprint(&plan);
        if stored.get(path) == Some(&plan) {
            continue;
        }
        read += 1;
        conn.execute("DELETE FROM agent_messages WHERE agent_id = ?1 AND path = ?2", [id, path])?;
        conn.execute("DELETE FROM agent_sessions WHERE agent_id = ?1 AND path = ?2", [id, path])?;
        let meta: Option<Value> = match side {
            Some(v) => read_file(vault, &v.chunks, &v.sha256).ok().and_then(|b| serde_json::from_slice(&b).ok()),
            None => None,
        };
        let ctx = FileCtx { path, sidecar: meta.as_ref() };
        let project = Place::parse(path).and_then(|p| p.project);
        let (mut format, mut error) = (None, None);
        for (n, v) in h.versions.iter().enumerate() {
            let result = match read_file(vault, &v.chunks, &v.sha256) {
                Ok(content) => parse::parse(&content, h.format.as_deref(), &ctx).map(|p| (content, p)),
                Err(e) => Err(format!("{e:#}")),
            };
            match result {
                Ok((content, (f, parsed))) => {
                    (format, error) = (Some(f), None);
                    let file = Stored { agent: id, project: project.as_deref(), path, offset: h.offset, number: n, version: v, format: f };
                    write_parsed(conn, vault, &file, &content, parsed)?;
                }
                Err(e) => error = Some(e),
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO agent_paths (agent_id, path, plan, format, error) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, path, plan, format, error],
        )?;
    }
    if read > 0 {
        finish_sessions(conn, id)?;
    }
    Ok(read)
}

/// One version of one transcript being written.
struct Stored<'a> {
    agent: &'a str,
    project: Option<&'a str>,
    path: &'a str,
    offset: i32,
    number: usize,
    version: &'a Version,
    format: &'a str,
}

fn write_parsed(conn: &Connection, vault: &Vault, f: &Stored<'_>, content: &[u8], parsed: Parsed) -> Result<()> {
    let session_id = |native: &str| stable_id("ases", &[f.agent, native]);
    let mut insert = conn.prepare(
        "INSERT INTO agent_sessions
           (id, agent_id, project, native_id, format, title, tz_offset, parent_session_id, parent_call_id, path, raw_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (id) DO UPDATE SET
           project = excluded.project, format = excluded.format, title = excluded.title, tz_offset = excluded.tz_offset,
           parent_session_id = excluded.parent_session_id, parent_call_id = excluded.parent_call_id,
           path = excluded.path, raw_id = excluded.raw_id
         WHERE excluded.path <= agent_sessions.path",
    )?;
    for s in &parsed.sessions {
        let own = parsed.parts.iter().filter(|p| p.session == s.native).find_map(|p| p.ts.as_ref()?.offset);
        insert.execute(params![
            session_id(&s.native),
            f.agent,
            f.project,
            s.native,
            f.format,
            s.title,
            own.unwrap_or(f.offset),
            s.parent.as_deref().map(session_id),
            s.parent_call,
            f.path,
            f.version.chunks.first()
        ])?;
    }

    // Byte offsets, to name the stored chunk each line starts in.
    let mut line_starts = vec![0usize];
    line_starts.extend(content.iter().enumerate().filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1));
    let mut chunk_ends = Vec::new();
    if let [_, _, ..] = f.version.chunks[..] {
        let mut end = 0;
        for c in &f.version.chunks {
            end += vault.get(c)?.1.len();
            chunk_ends.push(end);
        }
    }
    let chunk_of = |line: u32| {
        let start = line_starts.get(line as usize - 1).copied().unwrap_or(0);
        let i = chunk_ends.partition_point(|end| *end <= start).min(f.version.chunks.len() - 1);
        &f.version.chunks[i]
    };

    let mut insert = conn.prepare(
        "INSERT INTO agent_messages
           (id, session_id, agent_id, native_id, part, ts, author, kind, text, chars, tool, call_id, is_error, pasted,
            model, path, version, line, raw_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
         ON CONFLICT (id) DO UPDATE SET
           ts = excluded.ts, author = excluded.author, kind = excluded.kind, text = excluded.text, chars = excluded.chars,
           tool = excluded.tool, call_id = excluded.call_id, is_error = excluded.is_error, pasted = excluded.pasted,
           model = excluded.model, path = excluded.path, version = excluded.version, line = excluded.line,
           raw_id = excluded.raw_id
         WHERE excluded.path <= agent_messages.path",
    )?;
    let mut seen: HashSet<String> = HashSet::new();
    for p in &parsed.parts {
        let session = session_id(&p.session);
        let (line, part) = (format!("L{}", p.line), p.part.to_string());
        let mut id = stable_id("amsg", &[&session, p.native.as_deref().unwrap_or(&line), &part]);
        if !seen.insert(id.clone()) {
            // The file reuses an id for another message. Keep both.
            id = stable_id("amsg", &[&session, p.native.as_deref().unwrap_or_default(), &line, &part]);
        }
        insert.execute(params![
            id,
            session,
            f.agent,
            p.native,
            p.part,
            p.ts.as_ref().map(|t| &t.utc),
            p.author.as_str(),
            p.kind.as_str(),
            p.text,
            p.chars as i64,
            p.tool,
            p.call_id,
            p.is_error,
            p.pasted,
            p.model,
            f.path,
            f.number as i64,
            p.line,
            chunk_of(p.line)
        ])?;
    }
    Ok(())
}

/// Order, times and counts that need all of a session's messages.
fn finish_sessions(conn: &Connection, agent: &str) -> Result<()> {
    conn.execute(
        "UPDATE agent_messages SET seq = n.seq
         FROM (SELECT id, row_number() OVER (PARTITION BY session_id ORDER BY path, version, line, part, id) AS seq
               FROM agent_messages WHERE agent_id = ?1) AS n
         WHERE agent_messages.id = n.id AND agent_messages.seq != n.seq",
        [agent],
    )?;
    // `messages` counts what was said, not tool traffic; a message split
    // into several parts counts once.
    conn.execute(
        "UPDATE agent_sessions SET
           (started_at, ended_at, messages, human_messages) =
             (SELECT min(ts), max(ts),
                     count(DISTINCT CASE WHEN kind = 'text' AND author IN ('human', 'agent', 'peer', 'unknown')
                                         THEN path || ':' || version || ':' || line END),
                     count(DISTINCT CASE WHEN kind = 'text' AND author = 'human'
                                         THEN path || ':' || version || ':' || line END)
              FROM agent_messages m WHERE m.session_id = agent_sessions.id),
           models = (SELECT json_group_array(model) FROM
                      (SELECT DISTINCT model FROM agent_messages m
                       WHERE m.session_id = agent_sessions.id AND model IS NOT NULL ORDER BY model))
         WHERE agent_id = ?1",
        [agent],
    )?;
    conn.execute(
        "UPDATE agent_sessions SET local_date = date(started_at, tz_offset || ' seconds') WHERE agent_id = ?1",
        [agent],
    )?;
    // A subagent can be started by another subagent: the call says by whom.
    conn.execute(
        "UPDATE agent_sessions SET parent_session_id = coalesce(
           (SELECT m.session_id FROM agent_messages m
            WHERE m.call_id = agent_sessions.parent_call_id AND m.kind = 'tool_call'
              AND m.agent_id = agent_sessions.agent_id AND m.session_id != agent_sessions.id
            ORDER BY m.id LIMIT 1), parent_session_id)
         WHERE agent_id = ?1 AND parent_call_id IS NOT NULL",
        [agent],
    )?;
    Ok(())
}

fn write_memory(conn: &Connection, vault: &Vault, id: &str, agent: &Agent) -> Result<()> {
    conn.execute("DELETE FROM agent_memory WHERE agent_id = ?1", [id])?;
    conn.execute("DELETE FROM agent_paths WHERE agent_id = ?1 AND path LIKE 'memory/%'", [id])?;
    let mut insert = conn.prepare(
        "INSERT INTO agent_memory
           (id, agent_id, project, path, revision, current, kind, title, text, chars, source_updated_at,
            seen_from, seen_to, forgotten_by, raw_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
    )?;
    for ((project, path), revisions) in &agent.memory {
        let name = path.rsplit('/').next().unwrap_or(path);
        let kind = if INSTRUCTIONS.contains(&name) { "instructions" } else { "memory" };
        let mut error = None;
        for (i, r) in revisions.iter().enumerate() {
            let text = match read_file(vault, &r.version.chunks, &r.version.sha256) {
                Ok(b) if b.is_empty() || generic_file_kind(Some(name), &b).0 == KIND_FILE_TEXT => String::from_utf8_lossy(&b).into_owned(),
                Ok(_) => {
                    error = Some("not a text file".to_string());
                    continue;
                }
                Err(e) => {
                    error = Some(format!("{e:#}"));
                    continue;
                }
            };
            let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
            let chars = text.chars().count();
            let text = truncate_chars(redact(&text).into_owned(), MAX_TEXT_CHARS).0;
            let (title, updated) = describe(&text, name);
            let revision = i as i64 + 1;
            insert.execute(params![
                stable_id("amem", &[id, project.as_deref().unwrap_or(""), path, &revision.to_string()]),
                id,
                project,
                path,
                revision,
                i + 1 == revisions.len() && r.forgotten_by.is_none(),
                kind,
                title,
                text,
                chars as i64,
                updated,
                r.seen_from,
                r.seen_to,
                r.forgotten_by,
                r.version.chunks.first()
            ])?;
        }
        if error.is_some() {
            let full = Place { area: Area::Memory, project: project.clone(), rest: path.clone() }.path();
            conn.execute(
                "INSERT OR REPLACE INTO agent_paths (agent_id, path, plan, error) VALUES (?1, ?2, '', ?3)",
                params![id, full, error],
            )?;
        }
    }
    Ok(())
}

/// A memory file's title and the time it says it was last changed.
fn describe(text: &str, name: &str) -> (String, Option<String>) {
    let (front, body) = split_front_matter(text).unwrap_or(("", text));
    let title = front_matter_value(front, &["title"])
        .or_else(|| front_matter_value(front, &["name"]))
        .or_else(|| first_heading(body))
        .map(|t| clean_line(&t, MAX_TITLE_CHARS))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| file_stem(name));
    let updated = front_matter_value(front, &["updated", "modified", "lastmod"])
        .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| utc_string(&t));
    (title, updated)
}

/// The `agents.search` stage: what the user shares joins the search index.
pub(super) fn search_rows(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    conn.execute("DELETE FROM search_fts WHERE kind IN ('agent_message', 'agent_memory')", [])?;
    let messages = conn.execute(
        "INSERT INTO search_fts (kind, ref_id, local_date, title, body)
           SELECT 'agent_message', m.id, date(m.ts, s.tz_offset || ' seconds'),
                  m.agent_id || coalesce(' · ' || s.project, ''), coalesce(s.title, '') || char(10) || m.text
           FROM agent_messages m JOIN agents a ON a.id = m.agent_id JOIN agent_sessions s ON s.id = m.session_id
           WHERE a.share = 'all' AND m.kind = 'text' AND m.author IN ('human', 'agent', 'peer', 'unknown')
           ORDER BY m.id",
        [],
    )?;
    let memory = conn.execute(
        "INSERT INTO search_fts (kind, ref_id, local_date, title, body)
           SELECT 'agent_memory', m.id, NULL, m.agent_id || coalesce(' · ' || m.project, ''),
                  m.title || char(10) || m.text
           FROM agent_memory m JOIN agents a ON a.id = m.agent_id
           WHERE a.share IN ('memory', 'all') AND m.current = 1
           ORDER BY m.id",
        [],
    )?;
    Ok(json!({ "messages": messages, "memory": memory }))
}
