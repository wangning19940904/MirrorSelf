//! What approving a proposal would change: checked with the code that
//! checks the real thing, and described in full.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{json, Map, Value};

use crate::config::Config;
use crate::enrich::parse_event_time;
use crate::enrich::review::{self, Edit, EDIT_TYPES};
use crate::error::{conflict, invalid};
use crate::importers::files::{clean_line, MAX_TITLE_CHARS};
use crate::labs::packs::{self, Pack};
use crate::labs::Dictionary;
use crate::sources::SOURCES;
use crate::sync::recipe::{self, AdapterKind};
use crate::sync::{runner, state, Recipe, SecretStore};
use crate::{collections, App};

use super::files;
use super::{Content, Filing};

pub const SECRET_FOUND: &str = "this holds what looks like a credential. A proposal is kept for good and must never hold a secret: ask the user \
to store it with `mirrorself sync secret set <name>`, and write \"${secret:<name>}\" in a header or environment variable of the recipe";

/// A checked proposal, ready to be shown or applied.
pub struct Plan {
    /// The item id, pack name or recipe name it is about.
    pub target: String,
    /// Every change, for a surface to print.
    pub change: Value,
    /// What the change depends on. Its digest, with the proposal's raw id,
    /// is the code the user approves.
    pub basis: Value,
    /// What the user should know besides.
    pub notes: Vec<String>,
    pub missing_secrets: Vec<String>,
    pub action: Action,
}

pub enum Action {
    /// File an item: its own fields, and a record in a collection.
    File { item_id: String, edit: Option<Edit>, record: Option<(String, Map<String, Value>)> },
    /// Write a file of the home. `verify` reads it back as the next
    /// command will.
    Write { path: PathBuf, text: String, before: Option<String>, verify: fn(&App) -> Result<()> },
}

pub fn plan(app: &App, content: &Content) -> Result<Plan> {
    match content {
        Content::Filing(f) => plan_filing(app, f),
        Content::Format { pack } => plan_format(app, pack),
        Content::Source { recipe } => plan_source(app, recipe),
    }
}

impl Plan {
    pub fn replaces(&self) -> bool {
        matches!(&self.action, Action::Write { before: Some(_), .. })
    }

    /// What the user can do once it is applied.
    pub fn next(&self) -> Vec<String> {
        let target = &self.target;
        match self.change["kind"].as_str() {
            Some("format") => vec![
                "Every `mirrorself` command uses it from now on. `mirrorself process` reads the data you already have with it.".into(),
                "A `mirrorself serve` or agent connection that is already running switches to it when it next processes data; \
                 restart it to switch now."
                    .into(),
            ],
            Some("source") => {
                let mut next: Vec<String> = self
                    .missing_secrets
                    .iter()
                    .map(|s| format!("It fails until you store the secret: `mirrorself sync secret set {s}`."))
                    .collect();
                next.push(format!("`mirrorself sync run {target}` runs it now."));
                next.push(
                    "`mirrorself sync run --due` runs it on schedule, and so does a `mirrorself sync daemon` that is already \
                     running: it picks the recipe up within a minute, without a restart. Nothing runs it if you use neither."
                        .into(),
                );
                next
            }
            _ => Vec::new(),
        }
    }
}

// Filing.

