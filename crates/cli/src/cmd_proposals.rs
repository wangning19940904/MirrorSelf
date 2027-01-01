//! `mirrorself proposals`: what agents proposed, for the user to approve or
//! reject (`docs/proposals.md`).
//!
//! What is printed here is what the user decides on, and an agent wrote it,
//! perhaps after reading a file that told it what to write. So everything
//! from a proposal is printed in full and escaped ([`plain`]): it cannot
//! move the cursor, reorder or hide text, or pass for a line of ours.

use std::fmt::Write as _;
use std::io::{BufRead, IsTerminal};

use anyhow::Result;
use clap::Subcommand;
use mirrorself_core::error::invalid;
use mirrorself_core::proposals::{self, ListQuery};
use mirrorself_core::App;
use serde_json::Value;

use crate::render::{plain, Out};

const ACTOR: &str = "user:cli";

#[derive(Subcommand)]
pub enum ProposalsCmd {
    /// What waits for you to decide
    List {
        /// Also list what you approved and rejected
        #[arg(long)]
        all: bool,
    },
    /// Everything a proposal would change, and the code that approves it
    Show { id: String },
    /// Show proposals one by one and apply those you say yes to
    Approve {
        /// Without an id: all that wait, oldest first
        ids: Vec<String>,
        /// Approve one proposal without being asked: the code `show` printed
        #[arg(long)]
        code: Option<String>,
    },
    /// Turn a proposal down; the agent can read why
    Reject {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
}

pub fn run(app: &App, cmd: ProposalsCmd, out: Out<'_>) -> Result<()> {
    match cmd {
        ProposalsCmd::List { all } => {
            let state = (!all).then(|| proposals::PENDING.to_string());
            out(proposals::list(app.conn(), &ListQuery { state, limit: Some(1000), ..Default::default() })?, render_list);
        }
        ProposalsCmd::Show { id } => out(proposals::show(app, &id)?, render_show),
        ProposalsCmd::Approve { ids, code: Some(code) } => {
            let [id] = ids.as_slice() else {
                return Err(invalid("--code approves one proposal: give its id"));
            };
            out(proposals::approve(app, id, &code, ACTOR)?, render_approved);
        }
        ProposalsCmd::Approve { ids, code: None } => {
            // The question and what it is about go to stderr, the result to
            // stdout.
            if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
                return Err(invalid(
                    "there is no terminal to ask on. Look at the proposal with `mirrorself proposals show <id>`, then approve \
                     what it showed with `mirrorself proposals approve <id> --code <code>`",
                ));
            }
            let ids = if ids.is_empty() { waiting(app)? } else { ids };
            if ids.is_empty() {
                eprintln!("Nothing waits for you.");
            }
            for id in ids {
                let shown = proposals::show(app, &id)?;
                eprint!("{}", render_proposal(&shown));
                let Some(code) = shown["code"].as_str() else { continue };
                // A long file may have pushed the start off the screen.
                eprintln!("In short: {}", text(&shown["proposal"]["summary"]));
                if ask(&mut std::io::stdin().lock(), &mut std::io::stderr())? {
                    out(proposals::approve(app, &id, code, ACTOR)?, render_approved);
                } else {
                    eprintln!("Not approved: {id} still waits. Turn it down with `mirrorself proposals reject {id} --reason …`.\n");
                }
            }
        }
        ProposalsCmd::Reject { id, reason } => {
            out(proposals::reject(app, &id, reason.as_deref(), ACTOR)?, |v| {
                format!("Rejected {}. The agent can read that, and your reason if you gave one.\n", text(&v["proposal"]["id"]))
            });
        }
    }
    Ok(())
}

/// Ids of the pending proposals, oldest first: a filing may need the format
/// proposed before it.
fn waiting(app: &App) -> Result<Vec<String>> {
    let pending = ListQuery { state: Some(proposals::PENDING.into()), limit: Some(1000), ..Default::default() };
    let v = proposals::list(app.conn(), &pending)?;
    Ok(rows(&v["proposals"]).iter().rev().map(|p| text(&p["id"])).collect())
}

