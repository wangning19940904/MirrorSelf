//! Reading bundles: from a zip, from a folder, and from the agents installed
//! on this computer. Nothing here writes; [`super::store`] does.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use zip::ZipArchive;

use super::{check_id, parse, AgentInfo, Place, APPS, FORMAT};
use crate::error::invalid;

const MANIFEST: &str = "agent.toml";
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
/// Limits on what a zip may unpack to, so a small upload cannot fill the disk.
const MAX_ENTRIES: usize = 100_000;
const MAX_UNPACKED_BYTES: u64 = 2 << 30;
const MAX_DEPTH: usize = 32;

/// `agent.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    /// A TOML date-time or a string.
    taken_at: Option<toml::Value>,
    agent: AgentInfo,
    #[serde(default)]
    conversations: ConversationsTable,
    #[serde(default)]
    memory: MemoryTable,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversationsTable {
    format: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryTable {
    #[serde(default)]
    complete: bool,
}

/// One agent's files, not yet stored.
#[derive(Debug)]
pub struct Bundle {
    pub agent: AgentInfo,
    pub taken_at: Option<String>,
    pub conversations_format: Option<String>,
    pub memory_complete: BTreeSet<Option<String>>,
    /// Canonical path → where to read it.
    pub files: BTreeMap<String, Origin>,
    /// Files outside `conversations/` and `memory/`, which are not stored.
    pub ignored: usize,
}

#[derive(Debug, Clone)]
pub enum Origin {
    Disk(PathBuf),
    Zip(usize),
}

/// The bundles of one import, and the means to read their files one by one.
pub struct Bundles<'a> {
    pub list: Vec<Bundle>,
    zip: Option<RefCell<ZipArchive<Cursor<&'a [u8]>>>>,
}

impl Bundles<'_> {
    pub fn read(&self, origin: &Origin) -> Result<Vec<u8>> {
        match origin {
            Origin::Disk(path) => fs::read(path).with_context(|| format!("reading {}", path.display())),
            Origin::Zip(i) => {
                let mut zip = self.zip.as_ref().expect("zip entries come from a zip").borrow_mut();
                read_entry(&mut zip, *i, MAX_UNPACKED_BYTES)
            }
        }
    }
}

fn parse_manifest(text: &str, place: &str) -> Result<Manifest> {
    let m: Manifest = toml::from_str(text).map_err(|e| invalid(format!("{place}: {}", e.to_string().trim_end())))?;
    if m.format != FORMAT {
        return Err(invalid(format!("{place}: format {} is not supported (this build reads format {FORMAT})", m.format)));
    }
    check_id(&m.agent.id)?;
    if !APPS.contains(&m.agent.app.as_str()) {
        return Err(invalid(format!("{place}: app '{}' must be one of {}", m.agent.app, APPS.join(", "))));
    }
    if let Some(f) = &m.conversations.format {
        if !parse::FORMATS.contains(&f.as_str()) {
            return Err(invalid(format!("{place}: conversations.format '{f}' must be one of {}", parse::FORMATS.join(", "))));
        }
    }
    Ok(m)
}