/// The item's own fields as the edit that files it; `None` if the filing
/// has none.
///
/// The rules are `review::Edit`'s. It applies them inside `review::review`,
/// which also stores the decision, so a proposal cannot ask it yet; approval
/// goes through it. `filings_are_refused_exactly_when_an_edit_is` in
/// `tests/proposals.rs` holds the two together.
fn edit_of(f: &Filing) -> Result<Option<Edit>> {
    let line = |what: &str, value: &Option<String>| match value {
        Some(v) => match clean_line(v, MAX_TITLE_CHARS) {
            v if v.is_empty() => Err(invalid(format!("{what} is empty; leave it out to keep what the item has"))),
            v => Ok(Some(v)),
        },
        None => Ok(None),
    };
    if f.item_type.as_deref().is_some_and(|t| !EDIT_TYPES.contains(&t)) {
        return Err(invalid(format!("type must be one of {}", EDIT_TYPES.join(", "))));
    }
    let short_name = |s: &str| {
        !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if f.subtype.as_deref().is_some_and(|s| !short_name(s)) {
        return Err(invalid("subtype must be a short lower-case name such as receipt or itinerary"));
    }
    if let Some(d) = f.date.as_deref().filter(|d| parse_event_time(d).is_none()) {
        return Err(invalid(format!("date '{d}' is not YYYY-MM-DD, YYYY-MM-DDTHH:MM:SS or RFC 3339 with an offset")));
    }
    let edit = Edit {
        title: line("title", &f.title)?,
        item_type: f.item_type.clone(),
        subtype: f.subtype.clone(),
        event_time: f.date.clone(),
        place: line("place", &f.place)?,
        ..Default::default()
    };
    let any = edit.title.is_some() || edit.item_type.is_some() || edit.subtype.is_some() || edit.event_time.is_some() || edit.place.is_some();
    Ok(any.then_some(edit))
}

/// A date as shown to the user: the instant if there is one, and the day.
fn when(start: Option<&str>, local_date: Option<&str>) -> Value {
    match (start, local_date) {
        (Some(s), Some(d)) => json!(format!("{s} (local date {d})")),
        (Some(one), None) | (None, Some(one)) => json!(one),
        (None, None) => Value::Null,
    }
}

fn plan_filing(app: &App, f: &Filing) -> Result<Plan> {
    if !f.item_id.starts_with("item_") {
        return Err(invalid("item_id must be the id of an item (item_…), as query_items returns it"));
    }
    let item = review::show(app.conn(), &f.item_id)?["item"].take();
    if item["status"] == "rejected" {
        return Err(conflict(format!("the user rejected item '{}'; it cannot be filed", f.item_id)));
    }
    let edit = edit_of(f)?;
    let record = match &f.collection {
        Some(collection) => {
            // An agent's session may be older than the format it files into.
            let dict = app.refresh_dictionary()?;
            collections::check_filing(&dict, collection, &f.values)?;
            Some((collection.clone(), f.values.clone()))
        }
        None if !f.values.is_empty() => return Err(invalid("values need a collection: name the data format they belong to")),
        None => None,
    };
    if edit.is_none() && record.is_none() {
        return Err(invalid("nothing to file: give a type, subtype, title, date or place, or a collection with values"));
    }

    let mut fields = Vec::new();
    if let Some(e) = &edit {
        let mut add = |field: &str, before: Value, after: Option<Value>| {
            if let Some(after) = after {
                fields.push(json!({ "field": field, "before": before, "after": after }));
            }
        };
        add("type", item["type"].clone(), e.item_type.as_ref().map(|t| json!(t)));
        add("subtype", item["subtype"].clone(), e.subtype.as_ref().map(|s| json!(s)));
        add("title", item["title"].clone(), e.title.as_ref().map(|t| json!(t)));
        let date = e.event_time.as_deref().and_then(parse_event_time);
        add(
            "date",
            when(item["event_start"].as_str(), item["local_date"].as_str()),
            date.map(|d| when(d.start_utc.as_deref(), d.local_date.as_deref())),
        );
        add("place", item["place"].clone(), e.place.as_ref().map(|p| json!(p)));
    }
    let record_json = match &record {
        Some((collection, values)) => {
            // Filing an item again replaces the record it has.
            let before = collections::record_of(app.conn(), &f.item_id)?
                .map(|r| json!({ "collection": r["collection"], "values": r["fields"] }));
            json!({ "collection": collection, "values": values, "before": before })
        }
        None => Value::Null,
    };
    let now = json!({
        "id": f.item_id, "file_name": item["file_name"], "received_at": item["received_at"], "status": item["status"],
        "type": item["type"], "subtype": item["subtype"], "title": item["title"],
        "date": when(item["event_start"].as_str(), item["local_date"].as_str()), "place": item["place"],
    });
    Ok(Plan {
        target: f.item_id.clone(),
        basis: json!({ "item": now, "fields": fields, "record": record_json }),
        change: json!({ "kind": "filing", "item": now, "fields": fields, "record": record_json }),
        notes: Vec::new(),
        missing_secrets: Vec::new(),
        action: Action::File { item_id: f.item_id.clone(), edit, record },
    })
}

// Files.

/// A change to one file of the home; `details` is added to it.
fn plan_file(kind: &str, target: &str, path: PathBuf, text: &str, details: Value, verify: fn(&App) -> Result<()>) -> Result<Plan> {
    let before = files::read(&path)?;
    if before.as_deref() == Some(text) {
        return Err(conflict(format!("{} already holds exactly this; there is nothing to approve", path.display())));
    }
    let file = json!({ "kind": kind, "file": path.display().to_string(), "before": before, "after": text });
    let mut change = file.clone();
    for (k, v) in details.as_object().into_iter().flatten() {
        change[k] = v.clone();
    }
    Ok(Plan {
        target: target.into(),
        basis: file,
        change,
        notes: Vec::new(),
        missing_secrets: Vec::new(),
        action: Action::Write { path, text: text.into(), before, verify },
    })
}

fn plan_format(app: &App, pack: &str) -> Result<Plan> {
    let dir = app.home().schema_dir();
    let info = packs::check_candidate(&dir, pack)?;
    let collections: Vec<String> = Pack::parse(&info.file, pack.as_bytes())?.collections.into_iter().map(|c| c.id).collect();
    let details = json!({
        "pack": { "name": info.name, "version": info.version, "analytes": info.analytes, "collections": collections }
    });
    let mut plan = plan_file("format", &info.name, dir.join(&info.file), pack, details, |app| {
        Dictionary::load(&app.home().schema_dir()).map(drop)
    })?;
    if info.analytes > 0 {
        plan.notes.push("It changes how lab names and units are read, so your checkup reports are read again the next time data is processed.".into());
    }
    Ok(plan)
}

fn plan_source(app: &App, text: &str) -> Result<Plan> {
    let mut recipes = recipe::parse_file(text).map_err(|e| invalid(format!("{e:#}")))?;
    let (Some(r), true) = (recipes.pop(), recipes.is_empty()) else {
        return Err(invalid("a source is exactly one [[sync]] recipe"));
    };
    check_source(&r)?;
    collections::check_recipe(&*app.refresh_dictionary()?, &r.def.items)?;
    let path = app.home().recipes_dir().join(format!("{}.toml", r.name));
    // The home as it is now: a server read its config when it started.
    for other in Config::load(app.home())?.sync {
        let here = other.file.as_deref() == Some(&*path);
        if other.name == r.name && !here {
            return Err(conflict(format!(
                "a recipe named '{}' is already in {}. Propose another name, or ask the user to change that one",
                r.name,
                other.place()
            )));
        }
        if other.name != r.name && here {
            return Err(conflict(format!(
                "{} also holds the recipe '{}', which replacing the file would remove. Propose another name",
                path.display(),
                other.name
            )));
        }
    }

    let (runs, place) = target_of(&r);
    let needed = r.secret_names();
    let stored = SecretStore::open(app.home(), app.vault().subkeys()).names()?;
    let missing: Vec<String> = needed.iter().filter(|n| !stored.contains(n)).cloned().collect();
    let secrets: Vec<Value> = needed.iter().map(|n| json!({ "name": n, "stored": stored.contains(n), "goes_to": place })).collect();
    let details = json!({ "recipe": r.def, "runs": runs, "goes_to": place, "secrets": secrets });
    let mut plan = plan_file("source", &r.name, path, text, details, |app| runner::check_config(&Config::load(app.home())?))?;
    plan.notes = source_notes(app, &r, runs, &place)?;
    plan.missing_secrets = missing;
    Ok(plan)
}

/// What a run starts or calls: `program` or `server`, and the program or
/// host itself.
fn target_of(r: &Recipe) -> (&'static str, String) {
    match (&r.def.cli, &r.def.mcp) {
        (Some(c), _) => ("program", c.program.clone()),
        (None, Some(m)) => match (&m.command, &m.url) {
            (Some(command), _) => ("program", command.clone()),
            (None, url) => ("server", url_host(url.as_deref().unwrap_or_default()).to_string()),
        },
        (None, None) => unreachable!("checked: a recipe has [sync.cli] or [sync.mcp]"),
    }
}

/// The host a URL really leads to, and its port.
fn url_host(url: &str) -> &str {
    let authority = authority(url);
    authority.rsplit_once('@').map_or(authority, |(_, host)| host)
}

fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '\\', '?', '#']).next().unwrap_or_default()
}

