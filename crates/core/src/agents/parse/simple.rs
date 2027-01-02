//! The hand-written format: one JSON object per line with `author` and
//! `text`. Unlike a product's own files it is checked strictly, because the
//! person who wrote it can fix it.

use serde::Deserialize;

use super::{lines, stamp, Author, FileCtx, Kind, Parsed, Part, Session};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    author: String,
    text: String,
    time: Option<String>,
    id: Option<String>,
    model: Option<String>,
    session: Option<String>,
}

pub(super) fn parse(content: &[u8], ctx: &FileCtx<'_>) -> Result<Parsed, String> {
    let mut out = Parsed::default();
    for (n, line) in lines(content) {
        let at = |e: String| format!("line {}: {e}", n + 1);
        let l: Line = serde_json::from_slice(line).map_err(|e| at(e.to_string()))?;
        let author = Author::parse(&l.author)
            .ok_or_else(|| at(format!("author '{}' must be human, agent, peer, tool, harness or unknown", l.author)))?;
        let ts = match &l.time {
            None => None,
            Some(t) => Some(stamp(t).ok_or_else(|| at(format!("time '{t}' must look like 2026-12-20T20:14:00+08:00")))?),
        };
        let session = l.session.unwrap_or_else(|| ctx.path.to_string());
        if !out.sessions.iter().any(|s| s.native == session) {
            out.sessions.push(Session { native: session.clone(), ..Session::default() });
        }
        let kind = if author == Author::Tool { Kind::ToolResult } else { Kind::Text };
        out.parts.push(Part { native: l.id, ts, model: l.model, ..Part::new(&session, n, author, kind, &l.text) });
    }
    Ok(out)
}