/// A bundle from its manifest and the relative paths below its folder.
/// `folders` are paths that exist as folders, which matters for memory: an
/// empty project folder says the agent remembers nothing there.
fn assemble(manifest: Manifest, place: &str, files: Vec<(String, Origin)>, folders: &[String]) -> Result<Bundle> {
    let taken_at = match manifest.taken_at {
        None => None,
        Some(toml::Value::String(s)) => Some(s),
        Some(toml::Value::Datetime(d)) => Some(d.to_string()),
        Some(_) => return Err(invalid(format!("{place}: taken_at must be a date and time"))),
    };
    let mut bundle = Bundle {
        agent: manifest.agent,
        taken_at,
        conversations_format: manifest.conversations.format,
        memory_complete: BTreeSet::new(),
        files: BTreeMap::new(),
        ignored: 0,
    };
    for (path, origin) in files {
        if path == MANIFEST {
            continue;
        }
        let Some(p) = Place::parse(&path) else {
            bundle.ignored += 1;
            continue;
        };
        if manifest.memory.complete && p.area == super::Area::Memory {
            bundle.memory_complete.extend([None, p.project.clone()]);
        }
        if bundle.files.insert(p.path(), origin).is_some() {
            return Err(invalid(format!("{place}: {path} is in the bundle twice")));
        }
    }
    if manifest.memory.complete {
        for f in folders {
            match f.split('/').collect::<Vec<_>>()[..] {
                ["memory"] => drop(bundle.memory_complete.insert(None)),
                ["memory", p] if p != super::NO_PROJECT => drop(bundle.memory_complete.insert(Some(p.to_string()))),
                _ => {}
            }
        }
    }
    if bundle.files.is_empty() && bundle.memory_complete.is_empty() {
        return Err(invalid(format!("{place}: no files under conversations/ or memory/ next to it")));
    }
    Ok(bundle)
}

// ---- zip ------------------------------------------------------------------

/// Files that archivers and Finder add, and hidden files.
fn is_junk(path: &str) -> bool {
    path.split('/').any(|c| c == "__MACOSX" || c.starts_with('.'))
}

fn is_manifest(path: &str) -> bool {
    path.rsplit('/').next() == Some(MANIFEST) && !is_junk(path)
}

/// `ImportSpec::detect`: a zip with an `agent.toml` in it.
pub fn detect_zip(_name: Option<&str>, content: &[u8]) -> Option<&'static str> {
    if !content.starts_with(b"PK\x03\x04") {
        return None;
    }
    let zip = ZipArchive::new(Cursor::new(content)).ok()?;
    let found = zip.file_names().any(is_manifest);
    found.then_some("application/zip")
}

fn read_entry(zip: &mut ZipArchive<Cursor<&[u8]>>, i: usize, limit: u64) -> Result<Vec<u8>> {
    let entry = zip.by_index(i).map_err(|e| invalid(format!("the zip cannot be read: {e}")))?;
    let name = entry.name().to_string();
    let mut out = Vec::new();
    // The declared size is the sender's claim; stop at the limit regardless.
    entry
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| invalid(format!("{name} in the zip cannot be read: {e}")))?;
    if out.len() as u64 > limit {
        return Err(invalid(format!("{name} in the zip is larger than {limit} bytes")));
    }
    Ok(out)
}

