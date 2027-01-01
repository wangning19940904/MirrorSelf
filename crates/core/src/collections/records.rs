//! The `collections.records` stage: every record, from synced items and
//! from the user's filings.
//!
//! The stage starts from nothing each time, so what it writes depends only
//! on the items, the filings, the packs and the recipes, never on the order
//! things arrived in this index.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::format::Collection;
use super::value::{fit, Moment, Origin};
use super::{constant, mapping_problems, SyncRef, OP_FILE};
use crate::ids::stable_id;
use crate::sources::GlobalCtx;
use crate::sync::generic::get_path;
use crate::sync::process::clean_text;
use crate::sync::recipe::{FieldSource, Recipe};

const MAX_TITLE: usize = 200;

/// An item a record can come from.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub id: String,
    pub raw_id: String,
    pub sync: Option<SyncRef>,
}

const ITEM_COLUMNS: &str = "id, raw_id, json_extract(data, '$.recipe'), json_extract(data, '$.sync_key')";

fn read_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<Item> {
    let (recipe, key): (Option<String>, Option<String>) = (r.get(2)?, r.get(3)?);
    Ok(Item { id: r.get(0)?, raw_id: r.get(1)?, sync: recipe.zip(key).map(|(recipe, key)| SyncRef { recipe, key }) })
}

/// The item with this id, unless the user rejected it.
pub(super) fn item(conn: &Connection, id: &str) -> Result<Option<Item>> {
    Ok(conn.prepare_cached(&format!("SELECT {ITEM_COLUMNS} FROM v_items WHERE id = ?1"))?.query_row([id], read_item).optional()?)
}

/// Where the newest response keeps the record a filing was made on.
fn item_by_sync(conn: &Connection, sync: &SyncRef) -> Result<Option<Item>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {ITEM_COLUMNS} FROM v_items
             WHERE json_extract(data, '$.recipe') = ?1 AND json_extract(data, '$.sync_key') = ?2
             ORDER BY received_at DESC, id LIMIT 1"
        ))?
        .query_row([&sync.recipe, &sync.key], read_item)
        .optional()?)
}

/// What a collection's fields hold for one item.
struct Draft {
    fields: Map<String, Value>,
    cells: Map<String, Value>,
    problems: Vec<Value>,
    moment: Option<Moment>,
    key: Option<String>,
    title: String,
}

fn problem(field: &str, text: impl Into<String>) -> Value {
    json!({ "field": field, "problem": text.into() })
}

/// Fits the values `value_of` gives for each field. One that does not fit
/// leaves its field empty and is named in `problems`.
fn draft(c: &Collection, mut value_of: impl FnMut(&str) -> (Option<Value>, Origin)) -> Draft {
    let mut d = Draft {
        fields: Map::new(),
        cells: Map::new(),
        problems: Vec::new(),
        moment: None,
        key: None,
        title: String::new(),
    };
    let mut keys: BTreeMap<&str, String> = BTreeMap::new();
    for f in &c.fields {
        let (value, origin) = value_of(&f.id);
        let fitted = match fit(f, &value.unwrap_or(Value::Null), origin) {
            Ok(Some(fitted)) => fitted,
            Ok(None) => {
                if f.required {
                    d.problems.push(problem(&f.id, "required, but it has no value"));
                }
                continue;
            }
            Err(text) => {
                d.problems.push(problem(&f.id, text));
                continue;
            }
        };
        for ((suffix, _), cell) in f.kind.columns().iter().zip(fitted.cells) {
            d.cells.insert(format!("{}{suffix}", f.id), cell);
        }
        if c.title == f.id {
            let first = fitted.plain.as_str().and_then(|t| t.lines().find(|l| !l.trim().is_empty())).unwrap_or_default();
            d.title = clean_text(first, MAX_TITLE);
        }
        if c.time.as_deref() == Some(&f.id) {
            d.moment = fitted.moment;
        }
        keys.insert(&f.id, fitted.key);
        d.fields.insert(f.id.clone(), fitted.plain);
    }
    let parts: Option<Vec<&String>> = c.key.iter().map(|k| keys.get(k.as_str())).collect();
    d.key = parts.filter(|p| !p.is_empty()).map(|p| json!(p).to_string());
    if d.title.is_empty() {
        d.title = c.display.clone();
    }
    d
}

/// One item's version of a record.
struct Candidate<'a> {
    collection: &'a Collection,
    item: Item,
    draft: Draft,
    filed: Option<Filed>,
    recipe: Option<&'a str>,
    /// Decides between versions: the later decision, or the newer response.
    order: (String, String, u64, String),
}

struct Filed {
    actor: String,
    raw_id: Option<String>,
}

