//! Transcript parsers. Each turns one file, in the format its product wrote
//! it, into sessions and message parts. They never fail on a line they do
//! not know: products add row types all the time, and the original is kept.
//!
//! The one thing they must not get wrong is who wrote a message. A
//! transcript's `user` role also carries reminders, notifications and other
//! agents' words, so [`Author::Human`] needs a positive marker in the file;
//! without one the author is [`Author::Unknown`].

mod claude_code;
mod codex;
mod simple;

use serde_json::Value;

use super::secrets::redact;
use crate::importers::files::{clean_line, truncate_chars, MAX_TEXT_CHARS, MAX_TITLE_CHARS};

pub const CLAUDE_CODE: &str = "claude-code";
pub const CODEX: &str = "codex";
pub const SIMPLE: &str = "simple";
/// Formats `conversations.format` may name.
pub const FORMATS: &[&str] = &[CLAUDE_CODE, CODEX, SIMPLE];

/// Characters kept of a tool's input or output.
pub const MAX_TOOL_CHARS: usize = 2_000;
/// Extra text examined for credentials, so that one cut by the limit is
/// still recognised.
const LOOKAHEAD_CHARS: usize = 4_000;
const TITLE_FROM_TEXT_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Author {
    Human,
    Agent,
    Peer,
    Tool,
    Harness,
    Unknown,
}

impl Author {
    pub fn as_str(self) -> &'static str {
        match self {
            Author::Human => "human",
            Author::Agent => "agent",
            Author::Peer => "peer",
            Author::Tool => "tool",
            Author::Harness => "harness",
            Author::Unknown => "unknown",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Author::Human, Author::Agent, Author::Peer, Author::Tool, Author::Harness, Author::Unknown]
            .into_iter()
            .find(|a| a.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    ToolCall,
    ToolResult,
    Reasoning,
    /// A compacted context: written by a machine, whatever its role says.
    Summary,
    /// An image or a file in a message; only its presence is kept.
    Attachment,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::ToolCall => "tool_call",
            Kind::ToolResult => "tool_result",
            Kind::Reasoning => "reasoning",
            Kind::Summary => "summary",
            Kind::Attachment => "attachment",
        }
    }
}

/// A moment as the file wrote it. `Z` says nothing about where the user
/// was, so it leaves the offset open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub utc: String,
    pub offset: Option<i32>,
}

fn stamp(s: &str) -> Option<Stamp> {
    let dt = chrono::DateTime::parse_from_rfc3339(s).ok()?;
    let zulu = s.ends_with(['Z', 'z']);
    Some(Stamp { utc: crate::time::utc_string(&dt), offset: (!zulu).then(|| dt.offset().local_minus_utc()) })
}

/// One piece of a message: a paragraph of text, a tool call, its output.
#[derive(Debug, Clone)]
pub struct Part {
    /// [`Session::native`] of the session it belongs to.
    pub session: String,
    /// The product's message id; the line number stands in when it has none.
    pub native: Option<String>,
    /// Position inside the message.
    pub part: u32,
    /// 1-based line in the file.
    pub line: u32,
    pub ts: Option<Stamp>,
    pub author: Author,
    pub kind: Kind,
    /// Without credentials, and cut for tools.
    pub text: String,
    /// Characters in the original.
    pub chars: usize,
    pub tool: Option<String>,
    pub call_id: Option<String>,
    pub is_error: Option<bool>,
    pub pasted: bool,
    pub model: Option<String>,
}

impl Part {
    fn new(session: &str, line: usize, author: Author, kind: Kind, text: &str) -> Self {
        let (text, chars) = keep(kind, text);
        Self {
            session: session.to_string(),
            native: None,
            part: 0,
            line: line as u32 + 1,
            ts: None,
            author,
            kind,
            text,
            chars,
            tool: None,
            call_id: None,
            is_error: None,
            pasted: false,
            model: None,
        }
    }
}