/// Programs that run code or a package named in their arguments.
fn runs_code(program: &str) -> bool {
    let name = Path::new(program).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    [
        "sh", "bash", "zsh", "dash", "fish", "ksh", "env", "python", "node", "deno", "bun", "ruby", "perl", "php", "osascript", "npx", "bunx",
        "uvx", "uv", "pipx", "npm", "docker", "podman", "ssh", "xargs", "sudo", "nohup",
    ]
    .contains(&name)
}

fn source_notes(app: &App, r: &Recipe, runs: &str, place: &str) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    if runs == "program" {
        notes.push(
            "Each run starts this program on your computer with your rights. MirrorSelf cannot check what the program does; \
             approve it only if you know it and every argument it is given."
                .into(),
        );
        if runs_code(place) {
            notes.push("This program runs code or a package that its arguments name, so the arguments decide what happens.".into());
        }
        if !Path::new(place).is_absolute() {
            notes.push(match on_path(place) {
                Some(found) => format!("The name is looked up on PATH at each run. Here that is {}.", found.display()),
                None => "The name is looked up on PATH at each run. Nothing of that name is on PATH here.".into(),
            });
        }
    } else {
        notes.push("Each run sends the tool's arguments to this server over the network, and keeps what it answers.".into());
    }
    if r.adapter == AdapterKind::Mcp {
        notes.push("The run is refused unless the server marks the tool read-only. That mark is the server's own claim.".into());
    }
    if !toml::to_string(&r.def)?.is_ascii() {
        notes.push("It holds characters outside plain ASCII. A letter there can look like another one; check names and addresses.".into());
    }
    if !SOURCES.iter().flat_map(|s| s.raw.iter()).any(|p| p.kinds.contains(&r.def.kind.as_str())) {
        notes.push(format!("Nothing in this build reads the kind '{}': responses would be stored, and not turned into records.", r.def.kind));
    }
    if let Some(cursor) = state::load(app.conn(), &r.name)?.cursor {
        notes.push(format!("A recipe of this name ran before, up to {cursor}. This one continues from there."));
    }
    Ok(notes)
}

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(program)).find(|p| p.is_file())
}