/// Every folder with an `agent.toml` in the zip is one bundle.
pub fn from_zip(content: &[u8]) -> Result<Bundles<'_>> {
    let mut zip = ZipArchive::new(Cursor::new(content)).map_err(|e| invalid(format!("not a readable zip: {e}")))?;
    if zip.len() > MAX_ENTRIES {
        return Err(invalid(format!("the zip has more than {MAX_ENTRIES} entries")));
    }
    let (mut files, mut folders, mut total) = (Vec::new(), Vec::new(), 0u64);
    for i in 0..zip.len() {
        let e = zip.by_index_raw(i).map_err(|e| invalid(format!("the zip cannot be read: {e}")))?;
        let name = e.name().to_string();
        let unsafe_path = name.starts_with('/')
            || name.contains(['\\', '\0'])
            || name.trim_end_matches('/').split('/').any(|c| matches!(c, "" | "." | ".."));
        if unsafe_path {
            return Err(invalid(format!("the zip has an unsafe path: {name:?}")));
        }
        if e.unix_mode().is_some_and(|m| m & 0o170_000 == 0o120_000) {
            return Err(invalid(format!("the zip holds a link, which is not followed: {name:?}")));
        }
        if is_junk(&name) {
            continue;
        }
        if e.is_dir() {
            folders.push(name.trim_end_matches('/').to_string());
            continue;
        }
        total = total.saturating_add(e.size());
        files.push((name, i));
    }
    if total > MAX_UNPACKED_BYTES {
        return Err(invalid(format!("the zip unpacks to more than {} GiB", MAX_UNPACKED_BYTES >> 30)));
    }

    // Outermost first; an agent.toml inside another bundle is just a file.
    let mut roots: Vec<(String, usize)> = files
        .iter()
        .filter(|(n, _)| is_manifest(n))
        .map(|(n, i)| (n[..n.len() - MANIFEST.len()].to_string(), *i))
        .collect();
    roots.sort_by_key(|(r, _)| (r.matches('/').count(), r.clone()));
    let mut kept: Vec<(String, usize)> = Vec::new();
    for (root, i) in roots {
        if !kept.iter().any(|(k, _)| root.starts_with(k.as_str())) {
            kept.push((root, i));
        }
    }

    let mut list = Vec::new();
    for (root, i) in &kept {
        let place = format!("{root}{MANIFEST}");
        let text = String::from_utf8(read_entry(&mut zip, *i, MAX_MANIFEST_BYTES)?)
            .map_err(|_| invalid(format!("{place} is not UTF-8 text")))?;
        let below = |n: &String| n.strip_prefix(root.as_str()).map(str::to_string);
        let inside = files.iter().filter_map(|(n, i)| below(n).map(|r| (r, Origin::Zip(*i)))).collect();
        let folders: Vec<String> = folders.iter().filter_map(below).collect();
        list.push(assemble(parse_manifest(&text, &place)?, &place, inside, &folders)?);
    }
    check_distinct(&list)?;
    Ok(Bundles { list, zip: Some(RefCell::new(zip)) })
}

fn check_distinct(list: &[Bundle]) -> Result<()> {
    if list.is_empty() {
        return Err(invalid(format!("no {MANIFEST} found (docs/agent-traces.md describes the folder)")));
    }
    let mut seen = BTreeSet::new();
    match list.iter().find(|b| !seen.insert(b.agent.id.as_str())) {
        Some(b) => Err(invalid(format!("two bundles here are both agent '{}'", b.agent.id))),
        None => Ok(()),
    }
}

// ---- folders --------------------------------------------------------------

/// Files below `dir` in a stable order, as `/`-separated relative paths,
/// and the folders among them. Hidden files and links are left out.
fn walk(dir: &Path, prefix: &str, depth: usize, files: &mut Vec<(String, PathBuf)>, folders: &mut Vec<String>) -> Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let mut entries = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for e in entries {
        // A name that is not UTF-8 has no place in a list.
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        if name.starts_with('.') {
            continue;
        }
        let kind = e.file_type()?;
        let rel = format!("{prefix}{name}");
        if kind.is_dir() {
            folders.push(rel.clone());
            walk(&e.path(), &format!("{rel}/"), depth + 1, files, folders)?;
        } else if kind.is_file() {
            files.push((rel, e.path()));
        }
    }
    Ok(())
}

/// A folder with an `agent.toml`, or a folder of such folders.
pub fn from_dir(dir: &Path) -> Result<Bundles<'static>> {
    let mut roots = Vec::new();
    if dir.join(MANIFEST).is_file() {
        roots.push(dir.to_path_buf());
    } else {
        for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let p = e?.path();
            if p.join(MANIFEST).is_file() {
                roots.push(p);
            }
        }
        roots.sort();
    }
    let mut list = Vec::new();
    for root in roots {
        let manifest = root.join(MANIFEST);
        let place = manifest.display().to_string();
        let text = fs::read_to_string(&manifest).with_context(|| format!("reading {place}"))?;
        let (mut files, mut folders) = (Vec::new(), Vec::new());
        walk(&root, "", 0, &mut files, &mut folders)?;
        let files = files.into_iter().map(|(rel, path)| (rel, Origin::Disk(path))).collect();
        list.push(assemble(parse_manifest(&text, &place)?, &place, files, &folders)?);
    }
    check_distinct(&list)?;
    Ok(Bundles { list, zip: None })
}