fn ask(input: &mut dyn BufRead, out: &mut dyn std::io::Write) -> Result<bool> {
    write!(out, "Approve exactly this? [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// A value MirrorSelf made, such as an id or a date.
fn text(v: &Value) -> String {
    v.as_str().map(plain).unwrap_or_else(|| "–".into())
}

/// A value from a proposal or a file: text in quotes, so that where it
/// starts and ends is never in doubt.
fn quoted(v: &Value) -> String {
    match v {
        Value::Null => "none".into(),
        Value::String(s) => format!("\"{}\"", plain(&s.replace('\\', "\\\\").replace('"', "\\\"")).replace("\\u{a}", "\\n").replace("\\u{9}", "\\t")),
        other => plain(&other.to_string()),
    }
}

fn line(out: &mut String, label: &str, value: &str) {
    let _ = writeln!(out, "  {label:<12} {value}");
}

fn render_list(v: &Value) -> String {
    let proposals = rows(&v["proposals"]);
    if proposals.is_empty() {
        return "Nothing waits for you.\n".into();
    }
    let mut out = String::new();
    for p in proposals {
        let _ = writeln!(out, "{}  {}  [{}]  {}", text(&p["id"]), text(&p["proposed_at"]), text(&p["state"]), text(&p["summary"]));
        let _ = writeln!(out, "    {} says: {}", text(&p["agent"]), quoted(&p["reason"]));
        if !p["decision_reason"].is_null() {
            let _ = writeln!(out, "    you said: {}", quoted(&p["decision_reason"]));
        }
    }
    out.push_str("See what one would change with `mirrorself proposals show <id>`, or go through them with `mirrorself proposals approve`.\n");
    out
}

fn render_show(v: &Value) -> String {
    let mut out = render_proposal(v);
    if let Some(code) = v["code"].as_str() {
        let id = text(&v["proposal"]["id"]);
        let _ = writeln!(
            out,
            "To apply exactly this: mirrorself proposals approve {id} --code {code}\n\
             To turn it down:       mirrorself proposals reject {id} --reason \"…\""
        );
    }
    out
}

fn render_proposal(v: &Value) -> String {
    let p = &v["proposal"];
    let mut out = format!("Proposal {} ({}, {})\n", text(&p["id"]), text(&p["kind"]), text(&p["state"]));
    line(&mut out, "proposed", &format!("{} by {} over {}", text(&p["proposed_at"]), quoted(&p["agent"]), text(&p["surface"])));
    line(&mut out, "its reason", &quoted(&p["reason"]));
    if !p["decided_at"].is_null() {
        line(&mut out, "decided", &format!("{} on {}", text(&p["state"]), text(&p["decided_at"])));
        line(&mut out, "your reason", &quoted(&p["decision_reason"]));
        for (key, value) in p["applied"].as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
            line(&mut out, &plain(key), &quoted(value));
        }
    }
    out.push('\n');
    let change = &v["change"];
    match change["kind"].as_str() {
        Some("filing") => render_filing(&mut out, change),
        Some("format") => {
            let _ = writeln!(out, "It would {} the data format {}:", verb(change), quoted(&change["pack"]["name"]));
            line(&mut out, "version", &quoted(&change["pack"]["version"]));
            for id in rows(&change["pack"]["collections"]) {
                line(&mut out, "records", &format!("a kind of record named {}", quoted(id)));
            }
            if change["pack"]["analytes"].as_u64() > Some(0) {
                line(&mut out, "lab tests", &change["pack"]["analytes"].to_string());
            }
            line(&mut out, "file", &file_line(change));
            render_file(&mut out, change);
        }
        Some("source") => {
            render_source(&mut out, change);
            render_file(&mut out, change);
        }
        _ => render_content(&mut out, &v["content"]),
    }
    out.push('\n');
    for note in rows(&v["notes"]) {
        let _ = writeln!(out, "Note: {}", text(note));
    }
    if let Some(problem) = v["problem"].as_str() {
        let _ = writeln!(out, "It cannot be approved as things are: {}", plain(problem));
    }
    out
}

fn verb(change: &Value) -> &'static str {
    if change["before"].is_null() {
        "add"
    } else {
        "REPLACE"
    }
}

fn file_line(change: &Value) -> String {
    let how = if change["before"].is_null() { "new" } else { "exists; what changes is marked below" };
    format!("{} ({how})", text(&change["file"]))
}