// What a proposed recipe may not do, beyond the checks every recipe gets.

fn check_source(r: &Recipe) -> Result<()> {
    let program = r.def.cli.as_ref().map(|c| &c.program).or(r.def.mcp.as_ref().and_then(|m| m.command.as_ref()));
    if let Some(p) = program.filter(|p| p.contains('/') && !p.starts_with('/')) {
        return Err(invalid(format!(
            "'{p}' depends on the directory the sync runs in: give the program's full path, or a bare name to look up on PATH"
        )));
    }
    if let Some(url) = r.def.mcp.as_ref().and_then(|m| m.url.as_deref()) {
        if authority(url).contains('@') {
            return Err(invalid("mcp.url holds a user name or password before the host; leave it out"));
        }
        let query = url.split_once('?').map_or("", |(_, q)| q);
        if query.split('&').filter_map(|p| p.split_once('=')).any(|(k, v)| names_secret(k) && !v.is_empty()) {
            return Err(invalid(SECRET_FOUND));
        }
    }
    let args = r.def.cli.as_ref().map(|c| &c.args).or(r.def.mcp.as_ref().map(|m| &m.args));
    if args.is_some_and(|a| args_hold_secret(a)) {
        return Err(invalid(SECRET_FOUND));
    }
    let arguments = r.def.mcp.as_ref().map(|m| &m.arguments);
    if arguments.into_iter().flatten().any(|(k, v)| names_secret(k) && v.as_str().is_some_and(is_literal)) {
        return Err(invalid(SECRET_FOUND));
    }
    Ok(())
}

