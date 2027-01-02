//! Processing pipeline (architecture §5): raw vault → parse → normalize →
//! derive → link → index.
//!
//! Per-object processors run once per raw object and processor version.
//! A processor that also reads data which changes without a new build (the
//! schema packs behind the lab dictionary) has that data's signature in its
//! recorded version, so editing a pack re-runs it like a version bump.
//! Whole-index stages (dedupe, daily metrics, sleep sessions, links, search)
//! run after any per-object output changes. Every run is recorded in
//! `processor_runs`, so each output can be traced to the code that made it.
//!
//! Which processors and stages exist comes from [`crate::sources::SOURCES`];
//! this module only schedules them.

pub(crate) mod alipay;
pub(crate) mod apple_health;
mod dedupe;
mod derive;
pub(crate) mod feishu_calendar;
pub(crate) mod files;
mod link;
pub mod report;
mod sleep;

use std::collections::HashSet;
use std::time::Instant;

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::Value;

use crate::config::Config;
use crate::ids::stable_id;
use crate::labs::Dictionary;
use crate::models::ModelProvider;
use crate::ops;
use crate::sources::{GlobalCtx, GlobalStage, RawCtx, RawProcessor, Source, SOURCES};
use crate::time::now_utc_string;
use crate::vault::{RawMeta, Vault};

#[derive(Debug, Clone, Copy)]
pub struct Processor {
    pub name: &'static str,
    pub version: &'static str,
}

static DEDUPE: GlobalStage = GlobalStage {
    processor: Processor { name: "normalize.dedupe", version: "1.1.0" },
    run: run_dedupe,
};
static DAILY_METRICS: GlobalStage = GlobalStage {
    processor: Processor { name: "derive.daily_metrics", version: "1.0.0" },
    run: run_daily_metrics,
};
static SLEEP_SESSIONS: GlobalStage = GlobalStage {
    processor: Processor { name: "derive.sleep_sessions", version: "1.0.0" },
    run: run_sleep_sessions,
};
static LINK_RULES: GlobalStage = GlobalStage {
    processor: Processor { name: "link.rules", version: "1.1.0" },
    run: run_link_rules,
};
static INDEX_SEARCH: GlobalStage = GlobalStage {
    processor: Processor { name: "index.search", version: "1.1.0" },
    run: run_index_search,
};

fn run_dedupe(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    dedupe::run(conn)
}

fn run_daily_metrics(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    derive::run(conn, &ctx.config.pipeline)
}

fn run_sleep_sessions(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    sleep::run(conn, ctx.run_id)
}

fn run_link_rules(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    link::run(conn)
}

fn run_index_search(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    link::index_search(conn)
}