// ---- agents on this computer -----------------------------------------------

/// Products [`collect`] can read from this computer.
pub const COLLECTED: &[&str] = &["claude-code", "codex"];

/// Where `app` keeps its files: its own environment variable, else the
/// usual folder in `user_home`.
pub fn default_root(app: &str, user_home: &Path) -> Result<PathBuf> {
    let (var, dir) = match app {
        "claude-code" => ("CLAUDE_CONFIG_DIR", ".claude"),
        "codex" => ("CODEX_HOME", ".codex"),
        other => return Err(not_collected(other)),
    };
    Ok(std::env::var_os(var).filter(|v| !v.is_empty()).map_or_else(|| user_home.join(dir), PathBuf::from))
}

fn not_collected(app: &str) -> anyhow::Error {
    invalid(format!("--app '{app}' must be one of {}", COLLECTED.join(", ")))
}

/// Builds a bundle from an installed agent: its transcripts and memory, and
/// nothing else under `root` (settings and credentials live there too).
pub fn collect(app: &str, root: &Path, user_home: &Path, id: Option<&str>) -> Result<Bundles<'static>> {
    let (name, files, memory_complete) = match app {
        "claude-code" => claude_code(root, user_home)?,
        "codex" => codex(root, user_home)?,
        other => return Err(not_collected(other)),
    };
    if files.is_empty() {
        return Err(invalid(format!("no conversations or memory found in {}", root.display())));
    }
    let id = id.unwrap_or(app).to_string();
    check_id(&id)?;
    let bundle = Bundle {
        agent: AgentInfo { id, app: app.into(), name: Some(name.into()), note: None },
        taken_at: None,
        conversations_format: None,
        memory_complete,
        files,
        ignored: 0,
    };
    Ok(Bundles { list: vec![bundle], zip: None })
}

