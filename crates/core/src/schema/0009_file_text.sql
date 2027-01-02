-- MirrorSelf index, schema v9: text read from images and scans reaches items
-- and search.
--
-- OCR output stays where `report.ocr` keeps it (`document_pages`), apart from
-- the rule values in `items`, so a new version of either processor replaces
-- only its own. The `files.review_apply` stage combines them per field:
-- user edit, then the rule value, then the OCR text, then a confirmed model
-- value. `item_effective` therefore also has a row for every file OCR looked
-- at. Every earlier column of the v_* views keeps its name and position; new
-- columns are appended.

ALTER TABLE item_effective ADD COLUMN text_source TEXT;  -- where `text` came from: user, rule, ocr or ai; NULL without text
ALTER TABLE item_effective ADD COLUMN data TEXT;         -- `items.data` as changed by what reading the file showed; NULL when it changed nothing

DROP VIEW v_items;
DROP VIEW v_items_all;

CREATE VIEW v_items_all AS
SELECT i.id,
       CASE WHEN e.item_id IS NULL THEN i.type ELSE e.type END AS type,
       CASE WHEN e.item_id IS NULL THEN i.subtype ELSE e.subtype END AS subtype,
       CASE WHEN e.item_id IS NULL THEN i.category_id ELSE e.category_id END AS category,
       CASE WHEN e.item_id IS NULL THEN i.title ELSE e.title END AS title,
       CASE WHEN e.item_id IS NULL THEN i.text ELSE e.text END AS text,
       CASE WHEN e.item_id IS NULL THEN i.event_start ELSE e.event_start END AS event_start,
       CASE WHEN e.item_id IS NULL THEN i.event_end ELSE e.event_end END AS event_end,
       CASE WHEN e.item_id IS NULL THEN i.tz_offset ELSE e.tz_offset END AS tz_offset,
       CASE WHEN e.item_id IS NULL THEN i.local_date ELSE e.local_date END AS local_date,
       i.received_at, i.source_updated_at,
       CASE WHEN e.item_id IS NULL THEN i.lat ELSE e.lat END AS lat,
       CASE WHEN e.item_id IS NULL THEN i.lon ELSE e.lon END AS lon,
       CASE WHEN e.item_id IS NULL THEN i.place ELSE e.place END AS place,
       coalesce(e.data, i.data) AS data,
       CASE WHEN e.item_id IS NULL THEN i.confidence ELSE e.confidence END AS confidence,
       CASE WHEN e.item_id IS NULL THEN i.method ELSE e.method END AS method,
       CASE WHEN e.item_id IS NULL THEN i.status ELSE e.status END AS status,
       i.raw_id,
       r.source, r.kind AS raw_kind, r.name AS file_name, r.mime,
       e.annotation_id,
       coalesce(e.pending, 0) AS pending_annotations,
       coalesce(e.edited, 0) AS edited,
       -- v9: user (your edit), rule (read from the file), ocr (read from its
       -- pixels; characters may be misread), ai (a confirmed model value)
       CASE WHEN e.item_id IS NOT NULL THEN e.text_source
            WHEN i.text IS NOT NULL THEN 'rule' END AS text_source
FROM items i
JOIN raw_objects r ON r.id = i.raw_id
LEFT JOIN item_effective e ON e.item_id = i.id;

CREATE VIEW v_items AS
SELECT * FROM v_items_all WHERE status != 'rejected';