fn render_filing(out: &mut String, change: &Value) {
    let item = &change["item"];
    out.push_str("It would file this item:\n");
    line(out, "item", &text(&item["id"]));
    line(out, "file", &format!("{}, received {}", quoted(&item["file_name"]), text(&item["received_at"])));
    line(out, "status", &text(&item["status"]));
    for key in ["type", "subtype", "title", "date", "place"] {
        let value = match rows(&change["fields"]).iter().find(|f| f["field"] == key) {
            Some(f) if f["before"] == f["after"] => format!("{} (confirmed)", quoted(&f["after"])),
            Some(f) => format!("{}  →  {}", quoted(&f["before"]), quoted(&f["after"])),
            None => format!("{} (stays)", quoted(&item[key])),
        };
        line(out, key, &value);
    }
    let record = &change["record"];
    if !record.is_null() {
        let _ = writeln!(out, "and keep it as a record in the format {}:", quoted(&record["collection"]));
        render_values(out, &record["values"]);
        let before = &record["before"];
        if !before.is_null() {
            let _ = writeln!(out, "That REPLACES the record it has now, in the format {}:", quoted(&before["collection"]));
            render_values(out, &before["values"]);
        }
    }
}

fn render_values(out: &mut String, values: &Value) {
    for (key, value) in values.as_object().into_iter().flatten() {
        line(out, &quoted(&Value::String(key.clone())), &quoted(value));
    }
}

fn render_source(out: &mut String, change: &Value) {
    let r = &change["recipe"];
    let _ = writeln!(out, "It would {} the source {}, which runs every {}:", verb(change), quoted(&r["name"]), quoted(&r["interval"]));
    line(out, "file", &file_line(change));
    let (cli, mcp) = (&r["cli"], &r["mcp"]);
    for program in [&cli["program"], &mcp["command"]] {
        if !program.is_null() {
            line(out, "program", &quoted(program));
        }
    }
    if !mcp["url"].is_null() {
        line(out, "server", &quoted(&mcp["url"]));
        line(out, "at host", &quoted(&change["goes_to"]));
    }
    for (i, arg) in rows(&cli["args"]).iter().chain(rows(&mcp["args"])).enumerate() {
        line(out, &format!("argument {}", i + 1), &quoted(arg));
    }
    for (label, map) in [("environment", &cli["env"]), ("environment", &mcp["env"]), ("header", &mcp["headers"])] {
        for (key, value) in map.as_object().into_iter().flatten() {
            line(out, label, &format!("{} = {}", plain(key), quoted(value)));
        }
    }
    if !mcp["tool"].is_null() {
        line(out, "tool", &quoted(&mcp["tool"]));
        for (key, value) in mcp["arguments"].as_object().into_iter().flatten() {
            line(out, "with", &format!("{} = {}", quoted(&Value::String(key.clone())), quoted(value)));
        }
    }
    let default = |key: &str, default: &str| if r[key].is_null() { format!("\"{default}\"") } else { quoted(&r[key]) };
    line(out, "first run", &format!("reaches back {}", default("lookback", "7d")));
    line(out, "later runs", &format!("continue from the last one, and repeat its last {}", default("overlap", "0s")));
    line(out, "stored as", &format!("source {}, kind {}", quoted(&r["source"]), quoted(&r["kind"])));
    for s in rows(&change["secrets"]) {
        let given = if change["runs"] == "server" { "sent to" } else { "given to the program" };
        let stored = match s["stored"].as_bool() {
            Some(true) => String::new(),
            _ => format!("; NOT STORED YET: mirrorself sync secret set {}", text(&s["name"])),
        };
        line(out, "secret", &format!("{} {given} {}{stored}", quoted(&s["name"]), quoted(&s["goes_to"])));
    }
    if rows(&change["secrets"]).is_empty() {
        line(out, "secrets", "none");
    }
}

fn render_file(out: &mut String, change: &Value) {
    let after = change["after"].as_str().unwrap_or_default();
    match change["before"].as_str() {
        None => {
            out.push_str("\nThe file, in full:\n");
            listing(out, after.lines().map(|l| (' ', l)));
        }
        Some(before) => {
            out.push_str("\nThe file, in full, with lines that go (-) and come (+):\n");
            listing(out, diff(before, after).into_iter());
        }
    }
}