impl Candidate<'_> {
    /// Versions with the same identity are the same record. The key says so;
    /// without a full key, the recipe's own key does, and otherwise the item
    /// stands for itself.
    fn record_id(&self) -> String {
        let c = self.collection.id.as_str();
        match (&self.draft.key, &self.item.sync) {
            (Some(key), _) => stable_id("rec", &[c, "key", key]),
            (None, Some(s)) => stable_id("rec", &[c, "sync", &s.recipe, &s.key]),
            (None, None) => stable_id("rec", &[c, "item", &self.item.id]),
        }
    }
}

pub(super) fn build(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    conn.execute_batch("DELETE FROM records; DELETE FROM record_items;")?;
    let (mut candidates, waiting) = filed(conn, ctx)?;
    let filed_items: BTreeSet<String> = candidates.iter().map(|c| c.item.id.clone()).collect();

    let mut recipes = Vec::new();
    for recipe in ctx.config.sync.iter().filter(|r| r.def.items.collection.is_some()) {
        let (found, report) = synced(conn, ctx, recipe, &filed_items)?;
        candidates.extend(found);
        recipes.push(report);
    }

    let mut versions: BTreeMap<String, Vec<Candidate<'_>>> = BTreeMap::new();
    for c in candidates {
        versions.entry(c.record_id()).or_default().push(c);
    }
    let mut insert = conn.prepare(
        "INSERT INTO records (id, collection, category_id, key, title, start_ts, local_time, tz_offset, local_date, fields, cells,
                              problems, origin, recipe, actor, sources, item_id, raw_id, filing_raw_id, run_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
    )?;
    let mut map_item = conn.prepare("INSERT INTO record_items (item_id, record_id, origin) VALUES (?1, ?2, ?3)")?;
    let (mut records, mut with_problems, mut filed_count, mut replaced) = (0u64, 0u64, 0u64, 0u64);
    for (id, mut group) in versions {
        // A decision of the user stands before anything a source says.
        group.sort_by(|a, b| (a.filed.is_some(), &a.order).cmp(&(b.filed.is_some(), &b.order)));
        for c in &group {
            map_item.execute(params![c.item.id, id, if c.filed.is_some() { "filed" } else { "sync" }])?;
        }
        let sources = group.len() as i64;
        let Some(c) = group.pop() else { continue };
        let d = &c.draft;
        insert.execute(params![
            id,
            c.collection.id,
            c.collection.category,
            d.key,
            d.title,
            d.moment.as_ref().and_then(|m| m.utc.as_deref()),
            d.moment.as_ref().map(|m| &m.local),
            d.moment.as_ref().and_then(|m| m.offset),
            d.moment.as_ref().map(Moment::local_date),
            Value::Object(d.fields.clone()).to_string(),
            Value::Object(d.cells.clone()).to_string(),
            json!(d.problems).to_string(),
            if c.filed.is_some() { "filed" } else { "sync" },
            c.recipe,
            c.filed.as_ref().map(|f| &f.actor),
            sources,
            c.item.id,
            c.item.raw_id,
            c.filed.as_ref().and_then(|f| f.raw_id.as_deref()),
            ctx.run_id,
        ])?;
        records += 1;
        with_problems += u64::from(!d.problems.is_empty());
        filed_count += u64::from(c.filed.is_some());
        replaced += sources as u64 - 1;
    }
    Ok(json!({
        "records": records, "filed": filed_count, "replaced": replaced, "records_with_problems": with_problems,
        "filings_waiting": waiting, "recipes": recipes,
    }))
}