/// Whole-index stages in the order they run: the built-in ones with each
/// source's additions slotted in around them. A stage comes with the source
/// that registered it; the built-in ones have none.
fn global_stages() -> Vec<(Option<&'static Source>, &'static GlobalStage)> {
    let of = |stages: fn(&'static Source) -> &'static [GlobalStage]| {
        SOURCES.iter().flat_map(move |s| stages(s).iter().map(move |stage| (Some(*s), stage)))
    };
    let mut stages = vec![(None, &DEDUPE)];
    stages.extend(of(|s| s.pre_derive));
    stages.extend([(None, &DAILY_METRICS), (None, &SLEEP_SESSIONS), (None, &LINK_RULES)]);
    stages.extend(of(|s| s.post_link));
    stages.push((None, &INDEX_SEARCH));
    stages.extend(of(|s| s.post_index));
    stages
}

/// A run's id. It does not change with the data a processor reads
/// ([`recorded_version`]): the run of one processor on one object is one
/// row, replaced when it runs again.
pub fn run_id(p: &Processor, raw_id: Option<&str>) -> String {
    stable_id("run", &[p.name, p.version, raw_id.unwrap_or("*")])
}

/// The version recorded with a run, and compared to decide whether it is
/// current: the processor's own, plus the signature of the data and settings
/// it reads when its source names any ([`Source::data`], [`Source::settings`]),
/// as semver build metadata: `1.2.0+packs.3f2a9c1d5e6b`.
fn recorded_version(source: Option<&Source>, p: &Processor, config: &Config, labs: &Dictionary) -> String {
    let read: Vec<String> = source.into_iter().flat_map(|s| [(s.data)(p, labs), (s.settings)(p, config)]).flatten().collect();
    if read.is_empty() {
        p.version.to_string()
    } else {
        format!("{}+{}", p.version, read.join("."))
    }
}

#[derive(Debug, Default, Serialize)]
pub struct ProcessReport {
    pub rebuilt: bool,
    /// Raw objects found in the vault but missing from the index.
    pub registered_from_vault: usize,
    pub runs: Vec<RunReport>,
    pub elapsed_ms: u128,
}

impl ProcessReport {
    pub fn errors(&self) -> impl Iterator<Item = &RunReport> {
        self.runs.iter().filter(|r| r.status != "ok")
    }
}

#[derive(Debug, Serialize)]
pub struct RunReport {
    pub processor: String,
    pub version: String,
    pub raw_id: Option<String>,
    pub status: String,
    pub outputs: Value,
    pub error: Option<String>,
    pub elapsed_ms: u128,
}

pub fn process(
    conn: &Connection,
    vault: &Vault,
    config: &Config,
    models: &dyn ModelProvider,
    labs: &Dictionary,
    rebuild: bool,
) -> Result<ProcessReport> {
    let started = Instant::now();
    let mut report = ProcessReport {
        rebuilt: rebuild,
        ..Default::default()
    };
    if rebuild {
        clear_derived(conn)?;
    }
    report.registered_from_vault = register_vault_objects(conn, vault)?;

    let pending = pending_raw(conn, config, models, labs)?;
    for raw in &pending {
        report.runs.push(run_raw(conn, vault, config, models, labs, raw)?);
    }
    if rebuild || !pending.is_empty() || global_stale(conn, config, labs)? {
        report.runs.extend(run_global(conn, vault, config, labs)?);
    }
    report.elapsed_ms = started.elapsed().as_millis();
    Ok(report)
}

/// Runs the per-object processors on one raw object and no whole-index
/// stage. Only for objects that no stage reads, such as what an agent
/// proposes: [`process`] would recompute every daily metric for them.
pub(crate) fn process_object(
    conn: &Connection,
    vault: &Vault,
    config: &Config,
    models: &dyn ModelProvider,
    labs: &Dictionary,
    raw_id: &str,
    kind: &str,
) -> Result<Vec<RunReport>> {
    let mut reports = Vec::new();
    for (source, p) in SOURCES.iter().flat_map(|s| s.raw.iter().map(move |p| (s, p))) {
        if p.kinds.contains(&kind) && (source.accepts)(config, models, kind) {
            let version = recorded_version(Some(source), &p.processor, config, labs);
            reports.push(run_raw(conn, vault, config, models, labs, &PendingRaw { id: raw_id.into(), processor: p, version })?);
        }
    }
    Ok(reports)
}

pub(crate) fn insert_raw(conn: &Connection, vault: &Vault, id: &str, meta: &RawMeta) -> Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO raw_objects
           (id, source, kind, mime, name, received_at, origin_ref, storage_uri, key_id, bytes, meta)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            id,
            meta.source,
            meta.kind,
            meta.mime,
            meta.name,
            meta.received_at,
            meta.origin_ref,
            vault.storage_uri(),
            vault.key_id(),
            meta.bytes as i64,
            serde_json::to_string(meta)?
        ],
    )?;
    Ok(n > 0)
}

/// Re-registers vault objects the index doesn't know, e.g. after `index.db`
/// was deleted or the vault was synced from another host. Lab review ops
/// (`user_op`) go back into the op log; everything else is a raw object.
fn register_vault_objects(conn: &Connection, vault: &Vault) -> Result<usize> {
    let known: HashSet<String> = conn
        .prepare("SELECT id FROM raw_objects UNION ALL SELECT id FROM ops_log")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut added = 0;
    for id in vault.list_ids()? {
        if known.contains(&id) {
            continue;
        }
        let (meta, content) = vault.get(&id)?;
        if meta.kind == ops::KIND {
            let op: ops::Op = serde_json::from_slice(&content)?;
            ops::insert(conn, &id, &op)?;
        } else if insert_raw(conn, vault, &id, &meta)? {
            added += 1;
        }
    }
    Ok(added)
}

/// Removes everything derived from the vault. Keeps raw_objects, ops_log,
/// grants, audit_log and user-made links.
fn clear_derived(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "DELETE FROM observations;
         DELETE FROM events;
         DELETE FROM documents;
         DELETE FROM items;
         DELETE FROM links WHERE method != 'user';
         DELETE FROM entities;
         DELETE FROM episodes;
         DELETE FROM daily_metrics;
         DELETE FROM search_fts;
         DELETE FROM processor_runs;",
    )?;
    for table in SOURCES.iter().flat_map(|s| s.derived_tables.iter()) {
        // Table names come from the source registry, never from input.
        tx.execute_batch(&format!("DELETE FROM \"{table}\";"))?;
    }
    tx.commit()?;
    Ok(())
}

struct PendingRaw {
    id: String,
    processor: &'static RawProcessor,
    /// [`recorded_version`] of the processor for this run.
    version: String,
}

