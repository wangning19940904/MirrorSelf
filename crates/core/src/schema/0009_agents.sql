-- MirrorSelf index, schema v9: conversations with agents and the agents'
-- memory, kept apart per agent. See docs/agent-traces.md.
--
-- Everything here is derived from `agent_bundle` raw objects (the list of
-- files in one import of one agent), the `agent_file` objects they name, and
-- the user's share / split / delete decisions in ops_log.

INSERT INTO categories (id, parent_id, name, name_zh) VALUES
  ('agents', NULL, 'Agent conversations', '智能体对话');

-- One row per import of one agent: what its stored list says.
CREATE TABLE agent_bundles (
  raw_id               TEXT PRIMARY KEY REFERENCES raw_objects(id),
  agent_id             TEXT NOT NULL,     -- as imported, before any split
  app                  TEXT NOT NULL,
  name                 TEXT,
  note                 TEXT,
  taken_at             TEXT NOT NULL,     -- RFC 3339 with the offset it was written in
  taken_utc            TEXT NOT NULL,
  received_at          TEXT NOT NULL,
  conversations_format TEXT,
  memory_complete      TEXT NOT NULL      -- JSON: projects whose memory was copied whole; null is "no project"
);

CREATE TABLE agent_files (
  bundle_id TEXT NOT NULL REFERENCES agent_bundles(raw_id),
  path      TEXT NOT NULL,
  bytes     INTEGER NOT NULL,
  sha256    TEXT NOT NULL,
  chunks    TEXT NOT NULL,                -- JSON: raw ids whose contents, joined, are the file
  PRIMARY KEY (bundle_id, path)
) WITHOUT ROWID;

CREATE TABLE agents (
  id         TEXT PRIMARY KEY,
  app        TEXT NOT NULL,
  name       TEXT NOT NULL,
  note       TEXT,
  share      TEXT NOT NULL CHECK (share IN ('none', 'memory', 'all')),
  first_seen TEXT NOT NULL,               -- taken_at (UTC) of the first and the newest import
  last_seen  TEXT NOT NULL,
  files      INTEGER NOT NULL,
  bytes      INTEGER NOT NULL
);

CREATE TABLE agent_sessions (
  id                TEXT PRIMARY KEY,     -- stable_id("ases", [agent, native id])
  agent_id          TEXT NOT NULL,
  project           TEXT,
  native_id         TEXT NOT NULL,
  format            TEXT NOT NULL,
  title             TEXT,
  started_at        TEXT,                 -- UTC
  ended_at          TEXT,
  tz_offset         INTEGER,
  local_date        TEXT,
  parent_session_id TEXT,                 -- for a subagent: the session that started it
  parent_call_id    TEXT,                 -- and the tool call that did
  models            TEXT NOT NULL DEFAULT '[]',
  messages          INTEGER NOT NULL DEFAULT 0,
  human_messages    INTEGER NOT NULL DEFAULT 0,
  path              TEXT NOT NULL,
  raw_id            TEXT NOT NULL         -- first chunk of the transcript
);
CREATE INDEX agent_sessions_agent ON agent_sessions(agent_id, started_at);

CREATE TABLE agent_messages (
  id         TEXT PRIMARY KEY,            -- stable_id("amsg", [session, native message id or line, part])
  session_id TEXT NOT NULL,
  agent_id   TEXT NOT NULL,
  seq        INTEGER NOT NULL DEFAULT 0,  -- position in the session
  native_id  TEXT,
  part       INTEGER NOT NULL,
  ts         TEXT,                        -- UTC
  author     TEXT NOT NULL CHECK (author IN ('human', 'agent', 'peer', 'tool', 'harness', 'unknown')),
  kind       TEXT NOT NULL CHECK (kind IN ('text', 'tool_call', 'tool_result', 'reasoning', 'summary', 'attachment')),
  text       TEXT NOT NULL,
  chars      INTEGER NOT NULL,            -- length of the original text
  tool       TEXT,
  call_id    TEXT,
  is_error   INTEGER,
  pasted     INTEGER NOT NULL DEFAULT 0,
  model      TEXT,
  path       TEXT NOT NULL,
  version    INTEGER NOT NULL,            -- which stored version of the file, oldest first
  line       INTEGER NOT NULL,            -- 1-based, in the whole file
  raw_id     TEXT NOT NULL                -- the chunk the line starts in
);
CREATE INDEX agent_messages_session ON agent_messages(session_id, seq);
CREATE INDEX agent_messages_path ON agent_messages(agent_id, path);
CREATE INDEX agent_messages_call ON agent_messages(call_id) WHERE kind = 'tool_call';

-- One row per revision of a memory entry.
CREATE TABLE agent_memory (
  id                TEXT PRIMARY KEY,     -- stable_id("amem", [agent, project, path, revision])
  agent_id          TEXT NOT NULL,
  project           TEXT,
  path              TEXT NOT NULL,        -- inside the project
  revision          INTEGER NOT NULL,     -- 1 is the oldest
  current           INTEGER NOT NULL,     -- 1 when the agent still has this text
  kind              TEXT NOT NULL CHECK (kind IN ('memory', 'instructions')),
  title             TEXT NOT NULL,
  text              TEXT NOT NULL,
  chars             INTEGER NOT NULL,
  source_updated_at TEXT,                 -- as the file states it, UTC
  seen_from         TEXT NOT NULL,        -- first and last import that held this text, UTC
  seen_to           TEXT NOT NULL,
  forgotten_by      TEXT,                 -- first complete import without the entry
  raw_id            TEXT NOT NULL
);
CREATE INDEX agent_memory_agent ON agent_memory(agent_id, project, path, revision);

