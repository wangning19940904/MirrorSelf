//! Collections: records of any kind, kept in the formats that schema packs
//! define (`[[collection]]` in `<home>/schema/*.toml`).
//!
//! - [`format`] is the definition: fields, types, which of them identify,
//!   date and name a record. [`value`] decides what fits a field.
//! - A record comes from a synced item whose recipe names a collection
//!   (`[sync.items] collection` and `fields`), or from an item the user
//!   filed ([`file_item`]). Nothing else writes one.
//! - `collections.item_filing` copies stored filings (`item_filing`) into
//!   `ops_log`, like review decisions. `collections.records` (after links)
//!   rebuilds every record from items and filings, and
//!   `collections.index_records` (after the search index) makes them
//!   searchable. Both re-run when a collection changes, and no importer,
//!   OCR or lab extraction does.
//! - Each collection has a view `v_c_<id>` ([`sync_views`]); `v_records`
//!   spans them all.

mod doc;
mod format;
mod records;
mod value;

use anyhow::{bail, Context, Result};
use chrono::DateTime;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::config::Config;
use crate::crypto::{random_bytes, sha256_hex};
use crate::error::{invalid, not_found};
use crate::labs::Dictionary;
use crate::pipeline::Processor;
use crate::sources::{GlobalCtx, GlobalStage, RawCtx, RawProcessor, Source};
use crate::sync::recipe::{FieldRule, FieldSource, ItemRules};
use crate::time::now_utc_precise;
use crate::{App, RawInput};

pub use doc::schema_doc;
pub use format::{check_id, currency_code, Collection, Field, FieldType, CATEGORIES, MAX_COLLECTIONS, VIEW_PREFIX};
pub(crate) use format::CollectionEntry;
pub use value::{fit, Fitted, Moment, Origin};

/// `raw_objects.kind` of a stored decision to file an item in a collection.
pub const KIND_ITEM_FILING: &str = "item_filing";
/// The `ops_log` op a filing becomes; its target is the item.
pub const OP_FILE: &str = "item.file";
const FILING_FORMAT: &str = "mirrorself.filing/1";
/// Largest set of values one filing may hold, as JSON.
const MAX_FILING_BYTES: usize = 256 * 1024;

const RECORDS: Processor = Processor { name: "collections.records", version: "1.0.0" };
const INDEX: Processor = Processor { name: "collections.index_records", version: "1.0.0" };

pub static SOURCE: Source = Source {
    raw: &[RawProcessor {
        processor: Processor { name: "collections.item_filing", version: "1.0.0" },
        kinds: &[KIND_ITEM_FILING],
        load: load_filing,
        clear: keep_filings,
    }],
    post_link: &[GlobalStage { processor: RECORDS, run: records::build }],
    post_index: &[GlobalStage { processor: INDEX, run: index_records }],
    derived_tables: &["records", "record_items"],
    data,
    settings,
    ..Source::empty("collections")
};

/// Records and their search rows follow the collections, and only those.
fn data(processor: &Processor, labs: &Dictionary) -> Option<String> {
    [RECORDS.name, INDEX.name].contains(&processor.name).then(|| labs.collections_signature()).flatten()
}

/// Records also follow how the recipes map their fields.
fn settings(processor: &Processor, config: &Config) -> Option<String> {
    if processor.name != RECORDS.name {
        return None;
    }
    let mapped: Vec<Value> = config
        .sync
        .iter()
        .filter(|r| r.def.items.collection.is_some())
        .map(|r| json!([r.name, r.def.items.collection, r.def.items.fields, r.def.utc_offset]))
        .collect();
    (!mapped.is_empty()).then(|| format!("recipes.{}", &sha256_hex(Value::Array(mapped).to_string().as_bytes())[..12]))
}

/// A stored decision to file an item.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Filing {
    format: String,
    op_id: String,
    decided_at: String,
    actor: String,
    item_id: String,
    /// For an item from a sync: what identifies it across responses, since a
    /// newer response gives the same record a new item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sync: Option<SyncRef>,
    collection: String,
    /// As given, so that a later change to the format reads them again.
    values: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncRef {
    recipe: String,
    key: String,
}