fn is_literal(value: &str) -> bool {
    !value.is_empty() && !value.contains("{{")
}

/// Whether a parameter of this name carries a credential. `page_token` and
/// the like do not.
fn names_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace('-', "_");
    let secret = ["password", "passwd", "secret", "api_key", "apikey", "access_token", "auth_token", "private_key", "bearer"];
    name == "token" || secret.iter().any(|s| name.ends_with(s))
}

fn args_hold_secret(args: &[String]) -> bool {
    args.iter().enumerate().any(|(i, arg)| {
        let lower = arg.to_ascii_lowercase();
        if ["authorization:", "proxy-authorization:", "cookie:", "bearer "].iter().any(|h| lower.contains(h)) {
            return true;
        }
        let Some(flag) = arg.strip_prefix('-') else { return false };
        let flag = flag.trim_start_matches('-');
        match flag.split_once('=') {
            Some((name, value)) => names_secret(name) && is_literal(value),
            None => names_secret(flag) && args.get(i + 1).is_some_and(|v| is_literal(v) && !v.starts_with('-')),
        }
    })
}

/// Whether the text holds a token of a well-known shape. It catches a slip,
/// not someone who hides one.
pub fn has_token(text: &str) -> bool {
    const PREFIXES: &[&str] = &["ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-", "AKIA", "AIza", "eyJhbGci"];
    let words: BTreeSet<&str> = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).collect();
    words.iter().any(|w| w.len() >= 20 && PREFIXES.iter().any(|p| w.starts_with(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_the_one_a_request_goes_to() {
        for (url, host) in [
            ("https://api.example.test/mcp", "api.example.test"),
            ("https://api.example.test:8443?x=1", "api.example.test:8443"),
            ("https://api.example.test@other.test/mcp", "other.test"),
            ("https://other.test\\@api.example.test/", "other.test"),
            ("http://127.0.0.1:9000/", "127.0.0.1:9000"),
        ] {
            assert_eq!(url_host(url), host, "{url}");
        }
    }

    #[test]
    fn credentials_are_recognised_by_name_and_shape() {
        let args = |list: &[&str]| args_hold_secret(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        for bad in [
            &["--token", "abc"][..],
            &["--api-key=abc"],
            &["-H", "Authorization: Bearer abc"],
            &["--db-password", "hunter2"],
        ] {
            assert!(args(bad), "{bad:?}");
        }
        for good in [&["--token-file", "/run/token"][..], &["--page-token", "abc"], &["--password", "--quiet"], &["token", "abc"], &["--token"]] {
            assert!(!args(good), "{good:?}");
        }
        assert!(has_token("url?x=ghp_0123456789abcdefghij"));
        assert!(!has_token("sk-short and a-very-long-hyphenated-identifier-name"));
    }

    #[test]
    fn programs_that_run_their_arguments_are_named() {
        for p in ["sh", "/bin/bash", "python3.12", "/usr/bin/env", "npx"] {
            assert!(runs_code(p), "{p}");
        }
        for p in ["lark-cli", "/usr/bin/curl", "gh"] {
            assert!(!runs_code(p), "{p}");
        }
    }
}
