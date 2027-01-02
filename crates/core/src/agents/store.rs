//! Putting bundles into the vault, and taking an agent out of it again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;

use super::decisions::{self, Decisions, OP_DELETE, OP_RESTORE, OP_SHARE, OP_SPLIT, SHARE_LEVELS};
use super::files::{self, Bundle, Bundles};
use super::{check_id, query, Area, BundleList, FileEntry, Place, FORMAT, KIND_FILE, KIND_LIST, SOURCE_NAME};
use crate::crypto::sha256_hex;
use crate::error::{conflict, invalid, not_found};
use crate::pipeline;
use crate::sources::{generic_file_kind, Unpacked};
use crate::time::now_utc_precise;
use crate::vault::{RawMeta, Vault};
use crate::App;

/// `ImportSpec::unpack`: an uploaded or imported zip.
pub(super) fn unpack(app: &App, _name: Option<&str>, content: &[u8]) -> Result<Vec<Unpacked>> {
    import(app, &files::from_zip(content)?)
}

/// Stores every bundle. Checks all of them first, so a refused one leaves
/// nothing behind.
pub fn import(app: &App, bundles: &Bundles<'_>) -> Result<Vec<Unpacked>> {
    let (conn, vault) = (app.conn(), app.vault());
    // After the index was deleted, the vault still knows earlier imports
    // and decisions.
    pipeline::register_vault_objects(conn, vault)?;
    decisions::catch_up(conn, vault)?;
    let decisions = Decisions::read(conn)?;
    for b in &bundles.list {
        check_taken_at(b)?;
        let keeps_something = b.files.keys().any(|p| !decisions.blocked(owner_of(&decisions, &b.agent.id, p)))
            || b.memory_complete.iter().any(|p| !decisions.blocked(decisions.owner(&b.agent.id, p.as_deref())));
        if !keeps_something {
            return Err(conflict(format!(
                "agent '{0}' was deleted; run `mirrorself agents restore {0}` to allow importing it again",
                b.agent.id
            )));
        }
    }
    bundles.list.iter().map(|b| import_one(conn, vault, &decisions, bundles, b)).collect()
}

/// The agent a listed path belongs to.
pub(super) fn owner_of<'a>(decisions: &'a Decisions, agent: &'a str, path: &str) -> &'a str {
    let project = Place::parse(path).and_then(|p| p.project);
    decisions.owner(agent, project.as_deref())
}

fn check_taken_at(b: &Bundle) -> Result<()> {
    let Some(t) = &b.taken_at else { return Ok(()) };
    let at = DateTime::parse_from_rfc3339(t)
        .map_err(|_| invalid(format!("agent '{}': taken_at '{t}' must look like 2027-01-02T10:00:00+08:00", b.agent.id)))?;
    // A date in the future would stay "the newest" whatever is imported next.
    if at.with_timezone(&Utc) > Utc::now() + Duration::days(1) {
        return Err(invalid(format!("agent '{}': taken_at '{t}' is in the future", b.agent.id)));
    }
    Ok(())
}

fn import_one(conn: &Connection, vault: &Vault, decisions: &Decisions, bundles: &Bundles<'_>, b: &Bundle) -> Result<Unpacked> {
    let known = Known::read(conn, vault, &b.agent.id)?;
    let (mut entries, mut new, mut grown, mut skipped, mut stored) = (Vec::new(), 0u64, 0u64, 0u64, 0u64);
    for (path, origin) in &b.files {
        if decisions.blocked(owner_of(decisions, &b.agent.id, path)) {
            skipped += 1;
            continue;
        }
        let content = bundles.read(origin)?;
        let sha256 = sha256_hex(&content);
        let old = known.files.get(path);
        let chunks = match old {
            Some(o) if o.sha256 == sha256 => o.chunks.clone(),
            // Transcripts grow by appending: keep what is stored, add the tail.
            Some(o) if o.bytes > 0 && content.len() as u64 > o.bytes && sha256_hex(&content[..o.bytes as usize]) == o.sha256 => {
                let tail = &content[o.bytes as usize..];
                grown += 1;
                stored += tail.len() as u64;
                let mut chunks = o.chunks.clone();
                chunks.push(put_file(conn, vault, path, tail)?);
                chunks
            }
            _ => {
                new += 1;
                stored += content.len() as u64;
                vec![put_file(conn, vault, path, &content)?]
            }
        };
        entries.push(FileEntry { path: path.clone(), bytes: content.len() as u64, sha256, chunks });
    }
    let mut list = BundleList {
        format: FORMAT,
        agent: b.agent.clone(),
        taken_at: b.taken_at.clone().unwrap_or_else(|| Local::now().to_rfc3339_opts(SecondsFormat::Micros, false)),
        conversations_format: b.conversations_format.clone(),
        memory_complete: b
            .memory_complete
            .iter()
            .filter(|p| !decisions.blocked(decisions.owner(&b.agent.id, p.as_deref())))
            .cloned()
            .collect(),
        files: entries,
    };
    let detail = |changed: bool| {
        json!({
            "agent": b.agent.id, "changed": changed, "files": b.files.len() as u64 - skipped, "new_files": new,
            "grown_files": grown, "stored_bytes": stored, "ignored_files": b.ignored, "deleted_files_skipped": skipped,
        })
    };
    if let Some((raw_id, last)) = &known.newest {
        // The same files again: nothing happened, so nothing is recorded.
        let taken_at = std::mem::replace(&mut list.taken_at, last.taken_at.clone());
        if list == *last {
            return Ok(Unpacked { raw_id: raw_id.clone(), created: false, detail: detail(false) });
        }
        list.taken_at = taken_at;
    }
    let (raw_id, created) = put_list(conn, vault, &list, now_utc_precise())?;
    Ok(Unpacked { raw_id, created, detail: detail(true) })
}

