-- MirrorSelf index, schema v8: what a report turned out to be.
--
-- People keep their results as whatever was at hand: a PDF from the clinic,
-- a photo, a screenshot of the clinic's app, a screenshot of an imaging
-- viewer. A lab row now records the panel it sits under, and a document
-- records what was recognised about it. Every earlier column of the v_*
-- views keeps its name and position; new columns are appended.

ALTER TABLE observations ADD COLUMN panel TEXT;   -- title the row sits under, as printed (untrusted document text)

-- JSON, keys present only when known:
--   kind                `lab_report` or `imaging_study`
--   capture             `screenshot` (a phone's screen; its clock is not a result date)
--   panels              panel titles in document order, as printed
--   rows_without_value  rows the source lists without a value: analyte_name, loinc, page, panel
--   study               an imaging viewer's overlay, as printed: accession, time, facility, device_maker, device_model
--   recognised_by       `content` when nobody declared the file a report (an upload) and it was filed for what it shows
--   evidence            what that decision rested on: imaging_overlay, lab_rows, anchored_rows, rows_without_value
ALTER TABLE documents ADD COLUMN details TEXT;

DROP VIEW v_labs;
DROP VIEW v_documents;

CREATE VIEW v_labs AS
SELECT o.id, o.code, c.display, o.value_num, o.value_text, o.unit, o.ref_low, o.ref_high,
       o.flag, o.start_ts AS observed_at, o.local_date, o.document_id, o.raw_id,
       o.confidence, o.status,
       -- v7
       o.code_system, c.display_zh, o.label AS analyte_name, o.ref_text,
       CASE WHEN o.value_num IS NULL OR (o.ref_low IS NULL AND o.ref_high IS NULL) THEN NULL
            WHEN o.ref_high IS NOT NULL AND o.value_num > o.ref_high THEN 'above'
            WHEN o.ref_low IS NOT NULL AND o.value_num < o.ref_low THEN 'below'
            ELSE 'within' END AS vs_printed_range,
       o.value_canonical, o.unit_canonical, o.page, o.bbox,
       o.status = 'confirmed' AS verified,
       coalesce(json_extract(o.review, '$.decision') = 'edited', 0) AS edited,
       d.provider_name AS provider, d.issued_at AS report_date,
       -- v8
       o.panel
FROM observations o
LEFT JOIN codes c ON c.code = o.code
LEFT JOIN documents d ON d.id = o.document_id
WHERE o.code_system IN ('loinc', 'local') AND o.status IN ('auto', 'confirmed');

CREATE VIEW v_documents AS
SELECT d.id, d.doc_type, d.issued_at, d.provider_id, d.language, d.pages, d.raw_id,
       -- v7
       d.provider_name, d.title, d.ocr_engine,
       (SELECT count(*) FROM observations o
         WHERE o.document_id = d.id AND o.status IN ('auto', 'confirmed')) AS results,
       (SELECT count(*) FROM observations o
         WHERE o.document_id = d.id AND o.status = 'pending') AS pending_review,
       -- v8
       d.details
FROM documents d;