-- What the index holds for each transcript path, and files no parser read.
CREATE TABLE agent_paths (
  agent_id TEXT NOT NULL,
  path     TEXT NOT NULL,
  plan     TEXT NOT NULL,                 -- fingerprint of the versions read and the stage version
  format   TEXT,
  error    TEXT,                          -- why it was not read
  PRIMARY KEY (agent_id, path)
) WITHOUT ROWID;

-- Fingerprint of the lists and decisions the tables above were built from.
CREATE TABLE agent_index (key TEXT NOT NULL);

-- Agent-facing views hold only what the user shares (`agents share`): memory
-- at level 'memory' or 'all', conversations at 'all'. Like v_documents they
-- carry no extracted text; get_agent_session and get_agent_memory return it,
-- delimited as untrusted content.
CREATE VIEW v_agents AS
SELECT id, app, name, share, first_seen, last_seen FROM agents WHERE share != 'none';

CREATE VIEW v_agent_sessions AS
SELECT s.id, s.agent_id, s.project, s.title, s.started_at, s.ended_at, s.tz_offset, s.local_date,
       s.parent_session_id, s.models, s.messages, s.human_messages, s.format, s.raw_id
FROM agent_sessions s JOIN agents a ON a.id = s.agent_id
WHERE a.share = 'all';

CREATE VIEW v_agent_messages AS
SELECT m.id, m.session_id, m.agent_id, m.seq, m.ts, m.author, m.kind, m.chars, m.tool,
       m.is_error, m.pasted, m.model, m.line, m.raw_id
FROM agent_messages m JOIN agents a ON a.id = m.agent_id
WHERE a.share = 'all';

CREATE VIEW v_agent_memory AS
SELECT m.id, m.agent_id, m.project, m.path, m.revision, m.current, m.kind, m.chars,
       m.source_updated_at, m.seen_from, m.seen_to, m.forgotten_by, m.raw_id
FROM agent_memory m JOIN agents a ON a.id = m.agent_id
WHERE a.share IN ('memory', 'all');

-- Shared conversations join the timeline. v_timeline keeps its columns and
-- rows; a subagent's work shows through the session that started it.
DROP VIEW v_timeline;

CREATE VIEW v_timeline AS
SELECT 'event' AS kind, e.id, e.type, e.category_id AS category, e.start_ts, e.end_ts,
       e.local_date, e.title, e.data, e.raw_id
FROM events e
UNION ALL
SELECT 'notable', 'dm:' || d.code || ':' || d.stat || ':' || d.date, 'metric_deviation',
       c.category_id, d.date || 'T12:00:00Z', d.date || 'T12:00:00Z', d.date,
       c.display || ' ' || printf('%.1f', d.value) || ' ' || c.unit || ' ('
         || printf('%+.1f', d.z) || ' SD vs 28-day baseline '
         || printf('%.1f', d.baseline_28d) || ')',
       json_object('code', d.code, 'stat', d.stat, 'value', d.value, 'unit', c.unit,
                   'baseline_28d', d.baseline_28d, 'sd_28d', d.sd_28d, 'z', d.z, 'n', d.n),
       NULL
FROM daily_metrics d
JOIN codes c ON c.code = d.code
WHERE d.notable = 1
UNION ALL
SELECT 'transaction', t.id, 'transaction', 'finance', t.ts, t.ts, t.local_date,
       coalesce(t.counterparty, t.item, t.category, 'transaction') || ' · '
         || t.amount_text || ' ' || t.currency,
       json_object('direction', t.direction, 'amount', t.amount_text, 'currency', t.currency,
                   'counterparty', t.counterparty, 'item', t.item, 'category', t.category,
                   'status', t.status, 'spend_rule', t.spend_rule, 'counted_spend', t.spend,
                   'source', t.source),
       t.raw_id
FROM v_transactions t
UNION ALL
SELECT 'item', i.id, i.type, i.category, i.event_start, coalesce(i.event_end, i.event_start),
       coalesce(i.local_date, substr(i.event_start, 1, 10)),
       coalesce(i.title, i.file_name, i.type),
       json_object('subtype', i.subtype, 'place', i.place, 'lat', i.lat, 'lon', i.lon,
                   'status', i.status, 'method', i.method, 'file_name', i.file_name),
       i.raw_id
FROM v_items i
WHERE i.event_start IS NOT NULL
UNION ALL
SELECT 'agent_session', s.id, 'agent_session', 'agents', s.started_at, coalesce(s.ended_at, s.started_at),
       coalesce(s.local_date, substr(s.started_at, 1, 10)),
       s.agent_id || ' · ' || coalesce(s.title, '(untitled)'),
       json_object('agent', s.agent_id, 'project', s.project, 'messages', s.messages,
                   'human_messages', s.human_messages),
       s.raw_id
FROM v_agent_sessions s
WHERE s.started_at IS NOT NULL AND s.parent_session_id IS NULL;