fn put(conn: &Connection, vault: &Vault, meta: RawMeta, content: &[u8]) -> Result<(String, bool)> {
    let put = vault.put(&meta, content)?;
    if put.created {
        pipeline::insert_raw(conn, vault, &put.id, &meta)?;
    }
    Ok((put.id, put.created))
}

fn put_file(conn: &Connection, vault: &Vault, path: &str, content: &[u8]) -> Result<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let meta = RawMeta {
        source: SOURCE_NAME.into(),
        kind: KIND_FILE.into(),
        mime: generic_file_kind(Some(name), content).1.into(),
        name: Some(name.into()),
        // No agent here: another agent may hold the same bytes.
        origin_ref: None,
        received_at: now_utc_precise(),
        bytes: content.len() as u64,
        lang: None,
    };
    Ok(put(conn, vault, meta, content)?.0)
}

fn put_list(conn: &Connection, vault: &Vault, list: &BundleList, received_at: String) -> Result<(String, bool)> {
    let bytes = serde_json::to_vec(list)?;
    let meta = RawMeta {
        source: SOURCE_NAME.into(),
        kind: KIND_LIST.into(),
        mime: "application/json".into(),
        name: None,
        origin_ref: Some(format!("agent={}", list.agent.id)),
        received_at,
        bytes: bytes.len() as u64,
        lang: None,
    };
    put(conn, vault, meta, &bytes)
}