fn known(dict: &Dictionary, collection: &str) -> Result<()> {
    if dict.collection(collection).is_some() {
        return Ok(());
    }
    let ids: Vec<&str> = dict.collections().iter().map(|c| c.id.as_str()).collect();
    Err(not_found(if ids.is_empty() {
        format!("no data format named '{collection}': no schema pack in this home defines one (`mirrorself schema presets` lists some to start from)")
    } else {
        format!("no data format named '{collection}' (there are: {})", ids.join(", "))
    }))
}

/// Checks that `values` fit the collection's fields. Changes nothing.
///
/// Every problem is named, not just the first, so that whoever wrote the
/// values can correct them in one go.
pub fn check_filing(dict: &Dictionary, collection: &str, values: &Map<String, Value>) -> Result<()> {
    known(dict, collection)?;
    let c = dict.collection(collection).expect("checked above");
    if serde_json::to_string(values)?.len() > MAX_FILING_BYTES {
        return Err(invalid(format!("the values for '{collection}' are larger than {} KiB", MAX_FILING_BYTES >> 10)));
    }
    let mut problems: Vec<String> = values
        .keys()
        .filter(|id| c.field(id).is_none())
        .map(|id| {
            let fields: Vec<&str> = c.fields.iter().map(|f| f.id.as_str()).collect();
            format!("there is no field '{}' (the fields are {})", crate::sync::process::clean_text(id, 60), fields.join(", "))
        })
        .collect();
    let mut filled = 0;
    for f in &c.fields {
        match fit(f, values.get(&f.id).unwrap_or(&Value::Null), Origin::default()) {
            Ok(Some(_)) => filled += 1,
            Ok(None) if f.required => problems.push(format!("{} is required", f.id)),
            Ok(None) => {}
            Err(problem) => problems.push(format!("{}: {problem}", f.id)),
        }
    }
    if filled == 0 && problems.is_empty() {
        problems.push("no field has a value".into());
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(invalid(format!("the values do not fit '{collection}': {}", problems.join("; "))))
}

/// Checks a recipe's collection and field mapping against the schema packs.
/// The config parser cannot: a recipe stays valid when its pack is removed,
/// and then fills nothing until the pack is back.
pub fn check_recipe(dict: &Dictionary, rules: &ItemRules) -> Result<()> {
    let Some(collection) = &rules.collection else { return Ok(()) };
    known(dict, collection)?;
    let problems = mapping_problems(dict.collection(collection).expect("checked above"), rules);
    if problems.is_empty() {
        return Ok(());
    }
    Err(invalid(format!("the recipe does not fit '{collection}': {}", problems.join("; "))))
}

/// What is wrong with a mapping, whatever the responses hold.
fn mapping_problems(c: &Collection, rules: &ItemRules) -> Vec<String> {
    let mut problems = Vec::new();
    for (id, source) in &rules.fields {
        let Some(field) = c.field(id) else {
            problems.push(format!("'{}' has no field '{id}'", c.id));
            continue;
        };
        let FieldSource::Rule(rule) = source else { continue };
        let about_money = rule.currency.is_some() || rule.currency_path.is_some() || rule.minor_units;
        if about_money && field.kind != FieldType::Money {
            problems.push(format!("{id} is not a money field, so it takes no currency or minor_units"));
        } else if let Some(constant) = constant(rule) {
            match fit(field, &constant, Origin { minor_units: rule.minor_units, ..Origin::default() }) {
                Ok(Some(_)) => {}
                Ok(None) => problems.push(format!("{id}: the value is empty")),
                Err(problem) => problems.push(format!("{id}: {problem}")),
            }
        }
    }
    for f in c.fields.iter().filter(|f| f.required && !rules.fields.contains_key(&f.id)) {
        problems.push(format!("the required field {} is not mapped", f.id));
    }
    if rules.key_field.is_none() && (c.key.is_empty() || c.key.iter().any(|k| !rules.fields.contains_key(k))) {
        problems.push(
            "nothing identifies a record across responses, so each response adds its records again: map the collection's key fields or set key_field".into(),
        );
    }
    problems
}

/// The value a rule gives every record, if it gives one.
fn constant(rule: &FieldRule) -> Option<Value> {
    let value = json!(rule.value.as_ref()?);
    Some(match &rule.currency {
        Some(currency) => json!({ "amount": value, "currency": currency }),
        None => value,
    })
}

/// Files an item as a record of `collection`, as `actor` decided: stores the
/// decision in the vault, applies it, and returns the record. Filing an item
/// again replaces its earlier record. The schema packs are read again first,
/// so a format that was just added can be used at once.
pub fn file_item(app: &App, item_id: &str, collection: &str, values: &Map<String, Value>, actor: &str) -> Result<Value> {
    let dict = app.refresh_dictionary()?;
    check_filing(&dict, collection, values)?;
    if !actor_is_valid(actor) {
        return Err(invalid("the actor of a filing must be 1 to 64 characters on one line"));
    }
    let conn = app.conn();
    let item = records::item(conn, item_id)?.ok_or_else(|| not_found(format!("no item '{item_id}'")))?;
    let filing = Filing {
        format: FILING_FORMAT.into(),
        op_id: format!("op_{}", hex::encode(random_bytes::<16>())),
        decided_at: now_utc_precise(),
        actor: actor.into(),
        item_id: item.id,
        sync: item.sync,
        collection: collection.into(),
        values: values.clone(),
    };
    let report = app.ingest(
        RawInput {
            source: crate::enrich::review::SOURCE_USER.into(),
            kind: KIND_ITEM_FILING.into(),
            mime: "application/json".into(),
            name: None,
            origin_ref: Some(format!("filing:{item_id}")),
        },
        &serde_json::to_vec(&filing)?,
        true,
    )?;
    if let Some(err) = report.process.as_ref().and_then(|p| p.errors().find(|r| r.raw_id.as_deref() == Some(&report.raw_id))) {
        bail!("the filing was stored but not applied: {}", err.error.clone().unwrap_or_default());
    }
    record_of(conn, item_id)?.with_context(|| format!("the filing was stored but item '{item_id}' has no record"))
}

fn actor_is_valid(actor: &str) -> bool {
    !actor.trim().is_empty() && actor.chars().count() <= 64 && !actor.chars().any(char::is_control)
}

/// The record an item holds, with citations; `None` when it is not filed
/// and its recipe names no collection.
pub fn record_of(conn: &Connection, item_id: &str) -> Result<Option<Value>> {
    Ok(conn
        .query_row(
            "SELECT v.id, v.collection, v.category, v.title, v.start_ts, v.local_time, v.local_date, v.fields, v.problems,
                    v.origin, v.recipe, v.actor, v.sources, v.item_id, v.raw_id, v.filing_raw_id
             FROM v_records v JOIN record_items m ON m.record_id = v.id WHERE m.item_id = ?1",
            [item_id],
            |r| {
                let json_of = |text: String| serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
                let id: String = r.get(0)?;
                let raw_id: String = r.get(14)?;
                Ok(json!({
                    "collection": r.get::<_, String>(1)?,
                    "category": r.get::<_, Option<String>>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "start_ts": r.get::<_, Option<String>>(4)?,
                    "local_time": r.get::<_, Option<String>>(5)?,
                    "local_date": r.get::<_, Option<String>>(6)?,
                    "fields": json_of(r.get(7)?),
                    "problems": json_of(r.get(8)?),
                    "origin": r.get::<_, String>(9)?,
                    "recipe": r.get::<_, Option<String>>(10)?,
                    "actor": r.get::<_, Option<String>>(11)?,
                    "sources": r.get::<_, i64>(12)?,
                    "item_id": r.get::<_, String>(13)?,
                    "raw_id": raw_id,
                    "filing_raw_id": r.get::<_, Option<String>>(15)?,
                    "citations": [{ "record_id": id, "source": "records", "raw_id": raw_id }],
                    "id": id,
                }))
            },
        )
        .optional()?)
}

/// The `item_filing` processor: copies a stored filing into `ops_log`.
fn load_filing(conn: &Connection, ctx: &RawCtx<'_>, content: &[u8]) -> Result<Value> {
    let f: Filing = serde_json::from_slice(content).context("item_filing is not a MirrorSelf filing")?;
    let id_ok = f.op_id.len() == 35 && f.op_id.starts_with("op_") && f.op_id[3..].bytes().all(|b| b.is_ascii_hexdigit());
    if f.format != FILING_FORMAT
        || !id_ok
        || !f.item_id.starts_with("item_")
        || f.item_id.len() > 64
        || !actor_is_valid(&f.actor)
        || DateTime::parse_from_rfc3339(&f.decided_at).is_err()
        || check_id("collection", &f.collection).is_err()
    {
        bail!("item_filing is malformed");
    }
    let payload = json!({ "collection": f.collection, "values": f.values, "sync": f.sync, "raw_id": ctx.raw_id });
    conn.execute(
        "INSERT OR IGNORE INTO ops_log (id, hlc, actor, op, target, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![f.op_id, f.decided_at, f.actor, OP_FILE, f.item_id, payload.to_string()],
    )?;
    Ok(json!({ "ops": 1 }))
}

/// Filings are user data: a new processor version must not drop them.
fn keep_filings(_conn: &Connection, _processor: &str) -> Result<()> {
    Ok(())
}

/// The `collections.index_records` stage: a record is found by its title,
/// its collection's names and the text in its fields.
fn index_records(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    conn.execute("DELETE FROM search_fts WHERE kind = 'record'", [])?;
    let mut insert = conn.prepare(
        "INSERT INTO search_fts (kind, ref_id, local_date, title, body)
         SELECT 'record', r.id, r.local_date, r.title,
                ?2 || ' ' || coalesce((SELECT group_concat(c.value, ' ') FROM json_each(r.cells) c WHERE c.type = 'text'), '')
         FROM records r WHERE r.collection = ?1 ORDER BY r.id",
    )?;
    let mut rows = 0;
    for c in ctx.labs.collections() {
        let names = format!("{} {} {}", c.id, c.display, c.display_zh.as_deref().unwrap_or(""));
        rows += insert.execute(params![c.id, names.trim_end()])?;
    }
    Ok(json!({ "documents": rows }))
}

/// Makes the `v_c_*` views those of `collections`: creates, replaces and
/// drops what differs, and leaves the rest alone.
pub(crate) fn sync_views(conn: &Connection, collections: &[Collection]) -> Result<()> {
    let existing: Vec<(String, String)> = conn
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'view' AND substr(name, 1, length(?1)) = ?1")?
        .query_map([VIEW_PREFIX], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, sql) in &existing {
        if !collections.iter().any(|c| c.view() == *name && c.view_sql() == *sql) {
            conn.execute_batch(&format!("DROP VIEW \"{}\"", name.replace('"', "\"\"")))?;
        }
    }
    for c in collections {
        let sql = c.view_sql();
        if !existing.iter().any(|(_, current)| *current == sql) {
            conn.execute_batch(&sql)?;
        }
    }
    Ok(())
}

/// The collections with their fields and how many records each holds, and
/// what the last run found wrong with the recipes that fill them
/// (`mirrorself schema`).
pub fn overview(conn: &Connection, dict: &Dictionary) -> Result<Value> {
    let collections = dict
        .collections()
        .iter()
        .map(|c| {
            let (records, with_problems): (i64, i64) = conn.query_row(
                "SELECT count(*), coalesce(sum(problems != '[]'), 0) FROM records WHERE collection = ?1",
                [&c.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut v = serde_json::to_value(c)?;
            v["pack"] = json!(c.pack);
            v["view"] = json!(c.view());
            v["records"] = json!(records);
            v["records_with_problems"] = json!(with_problems);
            Ok(v)
        })
        .collect::<Result<Vec<Value>>>()?;
    let last: Option<String> = conn
        .query_row("SELECT outputs FROM processor_runs WHERE processor = ?1 AND raw_id IS NULL", [RECORDS.name], |r| r.get(0))
        .optional()?;
    let last: Value = last.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    Ok(json!({
        "collections": collections,
        "recipes": last["recipes"].as_array().cloned().unwrap_or_default(),
        "filings_waiting": last["filings_waiting"].as_i64().unwrap_or(0),
    }))
}
