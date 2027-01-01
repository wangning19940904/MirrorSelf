//! Collections: records of any kind, kept in the formats that schema packs
//! define (`[[collection]]` in `<home>/schema/*.toml`).
//!
//! Reserved by `docs/extension-plan.md` (workstream "formats"), which fixes
//! the two functions below so that proposals can be built against them.

use anyhow::Result;
use serde_json::{Map, Value};

use crate::error::not_found;
use crate::labs::Dictionary;
use crate::sources::Source;
use crate::App;

/// `raw_objects.kind` of a stored decision to file an item in a collection.
pub const KIND_ITEM_FILING: &str = "item_filing";

pub static SOURCE: Source = Source::empty("collections");

/// Checks that `values` fit the collection's fields. Changes nothing.
pub fn check_filing(_dict: &Dictionary, collection: &str, _values: &Map<String, Value>) -> Result<()> {
    Err(not_found(format!("no data format named '{collection}'")))
}

/// Files an item as a record of `collection`, as `actor` decided: stores the
/// decision in the vault, applies it, and returns the record.
pub fn file_item(app: &App, _item_id: &str, collection: &str, values: &Map<String, Value>, _actor: &str) -> Result<Value> {
    check_filing(&app.dictionary(), collection, values)?;
    Ok(Value::Null)
}