/// The text the index keeps, and the length of the original.
fn keep(kind: Kind, text: &str) -> (String, usize) {
    let max = if matches!(kind, Kind::ToolCall | Kind::ToolResult) { MAX_TOOL_CHARS } else { MAX_TEXT_CHARS };
    let window = match text.char_indices().nth(max + LOOKAHEAD_CHARS) {
        Some((i, _)) => &text[..i],
        None => text,
    };
    (truncate_chars(redact(window).into_owned(), max).0, text.chars().count())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub native: String,
    pub title: Option<String>,
    /// For a subagent: the native id of the session that started it.
    pub parent: Option<String>,
    /// And the id of the tool call that did.
    pub parent_call: Option<String>,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub sessions: Vec<Session>,
    pub parts: Vec<Part>,
}

/// What a parser knows besides the file's bytes.
pub struct FileCtx<'a> {
    /// Canonical bundle path.
    pub path: &'a str,
    /// The `.meta.json` next to a Claude Code subagent transcript.
    pub sidecar: Option<&'a Value>,
}

/// Non-empty lines with their 0-based numbers.
fn lines(content: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    content
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(content)
        .split(|&b| b == b'\n')
        .enumerate()
        .filter(|(_, l)| l.iter().any(|b| !b.is_ascii_whitespace()))
}

/// The format of a transcript, from its first lines.
pub fn detect(content: &[u8]) -> Option<&'static str> {
    for (i, (_, line)) in lines(content).take(200).enumerate() {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            if i == 0 {
                return None;
            }
            continue;
        };
        if i == 0 && v["type"] == "session_meta" && v["payload"].is_object() {
            return Some(CODEX);
        }
        if i == 0 && v["author"].is_string() && v["text"].is_string() {
            return Some(SIMPLE);
        }
        if v["sessionId"].is_string() && v["uuid"].is_string() && v["type"].is_string() {
            return Some(CLAUDE_CODE);
        }
    }
    None
}

/// Reads a transcript. The error says why it was not read; it is shown to
/// the user and never stops the pipeline.
pub fn parse(content: &[u8], format: Option<&str>, ctx: &FileCtx<'_>) -> Result<(&'static str, Parsed), String> {
    let format = match format {
        Some(f) => FORMATS.iter().find(|k| **k == f).copied().ok_or_else(|| format!("unknown format '{f}'"))?,
        None => detect(content).ok_or("not in a format this build reads")?,
    };
    let mut parsed = match format {
        CLAUDE_CODE => claude_code::parse(content, ctx),
        CODEX => codex::parse(content, ctx),
        _ => simple::parse(content, ctx)?,
    };
    if parsed.parts.is_empty() {
        return Err("no messages found".into());
    }
    for s in &mut parsed.sessions {
        let own = s.title.take().map(|t| clean_line(&redact(&t), MAX_TITLE_CHARS)).filter(|t| !t.is_empty());
        s.title = own.or_else(|| first_words(&parsed.parts, &s.native));
    }
    Ok((format, parsed))
}

/// A title for a session that has none: how the first request begins.
fn first_words(parts: &[Part], session: &str) -> Option<String> {
    [Author::Human, Author::Peer, Author::Unknown].into_iter().find_map(|who| {
        parts
            .iter()
            .filter(|p| p.session == session && p.author == who && p.kind == Kind::Text && !p.pasted)
            .find_map(|p| p.text.lines().map(|l| clean_line(l, TITLE_FROM_TEXT_CHARS)).find(|l| !l.is_empty()))
    })
}

/// Joins the text of a tool result, which is a string or a list of blocks.
fn block_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match (b["text"].as_str(), b["type"].as_str()) {
                (Some(t), _) => t.to_string(),
                (None, Some(kind)) => format!("[{kind}]"),
                (None, None) => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A tool's input as text: a string as it is, anything else as JSON.
fn input_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Own,
    Pasted,
    Harness,
    Tool,
}

/// Elements products put inside the text of a user message. Anything else
/// in angle brackets is the message's own.
const TAGS: &[(&str, Segment)] = &[
    ("system-reminder", Segment::Harness),
    ("tools-used-before-summary", Segment::Harness),
    ("local-command-caveat", Segment::Harness),
    ("command-message", Segment::Harness),
    ("task-notification", Segment::Harness),
    ("create-pr-command", Segment::Harness),
    ("pr-created", Segment::Harness),
    ("artifact-view-context", Segment::Harness),
    ("ide_opened_file", Segment::Harness),
    ("ide_selection", Segment::Harness),
    ("bash-stdout", Segment::Tool),
    ("bash-stderr", Segment::Tool),
    ("local-command-stdout", Segment::Tool),
    ("local-command-stderr", Segment::Tool),
    ("pasted_content", Segment::Pasted),
];