/// Raw objects each processor has not yet handled at its current version,
/// processor by processor in registry order, so a later processor can rely
/// on an earlier one's output for the same object.
fn pending_raw(conn: &Connection, config: &Config, models: &dyn ModelProvider, labs: &Dictionary) -> Result<Vec<PendingRaw>> {
    let mut out = Vec::new();
    for (source, p) in SOURCES.iter().flat_map(|s| s.raw.iter().map(move |p| (s, p))) {
        // Kinds the source turns away under this configuration stay
        // unprocessed until it accepts them.
        let kinds: Vec<&str> = p.kinds.iter().copied().filter(|k| (source.accepts)(config, models, k)).collect();
        if kinds.is_empty() {
            continue;
        }
        let name = p.processor.name;
        let version = recorded_version(Some(source), &p.processor, config, labs);
        // A new processor version (or new data under the same version: an
        // edited schema pack) reprocesses every object of its kinds from
        // scratch, in import order, so ownership of shared records stays stable.
        let stale: i64 = conn.query_row(
            "SELECT count(*) FROM processor_runs WHERE processor = ?1 AND version != ?2",
            params![name, version],
            |r| r.get(0),
        )?;
        if stale > 0 {
            clear_processor_outputs(conn, p)?;
        }
        let mut stmt = conn.prepare(
            "SELECT r.id FROM raw_objects r
             WHERE r.kind IN (SELECT value FROM json_each(?1)) AND NOT EXISTS (
               SELECT 1 FROM processor_runs pr
               WHERE pr.raw_id = r.id AND pr.processor = ?2 AND pr.version = ?3 AND pr.status = 'ok')
             ORDER BY r.received_at, r.id",
        )?;
        let ids = stmt
            .query_map(params![serde_json::to_string(&kinds)?, name, version], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.extend(ids.into_iter().map(|id| PendingRaw { id, processor: p, version: version.clone() }));
    }
    Ok(out)
}

fn clear_processor_outputs(conn: &Connection, p: &RawProcessor) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    (p.clear)(&tx, p.processor.name)?;
    tx.execute("DELETE FROM processor_runs WHERE processor = ?1", [p.processor.name])?;
    tx.commit()?;
    Ok(())
}

fn global_stale(conn: &Connection, config: &Config, labs: &Dictionary) -> Result<bool> {
    for (source, stage) in global_stages() {
        let ok: i64 = conn.query_row(
            "SELECT count(*) FROM processor_runs WHERE id = ?1 AND status = 'ok' AND version = ?2",
            params![run_id(&stage.processor, None), recorded_version(source, &stage.processor, config, labs)],
            |r| r.get(0),
        )?;
        if ok == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn record_run(
    conn: &Connection,
    id: &str,
    p: &Processor,
    version: &str,
    raw_id: Option<&str>,
    status: &str,
    started_at: &str,
    outputs: Option<&Value>,
    error: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO processor_runs
           (id, processor, version, raw_id, status, started_at, finished_at, outputs, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            p.name,
            version,
            raw_id,
            status,
            started_at,
            now_utc_string(),
            outputs.map(Value::to_string),
            error
        ],
    )?;
    Ok(())
}

fn run_raw(
    conn: &Connection,
    vault: &Vault,
    config: &Config,
    models: &dyn ModelProvider,
    labs: &Dictionary,
    raw: &PendingRaw,
) -> Result<RunReport> {
    let p = &raw.processor.processor;
    let run = run_id(p, Some(&raw.id));
    let started_at = now_utc_string();
    let timer = Instant::now();

    let result = (|| -> Result<Value> {
        let (meta, content) = vault.get(&raw.id)?;
        let tx = conn.unchecked_transaction()?;
        let ctx = RawCtx {
            config,
            vault,
            raw_id: &raw.id,
            meta: &meta,
            run_id: &run,
            models,
            labs,
        };
        let outputs = (raw.processor.load)(&tx, &ctx, &content)?;
        record_run(&tx, &run, p, &raw.version, Some(&raw.id), "ok", &started_at, Some(&outputs), None)?;
        tx.commit()?;
        Ok(outputs)
    })();

    let (status, outputs, error) = match result {
        Ok(outputs) => ("ok", outputs, None),
        Err(err) => {
            let msg = format!("{err:#}");
            record_run(conn, &run, p, &raw.version, Some(&raw.id), "error", &started_at, None, Some(&msg))?;
            ("error", Value::Null, Some(msg))
        }
    };
    Ok(RunReport {
        processor: p.name.into(),
        version: raw.version.clone(),
        raw_id: Some(raw.id.clone()),
        status: status.into(),
        outputs,
        error,
        elapsed_ms: timer.elapsed().as_millis(),
    })
}

fn run_global(conn: &Connection, vault: &Vault, config: &Config, labs: &Dictionary) -> Result<Vec<RunReport>> {
    let mut reports = Vec::new();
    for (source, stage) in global_stages() {
        let p = &stage.processor;
        let version = recorded_version(source, p, config, labs);
        let run = run_id(p, None);
        let started_at = now_utc_string();
        let timer = Instant::now();
        let tx = conn.unchecked_transaction()?;
        let ctx = GlobalCtx {
            config,
            vault,
            run_id: &run,
            labs,
        };
        let outputs = (stage.run)(&tx, &ctx)?;
        record_run(&tx, &run, p, &version, None, "ok", &started_at, Some(&outputs), None)?;
        tx.commit()?;
        reports.push(RunReport {
            processor: p.name.into(),
            version,
            raw_id: None,
            status: "ok".into(),
            outputs,
            error: None,
            elapsed_ms: timer.elapsed().as_millis(),
        });
    }
    Ok(reports)
}