/// The latest filing of each item, and how many cannot be applied now: the
/// item is gone or rejected, or no pack defines the collection.
fn filed<'a>(conn: &Connection, ctx: &GlobalCtx<'a>) -> Result<(Vec<Candidate<'a>>, u64)> {
    type Row = (String, String, String, String, String);
    let rows: Vec<Row> = conn
        .prepare("SELECT id, hlc, actor, target, payload FROM ops_log WHERE op = ?1 ORDER BY hlc, id")?
        .query_map([OP_FILE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut latest: BTreeMap<String, (Item, Row, Value)> = BTreeMap::new();
    let mut waiting = 0;
    for row in rows {
        let payload: Value = serde_json::from_str(&row.4).unwrap_or(Value::Null);
        let found = match item(conn, &row.3)? {
            Some(item) => Some(item),
            None => match serde_json::from_value::<Option<SyncRef>>(payload["sync"].clone()).ok().flatten() {
                Some(sync) => item_by_sync(conn, &sync)?,
                None => None,
            },
        };
        match found {
            Some(item) => {
                latest.insert(item.id.clone(), (item, row, payload));
            }
            None => waiting += 1,
        }
    }
    let mut out = Vec::new();
    for (item, (op_id, decided_at, actor, _, _), payload) in latest.into_values() {
        let Some(collection) = payload["collection"].as_str().and_then(|c| ctx.labs.collection(c)) else {
            waiting += 1;
            continue;
        };
        let empty = Map::new();
        let values = payload["values"].as_object().unwrap_or(&empty);
        let mut draft = draft(collection, |id| (values.get(id).cloned(), Origin::default()));
        for id in values.keys().filter(|id| collection.field(id).is_none()) {
            draft.problems.push(problem(id, "filed with a value, but the format no longer has this field"));
        }
        out.push(Candidate {
            collection,
            item,
            draft,
            filed: Some(Filed { actor, raw_id: payload["raw_id"].as_str().map(str::to_string) }),
            recipe: None,
            order: (decided_at, op_id, 0, String::new()),
        });
    }
    Ok((out, waiting))
}

/// What one recipe's items hold for its collection, and a report on the
/// mapping: a path that never leads anywhere is a mistake no single record
/// can show.
fn synced<'a>(
    conn: &Connection,
    ctx: &GlobalCtx<'a>,
    recipe: &'a Recipe,
    filed_items: &BTreeSet<String>,
) -> Result<(Vec<Candidate<'a>>, Value)> {
    let rules = &recipe.def.items;
    let name = rules.collection.as_deref().unwrap_or_default();
    let Some(collection) = ctx.labs.collection(name) else {
        let problems = [format!("no schema pack defines the collection '{name}', so nothing is kept in it")];
        return Ok((Vec::new(), json!({ "recipe": recipe.name, "collection": name, "records_read": 0, "problems": problems })));
    };
    let local = Origin { local: Some(recipe.utc_offset), minor_units: false };
    // Paths no record had anything at, so far.
    let mut unseen: BTreeMap<&str, &str> = BTreeMap::new();
    for (field, source) in &rules.fields {
        let (path, currency) = match source {
            FieldSource::Path(p) => (Some(p), None),
            FieldSource::Rule(r) => (r.path.as_ref(), r.currency_path.as_ref()),
        };
        for p in [path, currency].into_iter().flatten() {
            unseen.insert(p, field);
        }
    }

    let mut stmt = conn.prepare(&format!(
        "SELECT {ITEM_COLUMNS}, received_at, data, (SELECT part FROM items p WHERE p.id = v_items.id)
         FROM v_items WHERE type = 'record' AND json_extract(data, '$.recipe') = ?1"
    ))?;
    let mut rows = stmt.query([&recipe.name])?;
    let mut out = Vec::new();
    let mut read = 0u64;
    while let Some(row) = rows.next()? {
        let item = read_item(row)?;
        let (received_at, data, part): (String, String, String) = (row.get(4)?, row.get(5)?, row.get(6)?);
        let data: Value = serde_json::from_str(&data)?;
        let record = &data["record"];
        read += 1;
        unseen.retain(|path, _| get_path(record, path).is_none());
        if filed_items.contains(&item.id) {
            continue;
        }
        let at = |path: &str| get_path(record, path).cloned();
        let mut draft = draft(collection, |id| match rules.fields.get(id) {
            None => (None, local),
            Some(FieldSource::Path(p)) => (at(p), local),
            Some(FieldSource::Rule(r)) => {
                let value = match &r.path {
                    Some(p) => at(p).map(|v| match (&r.currency, &r.currency_path) {
                        (Some(currency), _) => json!({ "amount": v, "currency": currency }),
                        (None, Some(p)) => json!({ "amount": v, "currency": at(p) }),
                        (None, None) => v,
                    }),
                    None => constant(r),
                };
                (value, Origin { minor_units: r.minor_units, ..local })
            }
        });
        if draft.key.is_none() && item.sync.is_none() {
            for k in collection.key.iter().filter(|k| !draft.fields.contains_key(*k)) {
                draft.problems.push(problem(k, "part of the key, but it has no value, so a later response adds this record again"));
            }
        }
        out.push(Candidate {
            collection,
            item: item.clone(),
            draft,
            filed: None,
            recipe: Some(&recipe.name),
            order: (received_at, item.raw_id, part.parse().unwrap_or(0), part),
        });
    }
    let mut problems = mapping_problems(collection, rules);
    if read > 0 {
        problems.extend(unseen.iter().map(|(path, field)| format!("{field}: none of the {read} records has anything at '{path}'")));
    }
    Ok((out, json!({ "recipe": recipe.name, "collection": name, "records_read": read, "problems": problems })))
}
