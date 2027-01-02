//! Conversations with agents and the agents' memory, kept apart per agent
//! (`docs/agent-traces.md`).
//!
//! An *agent bundle* is a folder or zip with an `agent.toml`, transcripts
//! under `conversations/` and memory files under `memory/`. [`files`] reads
//! one from a zip, a folder or an agent installed on this computer;
//! [`store`] puts its files into the vault unchanged (kind [`KIND_FILE`])
//! with one [`BundleList`] (kind [`KIND_LIST`]) saying which agent they
//! belong to. The agent is named in the list and not in a file's label,
//! because the vault keeps identical bytes once, under their first label.
//!
//! - `agents.bundle` loads a list into `agent_bundles` and `agent_files`.
//! - `agents.decision` copies share, split, delete and restore decisions
//!   into `ops_log`.
//! - `agents.index` (after links) reads the transcripts that changed and
//!   works out each agent's memory history, following the decisions.
//! - `agents.search` (after the search index) adds what is shared.

pub mod decisions;
pub mod files;
mod index;
pub mod parse;
pub mod query;
mod secrets;
pub mod store;

use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::pipeline::Processor;
use crate::sources::{GlobalStage, ImportSpec, RawProcessor, Source};

/// Name on the command line: `mirrorself import agent …`.
pub const IMPORT: &str = "agent";
/// `raw_objects.source` of lists and files.
pub const SOURCE_NAME: &str = "agents";
/// `raw_objects.kind` of a stored [`BundleList`].
pub const KIND_LIST: &str = "agent_bundle";
/// `raw_objects.kind` of a transcript or memory file, or the tail of one.
pub const KIND_FILE: &str = "agent_file";
/// `raw_objects.kind` of a share, split, delete or restore decision.
pub const KIND_DECISION: &str = "agent_decision";

/// Bundle format this build reads and writes.
pub const FORMAT: u32 = 1;
/// Products `agent.app` may name.
pub const APPS: &[&str] = &["claude-code", "codex", "chatgpt", "claude-ai", "other"];

pub static SOURCE: Source = Source {
    imports: &[ImportSpec {
        name: IMPORT,
        source: SOURCE_NAME,
        kind: KIND_LIST,
        expects: "an agent bundle: a zip of a folder with an agent.toml (docs/agent-traces.md)",
        detect: files::detect_zip,
        auto_detect: true,
        unpack: Some(store::unpack),
    }],
    raw: &[
        RawProcessor {
            processor: Processor { name: "agents.bundle", version: "1.0.0" },
            kinds: &[KIND_LIST],
            load: index::load_list,
            clear: index::clear_lists,
        },
        RawProcessor {
            processor: Processor { name: "agents.decision", version: "1.0.0" },
            kinds: &[KIND_DECISION],
            load: decisions::load,
            clear: decisions::keep,
        },
    ],
    post_link: &[GlobalStage { processor: index::INDEX, run: index::run }],
    post_index: &[GlobalStage {
        processor: Processor { name: "agents.search", version: "1.0.0" },
        run: index::search_rows,
    }],
    derived_tables: &[
        "agent_files",
        "agent_bundles",
        "agents",
        "agent_sessions",
        "agent_messages",
        "agent_memory",
        "agent_paths",
        "agent_index",
    ],
    ..Source::empty("agents")
};

/// Which agent a bundle is, from `[agent]` in `agent.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInfo {
    pub id: String,
    #[serde(default = "other_app")]
    pub app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn other_app() -> String {
    "other".into()
}

/// What one import of one agent held, as stored in the vault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleList {
    pub format: u32,
    pub agent: AgentInfo,
    /// RFC 3339, in the offset of the place it was taken.
    pub taken_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversations_format: Option<String>,
    /// Projects whose memory this import holds completely, so an entry it
    /// lacks was forgotten. `null` stands for memory without a project.
    pub memory_complete: Vec<Option<String>>,
    /// In path order.
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    /// Canonical bundle path ([`Place::path`]).
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    /// Raw objects whose contents, joined in order, are the file.
    pub chunks: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    Conversations,
    Memory,
}

impl Area {
    fn dir(self) -> &'static str {
        match self {
            Area::Conversations => "conversations",
            Area::Memory => "memory",
        }
    }
}

/// Where a file sits in a bundle: `<area>/<project>/<rest>`, or
/// `<area>/<rest>` without a project. `_` stands for "no project" when the
/// files have folders of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub area: Area,
    pub project: Option<String>,
    pub rest: String,
}

const NO_PROJECT: &str = "_";

impl Place {
    /// `None` for anything that is not a file under one of the two folders.
    pub fn parse(path: &str) -> Option<Self> {
        let (top, inner) = path.split_once('/')?;
        let area = match top {
            "conversations" => Area::Conversations,
            "memory" => Area::Memory,
            _ => return None,
        };
        let (project, rest) = match inner.split_once('/') {
            None => (None, inner),
            Some((NO_PROJECT, rest)) => (None, rest),
            Some((project, rest)) => (Some(project.to_string()), rest),
        };
        (!rest.is_empty()).then(|| Self { area, project, rest: rest.to_string() })
    }

    /// The one spelling used for this place in lists and in the index.
    pub fn path(&self) -> String {
        let dir = self.area.dir();
        match &self.project {
            Some(p) => format!("{dir}/{p}/{}", self.rest),
            None if self.rest.contains('/') => format!("{dir}/{NO_PROJECT}/{}", self.rest),
            None => format!("{dir}/{}", self.rest),
        }
    }
}

/// Checks an agent id: lower-case letters, digits, `.`, `_` and `-`.
pub fn check_id(id: &str) -> anyhow::Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
        && id.bytes().any(|b| b.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("agent id '{id}' must be 1 to 64 of a-z, 0-9, '.', '_' and '-'")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_have_one_spelling() {
        let p = |s: &str| Place::parse(s).map(|p| (p.project.clone(), p.rest.clone(), p.path()));
        assert_eq!(p("memory/a.md"), Some((None, "a.md".into(), "memory/a.md".into())));
        assert_eq!(p("memory/_/a.md"), Some((None, "a.md".into(), "memory/a.md".into())));
        assert_eq!(p("memory/_/x/a.md"), Some((None, "x/a.md".into(), "memory/_/x/a.md".into())));
        assert_eq!(
            p("conversations/garden/s/subagents/a.jsonl"),
            Some((Some("garden".into()), "s/subagents/a.jsonl".into(), "conversations/garden/s/subagents/a.jsonl".into()))
        );
        for outside in ["agent.toml", "notes/a.md", "memory", "memory/", "memory/garden/"] {
            assert_eq!(p(outside), None, "{outside}");
        }
    }

    #[test]
    fn ids() {
        for ok in ["claude-code", "a", "codex.work_2"] {
            assert!(check_id(ok).is_ok(), "{ok}");
        }
        for bad in ["", "Claude", "a b", "../x", "..", "-", &"a".repeat(65)] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
    }
}
