-- MirrorSelf index, schema v11: what agents propose and what the user
-- decided. See docs/proposals.md.
--
-- Both tables are derived: one row per `agent_proposal` and per
-- `proposal_decision` raw object. Filling them applies nothing; a proposal
-- takes effect once, when the user approves it.

CREATE TABLE proposals (
  id          TEXT PRIMARY KEY,         -- stable_id("prop", [raw_id])
  raw_id      TEXT NOT NULL UNIQUE REFERENCES raw_objects(id),
  kind        TEXT NOT NULL CHECK (kind IN ('filing', 'format', 'source')),
  target      TEXT NOT NULL,            -- the item id, pack name or recipe name it is about
  agent       TEXT NOT NULL,            -- the name the agent gave itself
  surface     TEXT NOT NULL,            -- how it connected: mcp-stdio, cli-agent
  reason      TEXT NOT NULL,            -- why, in the agent's words
  content     TEXT NOT NULL,            -- what it proposes (JSON)
  fingerprint TEXT NOT NULL,            -- of the content alone: the same proposal again has the same one
  proposed_at TEXT NOT NULL,
  run_id      TEXT NOT NULL
);
CREATE INDEX proposals_fingerprint ON proposals(fingerprint);

CREATE TABLE proposal_decisions (
  raw_id          TEXT PRIMARY KEY REFERENCES raw_objects(id),
  proposal_raw_id TEXT NOT NULL,
  decision        TEXT NOT NULL CHECK (decision IN ('approved', 'rejected')),
  reason          TEXT,                 -- the user's, for the agent to read
  actor           TEXT NOT NULL,
  decided_at      TEXT NOT NULL,
  applied         TEXT,                 -- what approval changed (JSON)
  run_id          TEXT NOT NULL
);
CREATE INDEX proposal_decisions_proposal ON proposal_decisions(proposal_raw_id);

-- An approval is recorded only once its change is made, so it outranks a
-- rejection recorded at the same moment from another terminal.
CREATE VIEW v_proposals AS
SELECT p.id, p.kind, p.target, coalesce(d.decision, 'pending') AS state, p.reason,
       p.agent, p.surface, p.proposed_at, d.decided_at, d.reason AS decision_reason,
       d.applied, p.content, p.raw_id
FROM proposals p
LEFT JOIN proposal_decisions d ON d.raw_id = (
  SELECT x.raw_id FROM proposal_decisions x WHERE x.proposal_raw_id = p.raw_id
  ORDER BY x.decision, x.decided_at, x.raw_id LIMIT 1);
