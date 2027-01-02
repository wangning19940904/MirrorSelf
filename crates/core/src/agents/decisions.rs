//! What the user decides about an agent: share it, split a project off,
//! delete it, allow it again.
//!
//! A decision is stored like a file review (`enrich::review`): as an
//! immutable [`KIND_DECISION`] object in the vault, so it survives deleting
//! the index, and by the `agents.decision` processor as an `ops_log` row.
//! [`Decisions`] replays the log; nothing else holds this state.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use chrono::DateTime;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{check_id, KIND_DECISION};
use crate::crypto::random_bytes;
use crate::sources::RawCtx;
use crate::time::now_utc_precise;
use crate::vault::Vault;
use crate::{App, RawInput};

const FORMAT: &str = "mirrorself.agents/1";
pub const OP_SHARE: &str = "agent.share";
pub const OP_SPLIT: &str = "agent.split";
pub const OP_DELETE: &str = "agent.delete";
pub const OP_RESTORE: &str = "agent.restore";

/// Sharing levels, from nothing to everything.
pub const SHARE_LEVELS: &[&str] = &["none", "memory", "all"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    format: String,
    op_id: String,
    /// Microsecond UTC time; decisions apply in this order.
    hlc: String,
    actor: String,
    op: String,
    /// The agent id.
    target: String,
    payload: Value,
}

impl Decision {
    fn check(&self) -> Result<()> {
        let id_ok = self.op_id.len() == 35 && self.op_id.starts_with("op_") && self.op_id[3..].bytes().all(|b| b.is_ascii_hexdigit());
        let payload_ok = match self.op.as_str() {
            OP_SHARE => self.payload["level"].as_str().is_some_and(|l| SHARE_LEVELS.contains(&l)),
            OP_SPLIT => self.payload["project"].is_string() && self.payload["to"].as_str().is_some_and(|t| check_id(t).is_ok()),
            OP_DELETE | OP_RESTORE => true,
            _ => false,
        };
        if self.format == FORMAT
            && id_ok
            && payload_ok
            && self.actor.len() <= 64
            && check_id(&self.target).is_ok()
            && DateTime::parse_from_rfc3339(&self.hlc).is_ok()
        {
            Ok(())
        } else {
            anyhow::bail!("not a valid agent decision")
        }
    }

    fn log(&self, conn: &Connection) -> Result<usize> {
        Ok(conn.execute(
            "INSERT OR IGNORE INTO ops_log (id, hlc, actor, op, target, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![self.op_id, self.hlc, self.actor, self.op, self.target, self.payload.to_string()],
        )?)
    }
}

/// Stores a decision and puts it in the op log. The caller runs the
/// pipeline, which applies it.
pub(super) fn record(app: &App, op: &str, target: &str, payload: Value) -> Result<()> {
    let d = Decision {
        format: FORMAT.into(),
        op_id: format!("op_{}", hex::encode(random_bytes::<16>())),
        hlc: now_utc_precise(),
        actor: "user:cli".into(),
        op: op.into(),
        target: target.into(),
        payload,
    };
    d.check()?;
    app.ingest(
        RawInput {
            source: "user".into(),
            kind: KIND_DECISION.into(),
            mime: "application/json".into(),
            name: None,
            origin_ref: Some(format!("{op}:{target}")),
        },
        &serde_json::to_vec(&d)?,
        false,
    )?;
    d.log(app.conn())?;
    Ok(())
}

/// The `agents.decision` processor.
pub(super) fn load(conn: &Connection, _ctx: &RawCtx<'_>, content: &[u8]) -> Result<Value> {
    let d: Decision = serde_json::from_slice(content).context("not an agent decision")?;
    d.check()?;
    Ok(json!({ "ops": d.log(conn)? }))
}

/// Decisions are the user's, not output to clear.
pub(super) fn keep(_conn: &Connection, _processor: &str) -> Result<()> {
    Ok(())
}

/// Copies decisions that were never processed (an index rebuilt from the
/// vault) into the op log, so an import right after respects them.
pub(super) fn catch_up(conn: &Connection, vault: &Vault) -> Result<()> {
    let waiting: Vec<String> = conn
        .prepare(
            "SELECT id FROM raw_objects r WHERE kind = ?1
               AND NOT EXISTS (SELECT 1 FROM processor_runs p WHERE p.raw_id = r.id AND p.status = 'ok')",
        )?
        .query_map([KIND_DECISION], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in waiting {
        let d: Decision = serde_json::from_slice(&vault.get(&id)?.1).context("not an agent decision")?;
        d.check()?;
        d.log(conn)?;
    }
    Ok(())
}

/// The state every decision so far adds up to.
#[derive(Debug, Default)]
pub struct Decisions {
    share: BTreeMap<String, String>,
    /// Agent → when it was last deleted, and whether imports are allowed again.
    deleted: BTreeMap<String, (String, bool)>,
    /// (agent, project, new agent), in the order they were made.
    splits: Vec<(String, String, String)>,
}

impl Decisions {
    pub fn read(conn: &Connection) -> Result<Self> {
        let mut out = Self::default();
        let mut stmt = conn.prepare("SELECT op, target, payload, hlc FROM ops_log WHERE op LIKE 'agent.%' ORDER BY hlc, id")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (op, target, payload, hlc): (String, String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let payload: Value = serde_json::from_str(&payload)?;
            let text = |k: &str| payload[k].as_str().unwrap_or_default().to_string();
            match op.as_str() {
                OP_SHARE => drop(out.share.insert(target, text("level"))),
                OP_SPLIT => out.splits.push((target, text("project"), text("to"))),
                OP_DELETE => {
                    // Whoever imports this id next starts unshared.
                    out.share.remove(&target);
                    out.deleted.insert(target, (hlc, false));
                }
                OP_RESTORE => {
                    if let Some(d) = out.deleted.get_mut(&target) {
                        d.1 = true;
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn share(&self, agent: &str) -> &str {
        self.share.get(agent).map_or("none", String::as_str)
    }

    /// The agent a file belongs to, given the agent it was imported as.
    pub fn owner<'a>(&'a self, agent: &'a str, project: Option<&str>) -> &'a str {
        let mut owner = agent;
        for (from, p, to) in &self.splits {
            if from == owner && Some(p.as_str()) == project {
                owner = to;
            }
        }
        owner
    }

    /// Whether the user deleted `agent` and has not allowed it again.
    pub fn blocked(&self, agent: &str) -> bool {
        self.deleted.get(agent).is_some_and(|(_, restored)| !restored)
    }

    /// Whether files of `agent` that arrived at `received_at` are gone.
    /// Covers lists from before a delete that turn up later, such as from a
    /// vault synced with another computer.
    pub fn gone(&self, agent: &str, received_at: &str) -> bool {
        self.deleted.get(agent).is_some_and(|(at, _)| received_at <= at.as_str())
    }

    pub fn is_split_target(&self, agent: &str) -> bool {
        self.splits.iter().any(|(_, _, to)| to == agent)
    }

    /// Changes whenever any decision does.
    pub(super) fn fingerprint(&self) -> String {
        format!("{self:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_chain_in_order() {
        let d = Decisions {
            splits: vec![
                ("a".into(), "p".into(), "b".into()),
                ("b".into(), "p".into(), "c".into()),
                ("a".into(), "q".into(), "d".into()),
            ],
            ..Default::default()
        };
        assert_eq!(d.owner("a", Some("p")), "c");
        assert_eq!(d.owner("a", Some("q")), "d");
        assert_eq!(d.owner("a", Some("r")), "a");
        assert_eq!(d.owner("a", None), "a");
    }
}
