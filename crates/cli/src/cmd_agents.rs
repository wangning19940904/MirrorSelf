//! `mirrorself agents` and `mirrorself import agent`: conversations with
//! agents and their memory, kept apart per agent (`docs/agent-traces.md`).

use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use mirrorself_core::agents::query::{self, MemoryQuery, SessionQuery, Viewer};
use mirrorself_core::agents::{files, store, IMPORT};
use mirrorself_core::error::{denied, invalid};
use mirrorself_core::{App, ImportReport};
use serde_json::{json, Value};

use crate::render::{process, Out};

#[derive(Subcommand)]
pub enum AgentsCmd {
    /// Every agent: conversations, memory entries, size, last import, sharing
    List,
    /// One agent by project, with its latest conversations
    Show {
        agent: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// What an agent remembers
    Memory {
        agent: String,
        #[arg(long)]
        project: Option<String>,
        /// Also earlier revisions and entries the agent has forgotten
        #[arg(long)]
        history: bool,
    },
    /// Read one conversation (ids are in `show`)
    Session {
        id: String,
        /// Also tool calls and results, reasoning and text the product inserted
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 200)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// What other agents may read: none (the default), memory or all
    Share {
        agent: String,
        #[arg(value_parser = ["none", "memory", "all"])]
        level: String,
    },
    /// Make a project an agent of its own, now and in later imports
    Split {
        agent: String,
        #[arg(long)]
        project: String,
        /// Id of the new agent
        #[arg(long)]
        to: String,
    },
    /// Write an agent as a bundle (not encrypted) that can be imported again
    Export {
        agent: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Delete everything stored for an agent, for good
    Delete {
        agent: String,
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
    /// Allow importing a deleted agent again
    Restore { agent: String },
}

pub fn run(app: &App, cmd: AgentsCmd, out: Out<'_>) -> Result<()> {
    let conn = app.conn();
    match cmd {
        AgentsCmd::List => out(query::list(conn)?, render_list),
        AgentsCmd::Show { agent, project } => out(query::show(conn, &agent, project.as_deref())?, render_show),
        AgentsCmd::Memory { agent, project, history } => {
            let q = MemoryQuery { agent, project, history: Some(history) };
            out(query::memory(conn, &q, Viewer::Owner)?, render_memory);
        }
        AgentsCmd::Session { id, all, limit, offset } => {
            let parts = Some(if all { "all" } else { "said" }.to_string());
            let q = SessionQuery { id, parts, limit: Some(limit), offset: Some(offset) };
            out(query::session(conn, &q, Viewer::Owner)?, render_session);
        }
        AgentsCmd::Share { agent, level } => out(store::share(app, &agent, &level)?, |v| {
            let what = match v["share"].as_str() {
                Some("all") => "Other agents can now read its conversations and memory.",
                Some("memory") => "Other agents can now read its memory, and not its conversations.",
                _ => "Other agents can read nothing of it.",
            };
            format!("{}: {what}\n", text(&v["id"]))
        }),
        AgentsCmd::Split { agent, project, to } => {
            out(store::split(app, &agent, &project, &to)?, |v| {
                format!("Split off. It starts unshared, and later imports follow.\n{}", render_show(v))
            });
        }
        AgentsCmd::Export { agent, out: path } => out(store::export(app, &agent, &path)?, |v| {
            format!("Wrote {} ({} files, {}). It is not encrypted.\n", text(&v["path"]), text(&v["files"]), size(&v["bytes"]))
        }),
        AgentsCmd::Delete { agent, yes } => {
            if !yes {
                confirm_delete(app, &agent)?;
            }
            out(store::delete(app, &agent)?, |v| {
                format!(
                    "Deleted {}: {} files, {} freed in the vault.\nImports of it are refused until `mirrorself agents restore {0}`.\n",
                    text(&v["agent"]),
                    text(&v["deleted_files"]),
                    size(&v["deleted_bytes"])
                )
            });
        }
        AgentsCmd::Restore { agent } => out(store::restore(app, &agent)?, |v| {
            format!("{} can be imported again. What was deleted stays deleted.\n", text(&v["agent"]))
        }),
    }
    Ok(())
}

fn confirm_delete(app: &App, agent: &str) -> Result<()> {
    let v = query::show(app.conn(), agent, None)?;
    if !std::io::stdin().is_terminal() {
        return Err(denied(format!("deleting '{agent}' is permanent; pass --yes to confirm")));
    }
    eprint!(
        "This permanently deletes {agent}: {} conversations, {} memory entries, {}.\nType {agent} to confirm: ",
        text(&v["conversations"]),
        text(&v["memory"]),
        size(&v["bytes"])
    );
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if answer.trim() == agent {
        Ok(())
    } else {
        Err(denied("nothing was deleted"))
    }
}

/// `mirrorself import agent <folder or zip>` or `… --app <product> [folder]`.
pub fn import(app: &App, path: Option<&Path>, product: Option<&str>, id: Option<&str>, process_now: bool, out: Out<'_>) -> Result<()> {
    let report = match (product, path) {
        (Some(product), root) => {
            let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
            let root = match root {
                Some(p) => p.to_path_buf(),
                None => files::default_root(product, &home)?,
            };
            app.import_agents(&files::collect(product, &root, &home, id)?, process_now)?
        }
        (None, Some(p)) if p.is_dir() => app.import_agents(&files::from_dir(p)?, process_now)?,
        (None, Some(p)) => app.import_file(IMPORT, p, process_now)?,
        (None, None) => return Err(invalid("name a folder or zip, or an installed agent with --app claude-code or --app codex")),
    };
    show_import(app, &report, out)
}

/// Shows an import that held agent bundles, however it was recognised.
pub fn show_import(app: &App, report: &ImportReport, out: Out<'_>) -> Result<()> {
    let mut v = serde_json::to_value(report)?;
    for u in v["unpacked"].as_array_mut().into_iter().flatten() {
        let agent = text(&u["agent"]);
        u["unread_files"] = json!(query::unread(app.conn(), &agent)?);
    }
    out(v, render_import);
    Ok(())
}

// ---- rendering ------------------------------------------------------------

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

/// Transcript text on a terminal: control characters could move the cursor
/// or retitle the window, so they are dropped.
fn shown(v: &Value) -> String {
    text(v).chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

fn size(v: &Value) -> String {
    let n = v.as_f64().unwrap_or(0.0);
    match n {
        n if n >= 1e6 => format!("{:.1} MB", n / 1e6),
        n if n >= 1e3 => format!("{:.1} kB", n / 1e3),
        n => format!("{n} bytes"),
    }
}

fn day(v: &Value) -> String {
    text(v).chars().take(10).collect()
}

fn array(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn render_list(v: &Value) -> String {
    if v["count"] == 0 {
        return "No agents yet. Try: mirrorself import agent --app claude-code\n".into();
    }
    let mut out = format!(
        "{:<24} {:>13} {:>7} {:>10}  {:<11} {:<7}\n",
        "agent", "conversations", "memory", "size", "last import", "shared"
    );
    for a in array(&v["items"]) {
        let _ = write!(
            out,
            "{:<24} {:>13} {:>7} {:>10}  {:<11} {:<7}",
            text(&a["id"]),
            text(&a["conversations"]),
            text(&a["memory"]),
            size(&a["bytes"]),
            day(&a["last_seen"]),
            text(&a["share"])
        );
        if a["unread"].as_i64().unwrap_or(0) > 0 {
            let _ = write!(out, " ({} files not read)", text(&a["unread"]));
        }
        out.push('\n');
    }
    out
}

fn render_show(v: &Value) -> String {
    let mut out = format!(
        "{} ({}), shared: {}\n  {} conversations, {} subagent runs, {} memory entries, {} in {} files\n  imported {} to {}\n",
        text(&v["id"]),
        text(&v["app"]),
        text(&v["share"]),
        text(&v["conversations"]),
        text(&v["subagent_runs"]),
        text(&v["memory"]),
        size(&v["bytes"]),
        text(&v["files"]),
        day(&v["first_seen"]),
        day(&v["last_seen"])
    );
    if v["note"].is_string() {
        let _ = writeln!(out, "  {}", shown(&v["note"]));
    }
    out.push_str("\nProjects\n");
    for p in array(&v["projects"]) {
        let name = p["project"].as_str().unwrap_or("(none)");
        let _ = writeln!(out, "  {name:<40} {:>5} conversations {:>5} memory", text(&p["conversations"]), text(&p["memory"]));
    }
    out.push_str("\nLatest conversations\n");
    for s in array(&v["latest_conversations"]) {
        let _ = writeln!(
            out,
            "  {}  {}  {:>4} messages ({} yours)  {}",
            text(&s["id"]),
            text(&s["local_date"]),
            text(&s["messages"]),
            text(&s["human_messages"]),
            shown(&s["title"])
        );
    }
    unread(&mut out, &v["unread_files"]);
    out
}

fn unread(out: &mut String, files: &Value) {
    let files: Vec<&Value> = array(files).collect();
    if files.is_empty() {
        return;
    }
    let _ = writeln!(out, "\nStored but not read: {} files", files.len());
    for f in files.iter().take(10) {
        let _ = writeln!(out, "  {}: {}", shown(&f["path"]), shown(&f["reason"]));
    }
}

fn render_memory(v: &Value) -> String {
    if v["count"] == 0 {
        return "No memory entries.\n".into();
    }
    let mut out = String::new();
    for e in array(&v["entries"]) {
        let place = match e["project"].as_str() {
            Some(p) => format!("{p}/{}", text(&e["path"])),
            None => text(&e["path"]),
        };
        let _ = write!(out, "── {place}");
        if e["kind"] == "instructions" {
            out.push_str(" (instructions)");
        }
        if v["history"] == true {
            let _ = write!(out, "  revision {}, seen {} to {}", text(&e["revision"]), day(&e["seen_from"]), day(&e["seen_to"]));
            if e["forgotten_by"].is_string() {
                let _ = write!(out, ", forgotten by {}", day(&e["forgotten_by"]));
            }
        }
        let _ = writeln!(out, "\n{}\n", shown(&e["text"]).trim_end());
    }
    out
}

fn render_session(v: &Value) -> String {
    let mut out = format!(
        "{}\n{} · {} · {} to {}\n",
        shown(&v["title"]),
        text(&v["agent"]),
        text(&v["project"]),
        text(&v["started_at"]),
        text(&v["ended_at"])
    );
    for s in array(&v["subagents"]) {
        let _ = writeln!(out, "  subagent {}  {}", text(&s["id"]), shown(&s["title"]));
    }
    for p in array(&v["parts"]) {
        let _ = write!(out, "\n[{}] {}", text(&p["author"]), text(&p["ts"]));
        if p["kind"] != "text" {
            let _ = write!(out, " {}", text(&p["kind"]));
        }
        if p["tool"].is_string() {
            let _ = write!(out, " {}", shown(&p["tool"]));
        }
        if p["pasted"] == true {
            out.push_str(" pasted");
        }
        if p["is_error"] == true {
            out.push_str(" error");
        }
        if p["original_chars"].is_i64() {
            let _ = write!(out, " (cut from {} characters)", text(&p["original_chars"]));
        }
        let _ = writeln!(out, "\n{}", shown(&p["text"]).trim_end());
    }
    let (count, total) = (v["count"].as_i64().unwrap_or(0), v["total"].as_i64().unwrap_or(0));
    if count < total {
        let _ = writeln!(out, "\n{count} of {total} parts; use --offset and --limit for the rest.");
    }
    out
}

fn render_import(v: &Value) -> String {
    let mut out = String::new();
    for a in array(&v["unpacked"]) {
        if a["changed"] == false {
            let _ = writeln!(out, "{}: nothing new ({} files already stored)", text(&a["agent"]), text(&a["files"]));
        } else {
            let _ = writeln!(
                out,
                "{}: {} files, {} new, {} grown, {} stored",
                text(&a["agent"]),
                text(&a["files"]),
                text(&a["new_files"]),
                text(&a["grown_files"]),
                size(&a["stored_bytes"])
            );
        }
        if a["ignored_files"].as_i64().unwrap_or(0) > 0 {
            let _ = writeln!(out, "  {} files outside conversations/ and memory/ were not stored", text(&a["ignored_files"]));
        }
        if a["deleted_files_skipped"].as_i64().unwrap_or(0) > 0 {
            let _ = writeln!(out, "  {} files belong to an agent you deleted and were skipped", text(&a["deleted_files_skipped"]));
        }
        unread(&mut out, &a["unread_files"]);
    }
    if !v["process"].is_null() {
        out.push_str(&process(&v["process"]));
    }
    out
}