/// Every stored list with its raw id and arrival time, oldest first.
fn stored_lists(conn: &Connection, vault: &Vault) -> Result<Vec<(String, String, BundleList)>> {
    let ids: Vec<(String, String)> = conn
        .prepare("SELECT id, received_at FROM raw_objects WHERE kind = ?1 ORDER BY received_at, id")?
        .query_map([KIND_LIST], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    ids.into_iter()
        .map(|(id, at)| {
            let list = serde_json::from_slice(&vault.get(&id)?.1).with_context(|| format!("agent list {id}"))?;
            Ok((id, at, list))
        })
        .collect()
}

/// What earlier imports of one agent stored.
struct Known {
    /// The newest version of each path ever listed.
    files: BTreeMap<String, FileEntry>,
    newest: Option<(String, BundleList)>,
}

impl Known {
    /// Reads the lists from the vault, not the index: the last import may
    /// not be processed yet (`--no-process`).
    fn read(conn: &Connection, vault: &Vault, agent: &str) -> Result<Self> {
        let origin = format!("agent={agent}");
        let ids: Vec<String> = conn
            .prepare("SELECT id FROM raw_objects WHERE kind = ?1 AND origin_ref = ?2 ORDER BY received_at, id")?
            .query_map([KIND_LIST, &origin], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Self { files: BTreeMap::new(), newest: None };
        for id in ids {
            let list: BundleList = serde_json::from_slice(&vault.get(&id)?.1).with_context(|| format!("agent list {id}"))?;
            out.files.extend(list.files.iter().map(|f| (f.path.clone(), f.clone())));
            out.newest = Some((id, list));
        }
        Ok(out)
    }
}

/// A listed file's bytes, checked against the list.
pub(super) fn read_file(vault: &Vault, chunks: &[String], sha256: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for c in chunks {
        out.extend_from_slice(&vault.get(c)?.1);
    }
    if sha256_hex(&out) != sha256 {
        anyhow::bail!("the stored parts do not add up to the listed file");
    }
    Ok(out)
}

// ---- managing -------------------------------------------------------------

/// Sets what other agents may read: `none`, `memory` or `all`.
pub fn share(app: &App, agent: &str, level: &str) -> Result<Value> {
    if !SHARE_LEVELS.contains(&level) {
        return Err(invalid(format!("share level '{level}' must be one of {}", SHARE_LEVELS.join(", "))));
    }
    query::require(app.conn(), agent)?;
    decisions::record(app, OP_SHARE, agent, json!({ "level": level }))?;
    app.process(false)?;
    query::show(app.conn(), agent, None)
}

/// Makes a project an agent of its own, now and in later imports.
pub fn split(app: &App, agent: &str, project: &str, to: &str) -> Result<Value> {
    let conn = app.conn();
    query::require(conn, agent)?;
    check_id(to)?;
    let project = query::resolve_project(conn, agent, project)?;
    let decisions = Decisions::read(conn)?;
    let taken = query::exists(conn, to)? || decisions.is_split_target(to) || decisions.blocked(to) || to == agent;
    if taken {
        return Err(conflict(format!("agent id '{to}' is already in use")));
    }
    decisions::record(app, OP_SPLIT, agent, json!({ "project": project, "to": to }))?;
    app.process(false)?;
    query::show(conn, to, None)
}

/// Deletes everything stored for an agent, for good, and refuses later
/// imports of it until [`restore`].
///
/// The decision is stored first. If this is interrupted, the index already
/// ignores the agent's files, and running it again finishes the job.
pub fn delete(app: &App, agent: &str) -> Result<Value> {
    let (conn, vault) = (app.conn(), app.vault());
    check_id(agent)?;
    let before = Decisions::read(conn)?;
    if !query::exists(conn, agent)? && !before.blocked(agent) {
        return Err(query::no_agent(agent));
    }
    decisions::record(app, OP_DELETE, agent, json!({}))?;
    let decisions = Decisions::read(conn)?;
    // Overwrite what is removed from the index, not just unlink it.
    conn.query_row("PRAGMA secure_delete = ON", [], |_| Ok(())).optional()?;

    // Lists are immutable: one that names the agent's files is replaced by
    // one without them, with the original's arrival time.
    let mut kept_chunks = BTreeSet::new();
    let mut dropped_files = BTreeSet::new();
    for (raw_id, received_at, list) in stored_lists(conn, vault)? {
        let id = list.agent.id.clone();
        let mine = |project: Option<&str>| decisions.owner(&id, project) == agent && decisions.gone(agent, &received_at);
        let mut rest = list.clone();
        rest.files.retain(|f| !mine(Place::parse(&f.path).and_then(|p| p.project).as_deref()));
        rest.memory_complete.retain(|p| !mine(p.as_deref()));
        if rest != list {
            dropped_files.extend(list.files.iter().filter(|f| !rest.files.contains(f)).map(|f| f.path.clone()));
            if !rest.files.is_empty() || !rest.memory_complete.is_empty() {
                put_list(conn, vault, &rest, received_at)?;
            }
            forget(conn, vault, &raw_id)?;
        }
        kept_chunks.extend(rest.files.into_iter().flat_map(|f| f.chunks));
    }

    let stored: Vec<(String, i64)> = conn
        .prepare("SELECT id, bytes FROM raw_objects WHERE kind = ?1 ORDER BY id")?
        .query_map([KIND_FILE], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let (mut objects, mut bytes) = (0u64, 0i64);
    for (id, size) in stored {
        if !kept_chunks.contains(&id) {
            forget(conn, vault, &id)?;
            objects += 1;
            bytes += size;
        }
    }
    app.process(false)?;
    // Best effort: another open connection can hold the log back.
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(json!({ "agent": agent, "deleted_files": dropped_files.len(), "deleted_objects": objects, "deleted_bytes": bytes }))
}

/// Removes one raw object from the index and then from the vault. In that
/// order, an interruption leaves an object that the next `process`
/// registers again, never a row whose object is missing.
fn forget(conn: &Connection, vault: &Vault, raw_id: &str) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for sql in [
        "DELETE FROM agent_files WHERE bundle_id = ?1",
        "DELETE FROM agent_bundles WHERE raw_id = ?1",
        "DELETE FROM processor_runs WHERE raw_id = ?1",
        "DELETE FROM raw_objects WHERE id = ?1",
    ] {
        tx.execute(sql, [raw_id])?;
    }
    tx.commit()?;
    vault.delete(raw_id)
}

/// Allows importing a deleted agent again. What was deleted stays deleted.
pub fn restore(app: &App, agent: &str) -> Result<Value> {
    if !Decisions::read(app.conn())?.blocked(agent) {
        return Err(not_found(format!("agent '{agent}' is not deleted")));
    }
    decisions::record(app, OP_RESTORE, agent, json!({}))?;
    app.process(false)?;
    Ok(json!({ "agent": agent, "restored": true }))
}

/// Writes an agent as a bundle that can be imported again: the newest
/// version of every transcript, and the memory it has now.
pub fn export(app: &App, agent: &str, out: &Path) -> Result<Value> {
    let (conn, vault) = (app.conn(), app.vault());
    let info = query::require(conn, agent)?;
    let decisions = Decisions::read(conn)?;
    let mut lists: Vec<(DateTime<chrono::FixedOffset>, String, BundleList)> = stored_lists(conn, vault)?
        .into_iter()
        .map(|(id, received_at, l)| Ok((DateTime::parse_from_rfc3339(&l.taken_at)?, format!("{received_at} {id}"), l)))
        .collect::<Result<_>>()?;
    lists.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));

    let (mut files, mut taken_at, mut format, mut complete) = (BTreeMap::new(), String::new(), None, BTreeSet::new());
    for (_, order, l) in &lists {
        let received_at = order.split(' ').next().unwrap_or_default();
        let mine = |project: Option<&str>| decisions.owner(&l.agent.id, project) == agent && !decisions.gone(agent, received_at);
        let projects: Vec<_> = l.memory_complete.iter().filter(|p| mine(p.as_deref())).cloned().collect();
        let listed: Vec<_> =
            l.files.iter().filter_map(|f| Some((Place::parse(&f.path)?, f))).filter(|(p, _)| mine(p.project.as_deref())).collect();
        if projects.is_empty() && listed.is_empty() {
            continue;
        }
        // What a complete import lacks, the agent has forgotten.
        files.retain(|_, (p, _): &mut (Place, &FileEntry)| p.area != Area::Memory || !projects.contains(&p.project));
        for (p, f) in listed {
            files.insert(f.path.clone(), (p, f));
        }
        taken_at.clone_from(&l.taken_at);
        format = l.conversations_format.clone().or(format);
        complete.extend(projects);
    }
    let whole = files.values().all(|(p, _)| p.area != Area::Memory || complete.contains(&p.project));

    let mut table = toml::Table::new();
    table.insert("id".into(), agent.into());
    table.insert("app".into(), info.app.clone().into());
    if info.name != agent {
        table.insert("name".into(), info.name.clone().into());
    }
    if let Some(n) = &info.note {
        table.insert("note".into(), n.clone().into());
    }
    let mut manifest = toml::Table::new();
    manifest.insert("format".into(), i64::from(FORMAT).into());
    manifest.insert("taken_at".into(), taken_at.into());
    manifest.insert("agent".into(), table.into());
    if let Some(f) = format {
        manifest.insert("conversations".into(), toml::Table::from_iter([("format".to_string(), f.into())]).into());
    }
    if whole {
        manifest.insert("memory".into(), toml::Table::from_iter([("complete".to_string(), true.into())]).into());
    }

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        // The export is not encrypted.
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(out).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => conflict(format!("{} already exists", out.display())),
        _ => anyhow::Error::new(e).context(format!("creating {}", out.display())),
    })?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    zip.start_file(format!("{agent}/agent.toml"), opts)?;
    zip.write_all(toml::to_string(&manifest)?.as_bytes())?;
    let mut bytes = 0u64;
    for (path, (_, f)) in &files {
        let content = read_file(vault, &f.chunks, &f.sha256).with_context(|| format!("exporting {path}"))?;
        bytes += content.len() as u64;
        zip.start_file(format!("{agent}/{path}"), opts)?;
        zip.write_all(&content)?;
    }
    zip.finish()?.flush()?;
    Ok(json!({ "agent": agent, "path": out.display().to_string(), "files": files.len(), "bytes": bytes }))
}

/// Loads a list into `agent_bundles` and `agent_files`.
pub(super) fn index_list(conn: &Connection, raw_id: &str, received_at: &str, list: &BundleList) -> Result<()> {
    let taken = DateTime::parse_from_rfc3339(&list.taken_at).context("taken_at is not a timestamp")?;
    conn.execute(
        "INSERT OR REPLACE INTO agent_bundles
           (raw_id, agent_id, app, name, note, taken_at, taken_utc, received_at, conversations_format, memory_complete)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            raw_id,
            list.agent.id,
            list.agent.app,
            list.agent.name,
            list.agent.note,
            list.taken_at,
            taken.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Micros, true),
            received_at,
            list.conversations_format,
            serde_json::to_string(&list.memory_complete)?
        ],
    )?;
    let mut insert =
        conn.prepare("INSERT OR REPLACE INTO agent_files (bundle_id, path, bytes, sha256, chunks) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for f in &list.files {
        insert.execute(params![raw_id, f.path, f.bytes as i64, f.sha256, serde_json::to_string(&f.chunks)?])?;
    }
    Ok(())
}
