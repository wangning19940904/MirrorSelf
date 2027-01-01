//! `mirrorself schema`: the schema packs of this home, what they define, and
//! the presets to start from.

use std::fmt::Write;

use anyhow::Result;
use clap::Subcommand;
use mirrorself_core::labs::presets::{self, PRESETS};
use mirrorself_core::{collections, App};
use serde_json::{json, Value};

use crate::render::{s, Out};

#[derive(Subcommand)]
pub enum SchemaCmd {
    /// Schema packs that come with MirrorSelf
    Presets,
    /// Copy a preset into <home>/schema/ and apply it; a file that is
    /// already there is never overwritten
    Add {
        /// A name from `mirrorself schema presets`, e.g. book
        name: String,
    },
}

pub fn run(app: &App, cmd: Option<SchemaCmd>, out: Out<'_>) -> Result<()> {
    match cmd {
        None => out(show(app)?, render_schema),
        Some(SchemaCmd::Presets) => out(list_presets(app)?, render_presets),
        Some(SchemaCmd::Add { name }) => {
            let (path, info) = presets::install(&app.home().schema_dir(), &name)?;
            // Applies it now: its views exist, and records that waited for
            // the format are filled.
            let process = app.process(false)?;
            let views: Vec<String> = app.dictionary().collections().iter().filter(|c| c.pack == info.name).map(|c| c.view()).collect();
            let errors: Vec<Value> = process.errors().map(|r| json!({ "processor": r.processor, "error": r.error })).collect();
            out(
                json!({
                    "pack": info.name, "version": info.version, "path": path.display().to_string(),
                    "analytes": info.analytes, "collections": info.collections, "views": views, "errors": errors,
                }),
                render_added,
            );
        }
    }
    Ok(())
}

fn show(app: &App) -> Result<Value> {
    let dict = app.dictionary();
    let mut kept = collections::overview(app.conn(), &dict)?;
    let packs: Vec<Value> = dict
        .all_packs()
        .iter()
        .map(|p| {
            let analytes: Vec<Value> = dict
                .analytes()
                .iter()
                .filter(|a| a.pack.as_deref() == Some(p.name.as_str()))
                .map(|a| {
                    json!({
                        "code": a.code, "display": a.display, "display_zh": a.display_zh,
                        "aliases": a.aliases, "unit": (!a.qualitative).then_some(&a.unit),
                        "other_units": a.alt_units.iter().map(|(u, _)| u).collect::<Vec<_>>(),
                        "qualitative": a.qualitative,
                    })
                })
                .collect();
            let collections: Vec<&Value> =
                kept["collections"].as_array().into_iter().flatten().filter(|c| c["pack"] == p.name.as_str()).collect();
            json!({
                "name": p.name, "version": p.version, "description": p.description, "sha256": p.sha256, "file": p.file,
                "analytes": analytes, "collections": collections,
            })
        })
        .collect();
    Ok(json!({
        "dir": app.home().schema_dir().display().to_string(),
        "built_in_analytes": dict.analytes().iter().filter(|a| a.pack.is_none()).count(),
        "signature": dict.signature(),
        "collections_signature": dict.collections_signature(),
        "packs": packs,
        "recipes": kept["recipes"].take(),
        "filings_waiting": kept["filings_waiting"].take(),
    }))
}

fn list_presets(app: &App) -> Result<Value> {
    let dir = app.home().schema_dir();
    let items = PRESETS
        .iter()
        .map(|p| {
            let pack = p.pack()?;
            Ok(json!({
                "name": p.name, "version": pack.info.version, "description": pack.info.description,
                "analytes": pack.info.analytes,
                "collections": pack.collections.iter().map(|c| json!({ "id": c.id, "display": c.display, "display_zh": c.display_zh })).collect::<Vec<_>>(),
                "in_home": dir.join(format!("{}.toml", p.name)).exists(),
            }))
        })
        .collect::<Result<Vec<Value>>>()?;
    Ok(json!({ "dir": dir.display().to_string(), "items": items }))
}

fn render_schema(v: &Value) -> String {
    let mut out = String::new();
    let packs: Vec<&Value> = v["packs"].as_array().into_iter().flatten().collect();
    let _ = writeln!(out, "{} built-in lab analytes; {} schema pack(s) in {}", s(&v["built_in_analytes"]), packs.len(), s(&v["dir"]));
    for p in &packs {
        let analytes: Vec<&Value> = p["analytes"].as_array().into_iter().flatten().collect();
        let kinds: Vec<&Value> = p["collections"].as_array().into_iter().flatten().collect();
        let _ = writeln!(
            out,
            "\n{} {}  ({} analytes, {} collections, {})",
            s(&p["name"]),
            s(&p["version"]),
            analytes.len(),
            kinds.len(),
            s(&p["file"])
        );
        for a in analytes {
            let unit = if a["qualitative"] == true { "qualitative".to_string() } else { s(&a["unit"]) };
            let _ = writeln!(out, "  {:<28} {:<32} {:<14} {}", s(&a["code"]), s(&a["display"]), unit, s(&a["display_zh"]));
        }
        for c in kinds {
            let _ = writeln!(
                out,
                "  {}  {} {}  {} record(s){}",
                s(&c["view"]),
                s(&c["display"]),
                s(&c["display_zh"]),
                s(&c["records"]),
                match c["records_with_problems"].as_i64() {
                    Some(n) if n > 0 => format!(", {n} with values that did not fit (record_problems)"),
                    _ => String::new(),
                }
            );
            for f in c["fields"].as_array().into_iter().flatten() {
                let required = if f["required"] == true { "required" } else { "" };
                let _ = writeln!(out, "    {:<20} {:<9} {:<9} {} {}", s(&f["id"]), s(&f["type"]), required, s(&f["display"]), s(&f["display_zh"]));
            }
        }
    }
    let recipes: Vec<&Value> = v["recipes"].as_array().into_iter().flatten().collect();
    if !recipes.is_empty() {
        out.push_str("\nFilled by sync\n");
        for r in recipes {
            let _ = writeln!(out, "  {} → {}  {} record(s) read", s(&r["recipe"]), s(&r["collection"]), s(&r["records_read"]));
            for p in r["problems"].as_array().into_iter().flatten() {
                let _ = writeln!(out, "    problem: {}", s(p));
            }
        }
    }
    if let Some(n) = v["filings_waiting"].as_i64().filter(|n| *n > 0) {
        let _ = writeln!(out, "\n{n} filing(s) wait: their collection is not defined here, or their item is gone or rejected.");
    }
    if packs.is_empty() {
        out.push_str("A pack there adds lab analytes or kinds of record. `mirrorself schema presets` lists some to start from.\n");
    }
    out
}

fn render_presets(v: &Value) -> String {
    let mut out = String::new();
    for p in v["items"].as_array().into_iter().flatten() {
        let here = if p["in_home"] == true { "  (in this home)" } else { "" };
        let _ = writeln!(out, "{:<18} {}{here}", s(&p["name"]), s(&p["description"]));
    }
    let _ = writeln!(out, "\n`mirrorself schema add <name>` copies one to {}, where you can change it.", s(&v["dir"]));
    out
}

fn render_added(v: &Value) -> String {
    let mut out = format!("Added {} {} as {}\n", s(&v["pack"]), s(&v["version"]), s(&v["path"]));
    for view in v["views"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  its records are read from {}", s(view));
    }
    for e in v["errors"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  {} failed: {}", s(&e["processor"]), s(&e["error"]));
    }
    out
}
