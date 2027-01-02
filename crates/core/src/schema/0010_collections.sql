-- MirrorSelf index, schema v10: records kept in the formats that schema
-- packs define (docs/extension-plan.md). Both tables are derived: the
-- `collections.records` stage rebuilds them from synced items and from the
-- user's filings, so a format needs no migration of its own. Each loaded
-- collection also has a view `v_c_<id>` with one typed column per field,
-- created and dropped with its pack (collections.rs), not here.

INSERT INTO categories (id, parent_id, name, name_zh) VALUES
  ('travel',  NULL, 'Travel',                 '出行'),
  ('culture', NULL, 'Books, films and music', '书影音'),
  ('other',   NULL, 'Other',                  '其他');

CREATE TABLE records (
  id            TEXT PRIMARY KEY,       -- stable_id("rec", [collection, what identifies it])
  collection    TEXT NOT NULL,
  category_id   TEXT REFERENCES categories(id),
  key           TEXT,                   -- JSON array of the key fields' values; NULL when one is missing
  title         TEXT NOT NULL,
  start_ts      TEXT,                   -- UTC, RFC 3339; NULL when the time or its offset is not known
  local_time    TEXT,                   -- where it happened: YYYY-MM-DD HH:MM:SS, or YYYY-MM-DD
  tz_offset     INTEGER,                -- seconds east of UTC
  local_date    TEXT,                   -- the day it counts toward
  fields        TEXT NOT NULL,          -- JSON, field → value as it would be filed
  cells         TEXT NOT NULL,          -- JSON, column of v_c_<id> → value
  problems      TEXT NOT NULL DEFAULT '[]',  -- JSON array of {field, problem}: values left empty, and why
  origin        TEXT NOT NULL CHECK (origin IN ('sync', 'filed')),
  recipe        TEXT,                   -- the sync recipe that filled it
  actor         TEXT,                   -- who filed it
  sources       INTEGER NOT NULL,       -- items that hold this record (same key); this row shows one of them
  item_id       TEXT NOT NULL,
  raw_id        TEXT NOT NULL REFERENCES raw_objects(id),  -- the item's raw object
  filing_raw_id TEXT,                   -- the stored decision, for a filed record
  run_id        TEXT NOT NULL
);
CREATE INDEX records_collection_date ON records(collection, local_date);

-- Every item that holds a record, including those another item's newer
-- version of the same record replaced.
CREATE TABLE record_items (
  item_id   TEXT PRIMARY KEY,
  record_id TEXT NOT NULL,
  origin    TEXT NOT NULL CHECK (origin IN ('sync', 'filed'))
);

CREATE VIEW v_records AS
SELECT r.id, r.collection, r.category_id AS category, r.title, r.start_ts, r.local_time, r.tz_offset,
       r.local_date, r.key, r.fields, r.problems, r.origin, r.recipe, r.actor, r.sources,
       r.item_id, r.raw_id, r.filing_raw_id, o.source, o.name AS file_name
FROM records r
JOIN raw_objects o ON o.id = r.raw_id;

-- v_timeline keeps its columns and gains rows of kind 'record'. A synced
-- item that became a dated record is shown once, as the record. A record
-- with a date but no known instant is placed at noon, like a day's metrics.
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
  AND NOT EXISTS (SELECT 1 FROM record_items m JOIN records r ON r.id = m.record_id
                  WHERE m.item_id = i.id AND m.origin = 'sync' AND r.local_date IS NOT NULL)
UNION ALL
SELECT 'record', r.id, r.collection, r.category_id,
       coalesce(r.start_ts, r.local_date || 'T12:00:00Z'), coalesce(r.start_ts, r.local_date || 'T12:00:00Z'),
       r.local_date, r.title,
       json_object('collection', r.collection, 'local_time', r.local_time, 'fields', json(r.fields),
                   'problems', json(r.problems), 'origin', r.origin, 'item_id', r.item_id),
       r.raw_id
FROM records r
WHERE r.local_date IS NOT NULL;