/// What was proposed, where there is no change to show: it was decided on,
/// or cannot be applied now.
fn render_content(out: &mut String, content: &Value) {
    out.push_str("What was proposed:\n");
    match content["format"]["pack"].as_str().or(content["source"]["recipe"].as_str()) {
        Some(file) => listing(out, file.lines().map(|l| (' ', l))),
        None => {
            for (key, value) in content["filing"].as_object().into_iter().flatten() {
                line(out, &plain(key), &quoted(value));
            }
        }
    }
}

/// Lines of a file behind a margin, so that none of them can pass for a
/// line of this output.
fn listing<'a>(out: &mut String, lines: impl Iterator<Item = (char, &'a str)>) {
    for (mark, l) in lines {
        let shown: Vec<String> = l.split('\t').map(plain).collect();
        let _ = writeln!(out, "  {mark}| {}", shown.join("\t"));
    }
}

/// Every line of both texts in order, marked `-` (only before), `+` (only
/// after) or ` ` (both).
fn diff<'a>(before: &'a str, after: &'a str) -> Vec<(char, &'a str)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (from, to) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<(char, &str)> = a[..head].iter().map(|l| (' ', *l)).collect();
    // Longest common subsequence, unless the table would be very large.
    if from.len().saturating_mul(to.len()) > 4_000_000 {
        out.extend(from.iter().map(|l| ('-', *l)));
        out.extend(to.iter().map(|l| ('+', *l)));
    } else {
        let width = to.len() + 1;
        let mut common = vec![0u32; (from.len() + 1) * width];
        for i in (0..from.len()).rev() {
            for j in (0..to.len()).rev() {
                common[i * width + j] = if from[i] == to[j] {
                    common[(i + 1) * width + j + 1] + 1
                } else {
                    common[(i + 1) * width + j].max(common[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < from.len() || j < to.len() {
            if i < from.len() && j < to.len() && from[i] == to[j] {
                out.push((' ', from[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == to.len() || (i < from.len() && common[(i + 1) * width + j] >= common[i * width + j + 1]) {
                out.push(('-', from[i]));
                i += 1;
            } else {
                out.push(('+', to[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - tail..].iter().map(|l| (' ', *l)));
    out
}

fn render_approved(v: &Value) -> String {
    let (p, applied) = (&v["proposal"], &v["applied"]);
    let mut out = format!("Approved {}.", text(&p["id"]));
    match applied["file"].as_str() {
        Some(file) => {
            let _ = writeln!(out, " Wrote {}.", plain(file));
        }
        None => {
            let _ = writeln!(out, " Filed {}.", text(&applied["item"]));
        }
    }
    for next in rows(&v["next"]) {
        let _ = writeln!(out, "  {}", text(next));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_yes_approves() {
        for (typed, approved) in [("y\n", true), ("YES\n", true), ("\n", false), ("n\n", false), ("yep\n", false), ("", false)] {
            let mut prompt = Vec::new();
            assert_eq!(ask(&mut typed.as_bytes(), &mut prompt).unwrap(), approved, "{typed:?}");
            assert_eq!(prompt, b"Approve exactly this? [y/N] ");
        }
    }

    #[test]
    fn a_diff_keeps_every_line_of_both_texts() {
        assert_eq!(diff("a\nb\nc\nd", "a\nx\nc\nd\ne"), [(' ', "a"), ('-', "b"), ('+', "x"), (' ', "c"), (' ', "d"), ('+', "e")]);
        assert_eq!(diff("a\na", "a"), [(' ', "a"), ('-', "a")]);
        assert_eq!(diff("", "a"), [('+', "a")]);
        let (before, after) = ("1\n2\n3\n4\n5", "0\n2\n5\n4\n6");
        let lines = diff(before, after);
        let side = |mark| lines.iter().filter(|(m, _)| *m != mark).map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
        assert_eq!((side('+').as_str(), side('-').as_str()), (before, after));
    }

    #[test]
    fn quotes_show_where_a_value_ends() {
        assert_eq!(quoted(&json!("a \"b\"\n c\\")), r#""a \"b\"\n c\\""#);
        assert_eq!(quoted(&json!("x\u{1b}[2Ky")), r#""x\u{1b}[2Ky""#);
        assert_eq!(quoted(&json!({ "k": "\u{202e}v" })), r#"{"k":"\u{202e}v"}"#);
        assert_eq!(quoted(&Value::Null), "none");
    }
}