type Collected = (&'static str, BTreeMap<String, Origin>, BTreeSet<Option<String>>);

/// Claude Code names a project's folder after its path, with everything but
/// letters and digits replaced by `-`.
fn slug(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

const WORKTREES: &str = "--claude-worktrees-";

/// A short, stable project name: the folder's path below the home folder
/// (`Projects-garden-planner`). A Claude Code worktree counts as its
/// repository. It depends on this path alone, so a project keeps its name
/// whatever else is imported.
fn project_name(path_slug: &str, user_home: &Path) -> String {
    let repo = path_slug.split(WORKTREES).next().unwrap_or(path_slug);
    let home = slug(&user_home.to_string_lossy());
    let below = match repo.strip_prefix(home.as_str()) {
        Some("") => "home",
        Some(rest) if rest.starts_with('-') => rest,
        _ => repo,
    };
    let name = below.trim_matches('-');
    if name.is_empty() { "home".into() } else { name.into() }
}

fn add(files: &mut BTreeMap<String, Origin>, path: String, from: PathBuf) {
    let place = Place::parse(&path).expect("collected paths are under conversations/ or memory/");
    // A repository's own folder sorts before its worktrees', so it wins.
    files.entry(place.path()).or_insert(Origin::Disk(from));
}

/// Files below `dir`, or none when it does not exist.
fn below(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if dir.is_dir() {
        walk(dir, "", 0, &mut files, &mut Vec::new())?;
    }
    Ok(files)
}

fn claude_code(root: &Path, user_home: &Path) -> Result<Collected> {
    let mut files = BTreeMap::new();
    let mut complete = BTreeSet::from([None]);
    let projects = root.join("projects");
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    if projects.is_dir() {
        for e in fs::read_dir(&projects).with_context(|| format!("reading {}", projects.display()))? {
            let e = e?;
            if let (true, Some(name)) = (e.file_type()?.is_dir(), e.file_name().to_str()) {
                dirs.push((name.to_string(), e.path()));
            }
        }
    }
    dirs.sort();
    for (path_slug, dir) in dirs {
        let project = project_name(&path_slug, user_home);
        for (rel, path) in below(&dir)? {
            let parts: Vec<&str> = rel.split('/').collect();
            let keep = match parts[..] {
                [f] => f.ends_with(".jsonl").then(|| format!("conversations/{project}/{rel}")),
                ["memory", ..] => Some(format!("memory/{project}/{}", &rel["memory/".len()..])),
                [_, "subagents", ..] => {
                    (rel.ends_with(".jsonl") || rel.ends_with(".meta.json")).then(|| format!("conversations/{project}/{rel}"))
                }
                _ => None,
            };
            if let Some(to) = keep {
                add(&mut files, to, path);
            }
        }
        complete.insert(Some(project));
    }
    let own = root.join("CLAUDE.md");
    if own.is_file() {
        add(&mut files, "memory/CLAUDE.md".into(), own);
    }
    Ok(("Claude Code", files, complete))
}

fn codex(root: &Path, user_home: &Path) -> Result<Collected> {
    let mut files = BTreeMap::new();
    for dir in ["sessions", "archived_sessions"] {
        for (rel, path) in below(&root.join(dir))? {
            let name = rel.rsplit('/').next().unwrap_or(&rel);
            if !name.ends_with(".jsonl") {
                continue;
            }
            // Archiving moves a transcript; its name stays the same.
            let folder = codex_cwd(&path)?.map_or(super::NO_PROJECT.to_string(), |cwd| project_name(&slug(&cwd), user_home));
            add(&mut files, format!("conversations/{folder}/{name}"), path);
        }
    }
    for (rel, path) in below(&root.join("memories"))? {
        if rel.ends_with(".md") {
            add(&mut files, format!("memory/{}/{rel}", super::NO_PROJECT), path);
        }
    }
    let own = root.join("AGENTS.md");
    if own.is_file() {
        add(&mut files, "memory/AGENTS.md".into(), own);
    }
    Ok(("Codex", files, BTreeSet::from([None])))
}

/// The working directory in a Codex transcript's first line.
fn codex_cwd(path: &Path) -> Result<Option<String>> {
    let file = fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut first = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut first)?;
    let meta: Value = serde_json::from_slice(&first).unwrap_or(Value::Null);
    Ok(meta["payload"]["cwd"].as_str().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names_are_short_and_fold_worktrees() {
        let home = Path::new("/Users/example");
        let name = |p: &str| project_name(&slug(p), home);
        assert_eq!(name("/Users/example/Projects/garden.planner"), "Projects-garden-planner");
        assert_eq!(name("/Users/example/Projects/garden/.claude/worktrees/fix-1"), "Projects-garden");
        assert_eq!(name("/Users/example"), "home");
        assert_eq!(name("/Users/example2/x"), "Users-example2-x");
        assert_eq!(name("/srv/app"), "srv-app");
        assert_eq!(name("/"), "home");
    }

    #[test]
    fn manifests_refuse_what_they_do_not_know() {
        let ok = parse_manifest("format = 1\n[agent]\nid = \"a\"\n", "agent.toml").unwrap();
        assert_eq!((ok.agent.app.as_str(), ok.memory.complete), ("other", false));
        for (bad, why) in [
            ("format = 2\n[agent]\nid = \"a\"", "format 2"),
            ("format = 1\n[agent]\nid = \"A\"", "agent id"),
            ("format = 1\n[agent]\nid = \"a\"\nnmae = \"x\"", "nmae"),
            ("format = 1\n[agent]\nid = \"a\"\napp = \"cursor\"", "app 'cursor'"),
            ("format = 1\n[agent]\nid = \"a\"\n[conversations]\nformat = \"atif\"", "conversations.format 'atif'"),
            ("format = 1", "agent"),
        ] {
            let e = parse_manifest(bad, "agent.toml").unwrap_err().to_string();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }
}