/// Splits a user message into what its sender wrote, what they pasted, and
/// what the product inserted. Empty segments are left out.
fn segments(text: &str) -> Vec<(Segment, &str)> {
    /// (kind, content, length of the whole element) of an element at the start of `s`.
    fn element(s: &str) -> Option<(Segment, &str, usize)> {
        let after = s.strip_prefix('<')?;
        let (name, kind) = TAGS.iter().find(|(n, _)| {
            after.strip_prefix(n).is_some_and(|r| r.starts_with(['>', ' ', '\n']))
        })?;
        let open = s.find('>')? + 1;
        // A closing tag may repeat the opening one's id.
        let close = open + s[open..].find(&format!("</{name}"))?;
        let end = close + s[close..].find('>')? + 1;
        Some((*kind, &s[open..close], end))
    }
    fn push<'a>(out: &mut Vec<(Segment, &'a str)>, kind: Segment, s: &'a str) {
        let s = s.trim();
        if !s.is_empty() {
            out.push((kind, s));
        }
    }
    let mut out = Vec::new();
    let (mut own, mut i) = (0, 0);
    while let Some(at) = text[i..].find('<').map(|n| i + n) {
        match element(&text[at..]) {
            Some((kind, inner, len)) => {
                push(&mut out, Segment::Own, &text[own..at]);
                push(&mut out, kind, inner);
                i = at + len;
                own = i;
            }
            None => i = at + 1,
        }
    }
    push(&mut out, Segment::Own, &text[own..]);
    out
}

/// The parts of one block of user text whose sender is `sender`.
fn user_text(session: &str, line: usize, sender: Author, text: &str) -> Vec<Part> {
    segments(text)
        .into_iter()
        .map(|(segment, t)| {
            let (author, kind) = match segment {
                Segment::Own | Segment::Pasted => (sender, Kind::Text),
                Segment::Harness => (Author::Harness, Kind::Text),
                Segment::Tool => (Author::Tool, Kind::ToolResult),
            };
            Part { pasted: segment == Segment::Pasted, ..Part::new(session, line, author, kind, t) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_text_is_split_by_who_wrote_it() {
        let text = "<system-reminder>\nToday is Monday.\n</system-reminder>\nFix this: <b>bold</b>\n\
                    <pasted_content id=\"k1\">\n<system-reminder>quoted</system-reminder>\n</pasted_content id=\"k1\">\nThanks";
        assert_eq!(
            segments(text),
            [
                (Segment::Harness, "Today is Monday."),
                (Segment::Own, "Fix this: <b>bold</b>"),
                (Segment::Pasted, "<system-reminder>quoted</system-reminder>"),
                (Segment::Own, "Thanks"),
            ]
        );
        // Not closed, or only alike: the user's own words.
        for own in ["why does <system-reminder> appear?", "<system-reminders>x</system-reminders>", "a < b"] {
            assert_eq!(segments(own), [(Segment::Own, own)]);
        }
        assert_eq!(segments("<system-reminder>x</system-reminder>\n"), [(Segment::Harness, "x")]);
        assert!(segments(" \n").is_empty());
    }

    #[test]
    fn tool_text_is_cut_after_removing_secrets() {
        let secret = format!("sk-{}", "a1B2c3D4e5".repeat(4));
        let long = format!("{} {secret} {}", "x".repeat(MAX_TOOL_CHARS - 10), "y".repeat(50_000));
        let (text, chars) = keep(Kind::ToolResult, &long);
        assert_eq!(chars, long.chars().count());
        assert!(text.ends_with(" [secret r"), "the key is gone even where the cut falls inside it");
        assert_eq!(keep(Kind::Text, &"好".repeat(3_000)).0.chars().count(), 3_000);
    }

    #[test]
    fn zulu_times_leave_the_offset_open() {
        assert_eq!(stamp("2026-12-28T12:40:00.000Z"), Some(Stamp { utc: "2026-12-28T12:40:00Z".into(), offset: None }));
        assert_eq!(stamp("2026-12-28T20:40:00+08:00").unwrap().offset, Some(8 * 3600));
        assert_eq!(stamp("yesterday"), None);
    }
}
