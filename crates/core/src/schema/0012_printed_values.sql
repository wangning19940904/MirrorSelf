-- MirrorSelf index, schema v12: a lab value as its report printed it.
--
-- `value_num` is a number, and a number does not say how it was printed: 4.20
-- is stored as 4.2. Like the name, range and flag, the printed text of the
-- value now has a column of its own. `extracted` keeps it as first read; the
-- column follows the value, so a value a person corrected has none.
-- Every earlier column of v_labs keeps its name and position.

-- Without flag and unit (`4.20`, `1,200`, `<0.10`, `阴性`; untrusted document
-- text). NULL when a person corrected the value, and until a report filed by
-- an older version is processed again.
ALTER TABLE observations ADD COLUMN value_as_printed TEXT;

DROP VIEW v_labs;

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
       o.panel,
       -- v12
       o.value_as_printed
FROM observations o
LEFT JOIN codes c ON c.code = o.code
LEFT JOIN documents d ON d.id = o.document_id
WHERE o.code_system IN ('loinc', 'local') AND o.status IN ('auto', 'confirmed');
