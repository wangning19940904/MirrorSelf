//! Checkup reports (architecture §5 stage 5b): OCR, then extraction into lab
//! observations that link to their page, plus a checkup on the timeline.
//!
//! - `report.ocr` stores each page's OCR output in `document_pages`, so a
//!   new extractor version re-reads it without running OCR again.
//! - `report.extract` fills the document's metadata and its lab rows; values
//!   that fail a check (`models::validate`) wait in the review queue as
//!   `pending`.
//! - `ops.replay` (before daily metrics) re-applies the user's review
//!   decisions; `report.providers` (after links) links checkups to the
//!   provider named on the report; `report.index` (after the search index)
//!   adds documents and lab analytes to search.
//!
//! What OCR read from an uploaded file is also its item's text, whether or
//! not it turned out to be a report: `files.review_apply` takes it from here
//! ([`file_readings`], [`page_text`]).
//!
//! A file gets here in one of two ways. `import report` declares it a
//! report (raw kind `checkup_report`): it is read, and a problem reading it
//! is an error. An upload or `import auto` cannot know: a PDF or an image
//! proves nothing by its bytes, so it keeps its generic kind (`file_pdf`,
//! `file_image`), which is permanent, and stays a file item. The same two
//! processors then read it as a candidate and file it as a document only
//! when its content shows what a report shows ([`Evidence`]). That decision
//! is derived, so a better extractor can revise it; nothing is read where
//! OCR is missing or `[ocr] recognise_uploads` is off ([`accepts`]).
//!
//! What a file turns out to be is decided after it was read: a document
//! with lab rows stays a `checkup_report`; a screenshot of an imaging viewer
//! becomes an `imaging_study` with its own timeline event and no lab rows.
//! `documents.details` keeps the rest of what was recognised (panels, a
//! screenshot's capture kind, rows the source shows without a value).
//!
//! Names, codes and units come from the lab dictionary ([`Dictionary`]):
//! the built-in analytes plus the home's schema packs. Extraction, and the
//! stages that read its codes, have the packs' signature in their recorded
//! version ([`Source::data`]), so adding, editing or removing a pack makes
//! the next `process` extract again from the OCR already stored, and
//! `documents.details.schema_packs` names the packs a document was read with.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::config::{Config, PipelineConfig};
use crate::ids::{fingerprint, from_fp, stable_id};
use crate::importers::files::pdf;
use crate::importers::report as files;
use crate::labs::{self, Dictionary};
use crate::models::{self, DocumentInput, LabExtraction, ModelProvider, OcrDocument, OcrPage, Reason, ValidateContext};
use crate::ops;
use crate::pipeline::{self, Processor};
use crate::sources::{
    add_rule_link, clear_standard, upsert_entity, GlobalCtx, GlobalStage, ImportSpec, RawCtx, RawProcessor, Source,
    KIND_FILE_IMAGE, KIND_FILE_PDF,
};
use crate::vault::RawMeta;

pub const OCR: Processor = Processor { name: "report.ocr", version: "1.1.0" };
pub const EXTRACT: Processor = Processor { name: "report.extract", version: "1.3.0" };

pub static SOURCE: Source = Source {
    imports: &[ImportSpec {
        name: files::IMPORT,
        source: files::SOURCE,
        kind: files::KIND,
        expects: "a checkup report or lab sheet: a PDF or a photo (JPEG, PNG, HEIC or TIFF)",
        detect,
        auto_detect: false,
    }],
    raw: &[
        RawProcessor { processor: OCR, kinds: KINDS, load: load_ocr, clear: clear_ocr },
        RawProcessor { processor: EXTRACT, kinds: KINDS, load: load_extract, clear: clear_extract },
    ],
    accepts,
    data,
    pre_derive: &[GlobalStage {
        processor: Processor { name: "ops.replay", version: "1.1.0" },
        run: replay_ops,
    }],
    post_link: &[GlobalStage {
        processor: Processor { name: "report.providers", version: "1.0.0" },
        run: link_providers,
    }],
    post_index: &[GlobalStage {
        processor: Processor { name: "report.index", version: "1.1.0" },
        run: index_documents,
    }],
    derived_tables: &["document_pages"],
    ..Source::empty("report")
};

/// Declared reports, and the generic kinds an upload gets, read as candidates.
const KINDS: &[&str] = &[files::KIND, KIND_FILE_PDF, KIND_FILE_IMAGE];

/// Longest PDF read as a candidate. A checkup report runs to a few dozen
/// pages; a manual or a book is not worth minutes of OCR to find that out.
pub const MAX_CANDIDATE_PAGES: usize = 80;
/// Largest file read as a candidate.
pub const MAX_CANDIDATE_BYTES: usize = 64 << 20;

fn detect(_name: Option<&str>, content: &[u8]) -> Option<&'static str> {
    files::sniff(content)
}

/// A declared report is always read, and says why when it cannot be. A
/// candidate is read only where OCR exists and recognition is not off.
fn accepts(config: &Config, models: &dyn ModelProvider, kind: &str) -> bool {
    kind == files::KIND || (config.ocr.recognises_uploads() && models.available())
}

/// OCR reads pixels, and provider links read names of clinics. Extraction,
/// the replay of review edits and the analyte search index read names,
/// codes or units from the dictionary, so they run again when the schema
/// packs change.
fn data(processor: &Processor, labs: &Dictionary) -> Option<String> {
    matches!(processor.name, "report.extract" | "ops.replay" | "report.index").then(|| labs.signature()).flatten()
}

fn load_ocr(conn: &Connection, ctx: &RawCtx<'_>, content: &[u8]) -> Result<Value> {
    let m = ctx.meta;
    if m.kind == files::KIND {
        let input = DocumentInput { mime: &m.mime, bytes: content, lang: m.lang.as_deref() };
        let doc = ctx.models.ocr(&input).context("OCR")?;
        return store_ocr(conn, ctx.models, ctx.raw_id, ctx.run_id, Some(m), &doc);
    }
    // A candidate: nobody asked for this file to be read, so one that
    // cannot be is not a failure. It stays the file it already is.
    let unread = |reason: &str| json!({ "read": false, "reason": reason });
    let Some(mime) = files::sniff(content) else {
        return Ok(unread("unsupported_format"));
    };
    if content.len() > MAX_CANDIDATE_BYTES {
        return Ok(unread("too_large"));
    }
    if mime == "application/pdf" {
        let pages = pdf::Doc::parse(content).page_count();
        if pages > MAX_CANDIDATE_PAGES {
            let mut out = unread("too_many_pages");
            out["pages"] = json!(pages);
            return Ok(out);
        }
    }
    match ctx.models.ocr(&DocumentInput { mime, bytes: content, lang: None }) {
        Ok(doc) => store_ocr(conn, ctx.models, ctx.raw_id, ctx.run_id, None, &doc),
        Err(e) => {
            let mut out = unread("ocr_failed");
            out["error"] = json!(format!("{e:#}"));
            Ok(out)
        }
    }
}

fn load_extract(conn: &Connection, ctx: &RawCtx<'_>, _content: &[u8]) -> Result<Value> {
    extract(conn, ctx.models, ctx.labs, &ctx.config.pipeline, ctx.raw_id, ctx.run_id, ctx.meta)
}

/// A new OCR version also re-runs extraction, which reads OCR's output.
fn clear_ocr(conn: &Connection, processor: &str) -> Result<()> {
    clear_standard(conn, processor)?;
    for sql in [
        "DELETE FROM document_pages WHERE run_id IN (SELECT id FROM processor_runs WHERE processor = ?1)",
        "DELETE FROM documents WHERE run_id IN (SELECT id FROM processor_runs WHERE processor = ?1)",
    ] {
        conn.execute(sql, [processor])?;
    }
    clear_extract(conn, EXTRACT.name)?;
    conn.execute("DELETE FROM processor_runs WHERE processor = ?1", [EXTRACT.name])?;
    Ok(())
}

/// Extraction owns the document row of a recognised candidate (a declared
/// report's row belongs to OCR and is only updated here).
fn clear_extract(conn: &Connection, processor: &str) -> Result<()> {
    clear_standard(conn, processor)?;
    conn.execute(
        "DELETE FROM documents WHERE run_id IN (SELECT id FROM processor_runs WHERE processor = ?1)",
        [processor],
    )?;
    Ok(())
}

fn replay_ops(conn: &Connection, ctx: &GlobalCtx<'_>) -> Result<Value> {
    ops::replay(conn, ctx.labs)
}

/// Checkups and imaging studies link to the provider named on the document.
fn link_providers(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    let checkups: Vec<(String, String)> = conn
        .prepare(
            "SELECT id, json_extract(data, '$.provider') FROM events
             WHERE type IN ('checkup', 'imaging_study') AND json_extract(data, '$.provider') IS NOT NULL
             ORDER BY start_ts, id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut links = 0u64;
    for (event, provider) in &checkups {
        let entity = upsert_entity(conn, "provider", provider)?;
        links += u64::from(add_rule_link(conn, "event", event, &entity, "occurred_at")?);
    }
    Ok(json!({ "checkups": checkups.len(), "links": links }))
}

/// Documents (their untrusted text included) and lab analytes in search.
///
/// An uploaded report is a document and an item with the same text. It is
/// one hit, the document, which has the date, the provider and the values;
/// its item's row leaves the index, and the words only the item has (the
/// file name, its type, what the user wrote on it) move to the document's.
fn index_documents(conn: &Connection, _ctx: &GlobalCtx<'_>) -> Result<Value> {
    conn.execute_batch(
        "DELETE FROM search_fts WHERE kind = 'metric' AND ref_id IN (SELECT code FROM codes WHERE category_id = 'labs');
         INSERT INTO search_fts (kind, ref_id, local_date, title, body)
           SELECT 'analyte', code, NULL, display, code || ' ' || coalesce(display_zh, '') || ' ' || category_id
           FROM codes WHERE category_id = 'labs';
         DELETE FROM search_fts WHERE kind = 'item'
           AND ref_id IN (SELECT i.id FROM items i JOIN documents d ON d.raw_id = i.raw_id WHERE i.part = '');
         INSERT INTO search_fts (kind, ref_id, local_date, title, body)
           SELECT 'document', d.id, d.issued_at, coalesce(d.title, 'Document'),
                  coalesce(d.provider_name, '') || ' ' ||
                  coalesce((SELECT group_concat(o.label, ' ') FROM observations o WHERE o.document_id = d.id), '') || ' ' ||
                  coalesce(d.text, '') ||
                  coalesce((SELECT ' ' || v.type || ' ' || coalesce(v.subtype, '') || ' ' || coalesce(v.place, '') || ' ' ||
                                   coalesce(i.title, '') || ' ' ||
                                   CASE WHEN v.title IS NOT i.title AND v.title IS NOT d.title THEN coalesce(v.title, '') ELSE '' END || ' ' ||
                                   CASE WHEN v.text_source = 'user' THEN v.text ELSE '' END
                            FROM items i JOIN v_items v ON v.id = i.id
                            WHERE i.raw_id = d.raw_id AND i.part = ''), '')
           FROM documents d;",
    )?;
    let documents: i64 = conn.query_row("SELECT count(*) FROM search_fts WHERE kind = 'document'", [], |r| r.get(0))?;
    Ok(json!({ "documents": documents }))
}

pub const DOC_TYPE: &str = "checkup_report";
/// A screenshot of an imaging viewer: a study's date and place, no lab rows.
pub const DOC_TYPE_IMAGING: &str = "imaging_study";
/// Longest panel title shown in a document's title.
const MAX_TITLE_PANEL: usize = 40;

pub fn document_id(raw_id: &str) -> String {
    stable_id("doc", &[raw_id])
}

pub fn provider_entity_id(name: &str) -> String {
    stable_id("ent", &["provider", name])
}

/// Longest provider name kept from a report (it is untrusted document text).
const MAX_PROVIDER: usize = 60;

/// What the report processors made of one raw object, for whoever just
/// sent it: whether it was filed as a document, as what, its date and its
/// counts as extracted (`results` were accepted, `pending_review` wait).
/// `None` when they have not looked at it (not a PDF or an image, no OCR
/// on this host, recognition off). Everything here follows from the
/// file's own bytes, and none of it is document text.
pub fn recognition(conn: &Connection, raw_id: &str) -> Result<Option<Value>> {
    let run = |p: &Processor| -> Result<Option<Value>> {
        let outputs: Option<String> = conn
            .query_row(
                "SELECT outputs FROM processor_runs WHERE id = ?1 AND status = 'ok'",
                [pipeline::run_id(p, Some(raw_id))],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(outputs.as_deref().map(serde_json::from_str).transpose()?)
    };
    let Some(x) = run(&EXTRACT)? else {
        return Ok(None);
    };
    if x["recognised"] == false {
        return Ok(Some(json!({ "recognised": false, "reason": x["reason"] })));
    }
    let doc_type: Option<String> =
        conn.query_row("SELECT doc_type FROM documents WHERE raw_id = ?1", [raw_id], |r| r.get(0)).optional()?;
    let pending = x["pending_review"].as_u64().unwrap_or(0);
    Ok(Some(json!({
        "recognised": true,
        "as": doc_type,
        "document_id": x["document_id"],
        "issued_at": x["issued_at"],
        "results": x["results"].as_u64().unwrap_or(0).saturating_sub(pending),
        "pending_review": pending,
        "rows_without_value": x["rows_without_value"],
    })))
}

/// `documents.ocr_engine` for what a provider returned.
fn engine_label(doc: &OcrDocument) -> String {
    format!("{} ({})", doc.engine, doc.engine_version)
}

/// Stores OCR output: always the pages, and for a declared report (`meta`)
/// its document row too. A candidate gets a row only if extraction
/// recognises it; its pages are its item's text either way.
fn store_ocr(
    conn: &Connection,
    models: &dyn ModelProvider,
    raw_id: &str,
    run_id: &str,
    declared: Option<&RawMeta>,
    doc: &OcrDocument,
) -> Result<Value> {
    let id = document_id(raw_id);
    conn.execute("DELETE FROM document_pages WHERE document_id = ?1", [&id])?;
    if let Some(meta) = declared {
        let text = doc.pages.iter().map(OcrDocument::page_text).collect::<Vec<_>>().join("\n\n");
        conn.execute(
            "INSERT INTO documents (id, raw_id, doc_type, language, pages, text, ocr_engine, run_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET language = excluded.language, pages = excluded.pages, text = excluded.text,
               ocr_engine = excluded.ocr_engine, run_id = excluded.run_id",
            params![id, raw_id, DOC_TYPE, meta.lang, doc.pages.len() as i64, text, engine_label(doc), run_id],
        )?;
    }
    let mut stmt = conn.prepare(
        "INSERT INTO document_pages (document_id, page, width, height, source, text, ocr, run_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    let mut sources: BTreeMap<&str, u64> = BTreeMap::new();
    for page in &doc.pages {
        *sources.entry(page.source.as_str()).or_default() += 1;
        stmt.execute(params![
            id,
            page.page,
            page.width,
            page.height,
            page.source,
            OcrDocument::page_text(page),
            serde_json::to_string(page)?,
            run_id
        ])?;
    }
    let mut out = json!({
        "document_id": id,
        "provider": models.name(),
        "engine": doc.engine,
        "engine_version": doc.engine_version,
        "pages": doc.pages.len(),
        "page_sources": sources,
    });
    if declared.is_none() {
        out["read"] = json!(true);
    }
    Ok(out)
}

/// What `report.ocr` and `report.extract` made of a file that has an item.
#[derive(Debug, Clone)]
pub(crate) struct FileReading {
    pub item_id: String,
    /// Where its pages are ([`page_text`]), filed as a document or not.
    pub document_id: String,
    /// Why OCR did not read it (`ocr_failed`, `too_many_pages`, …).
    pub unread: Option<String>,
    /// The document it was filed as: `doc_type` and title.
    pub filed: Option<(String, Option<String>)>,
}

/// Every uploaded file OCR looked at. Files it did not (no OCR on this host,
/// recognition off) are not listed, and their items stay what rules made them.
pub(crate) fn file_readings(conn: &Connection) -> Result<Vec<FileReading>> {
    conn.prepare(
        "SELECT i.id, i.raw_id, pr.outputs, d.doc_type, d.title
         FROM processor_runs pr
         JOIN items i ON i.raw_id = pr.raw_id AND i.part = ''
         LEFT JOIN documents d ON d.raw_id = i.raw_id
         WHERE pr.processor = ?1 AND pr.status = 'ok'
         ORDER BY i.id",
    )?
    .query_map([OCR.name], |r| {
        let outputs: Value = r.get::<_, Option<String>>(2)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let title: Option<String> = r.get(4)?;
        Ok(FileReading {
            item_id: r.get(0)?,
            document_id: document_id(&r.get::<_, String>(1)?),
            unread: (outputs["read"] == false).then(|| outputs["reason"].as_str().unwrap_or("not_read").to_string()),
            filed: r.get::<_, Option<String>>(3)?.map(|doc_type| (doc_type, title)),
        })
    })?
    .map(|r| Ok(r?))
    .collect()
}

/// The text of the pages stored for a file, as `documents.text` joins them;
/// `None` when OCR found no text. Untrusted document text.
pub(crate) fn page_text(conn: &Connection, document_id: &str) -> Result<Option<String>> {
    let pages: Vec<String> = conn
        .prepare_cached("SELECT text FROM document_pages WHERE document_id = ?1 ORDER BY page")?
        .query_map([document_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let text = pages.join("\n\n");
    let text = text.trim_matches('\n');
    Ok((!text.trim().is_empty()).then(|| text.to_string()))
}

fn stored_pages(conn: &Connection, document_id: &str) -> Result<Vec<OcrPage>> {
    conn.prepare("SELECT ocr FROM document_pages WHERE document_id = ?1 ORDER BY page")?
        .query_map([document_id], |r| r.get::<_, String>(0))?
        .map(|t| Ok(serde_json::from_str(&t?)?))
        .collect()
}

/// The OCR output `report.ocr` stored for a declared report.
fn stored_ocr(conn: &Connection, document_id: &str) -> Result<(OcrDocument, Option<String>)> {
    let (engine, lang): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT ocr_engine, language FROM documents WHERE id = ?1",
            [document_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("the report has not been read yet: report.ocr failed or has not run")?;
    let engine = engine.unwrap_or_default();
    Ok((OcrDocument { engine: engine.clone(), engine_version: engine, pages: stored_pages(conn, document_id)? }, lang))
}

/// The OCR output `report.ocr` cached for a candidate, or why there is none.
/// A candidate has no document row yet, so the engine comes from the run.
fn cached_ocr(conn: &Connection, document_id: &str, raw_id: &str) -> Result<Result<OcrDocument, String>> {
    let outputs: Option<String> = conn
        .query_row(
            "SELECT outputs FROM processor_runs WHERE id = ?1 AND status = 'ok'",
            [pipeline::run_id(&OCR, Some(raw_id))],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let outputs: Value = outputs.as_deref().map(serde_json::from_str).transpose()?.unwrap_or(Value::Null);
    if outputs["read"] != true {
        return Ok(Err(outputs["reason"].as_str().unwrap_or("not_read").to_string()));
    }
    let text = |key: &str| outputs[key].as_str().unwrap_or_default().to_string();
    Ok(Ok(OcrDocument { engine: text("engine"), engine_version: text("engine_version"), pages: stored_pages(conn, document_id)? }))
}

/// What a candidate must show before it is filed as a report. Nobody said
/// the file is one, so a number beside a familiar word is not enough: a row
/// counts only when it names an analyte the dictionary knows (a built-in or
/// one a schema pack defines) and its value fits that analyte (the right
/// kind of unit, a plausible size), or when the source lists it without a
/// value. Two such rows make a report; so does one that
/// carries a printed reference range; so does an imaging viewer's overlay.
/// A title above a row proves nothing (any line of text can sit there), and
/// rows that do not count still go through `models::validate` once the
/// document is filed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub imaging_overlay: bool,
    /// Rows with a value that fits a known analyte.
    pub lab_rows: usize,
    /// Of those, rows printed with a reference range.
    pub anchored_rows: usize,
    /// Rows naming a known analyte that the source shows without a value.
    pub rows_without_value: usize,
}

impl Evidence {
    pub fn of(x: &LabExtraction, ctx: &ValidateContext) -> Self {
        let mut e = Evidence {
            imaging_overlay: x.report.kind.as_deref() == Some(DOC_TYPE_IMAGING) && x.results.is_empty(),
            lab_rows: 0,
            anchored_rows: 0,
            rows_without_value: x.blank.iter().filter(|b| b.loinc.is_some()).count(),
        };
        for r in &x.results {
            let v = models::validate(r, ctx);
            let fits = v.analyte.is_some()
                && !v.reasons.iter().any(|reason| matches!(reason, Reason::UnitMismatch | Reason::ImplausibleValue));
            if fits {
                e.lab_rows += 1;
                if r.ref_low.is_some() || r.ref_high.is_some() || r.ref_text.is_some() {
                    e.anchored_rows += 1;
                }
            }
        }
        e
    }

    pub fn is_report(&self) -> bool {
        self.imaging_overlay || self.anchored_rows >= 1 || self.lab_rows + self.rows_without_value >= 2
    }
}

const INSERT_LAB: &str = "INSERT OR IGNORE INTO observations
  (id, fp, code_system, code, value_num, value_text, unit, start_ts, end_ts, tz_offset, local_date,
   source_name, source_tier, ref_low, ref_high, flag, document_id, raw_id, run_id, confidence, status,
   page, bbox, label, ref_text, value_canonical, unit_canonical, extracted, review, panel, value_as_printed)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 0, ?9, ?10, 2, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
          ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)";

fn extract(
    conn: &Connection,
    models: &dyn ModelProvider,
    dict: &Dictionary,
    cfg: &PipelineConfig,
    raw_id: &str,
    run_id: &str,
    meta: &RawMeta,
) -> Result<Value> {
    let received_at = meta.received_at.as_str();
    let declared = meta.kind == files::KIND;
    let doc_id = document_id(raw_id);
    let (ocr, lang) = if declared {
        stored_ocr(conn, &doc_id)?
    } else {
        match cached_ocr(conn, &doc_id, raw_id)? {
            Ok(ocr) => (ocr, None),
            Err(reason) => return Ok(json!({ "recognised": false, "reason": reason })),
        }
    };
    let x = models.extract(&ocr, lang.as_deref(), dict).context("extraction")?;

    let issued = x
        .report
        .issued_at
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let ctx = ValidateContext {
        dict,
        threshold: cfg.review_confidence,
        prints_flags: x.results.iter().any(|r| r.flag_as_printed.is_some()),
        has_date: issued.is_some(),
    };
    let evidence = (!declared).then(|| Evidence::of(&x, &ctx));
    if let Some(evidence) = &evidence {
        // An earlier extractor version may have filed this candidate.
        conn.execute("DELETE FROM documents WHERE id = ?1", [&doc_id])?;
        if !evidence.is_report() {
            return Ok(json!({ "recognised": false, "reason": "not_a_report", "evidence": evidence }));
        }
        let text = ocr.pages.iter().map(OcrDocument::page_text).collect::<Vec<_>>().join("\n\n");
        conn.execute(
            "INSERT INTO documents (id, raw_id, doc_type, pages, text, ocr_engine, run_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![doc_id, raw_id, DOC_TYPE, ocr.pages.len() as i64, text, engine_label(&ocr), run_id],
        )?;
    }
    let date = issued
        .or_else(|| received_at.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()))
        .context("no usable date")?
        .to_string();
    let provider: Option<String> = x
        .report
        .provider
        .as_deref()
        .map(|p| labs::fold(p).trim().chars().take(MAX_PROVIDER).collect());
    let imaging = x.report.kind.as_deref() == Some(DOC_TYPE_IMAGING) && x.results.is_empty();
    // Without a provider, the one panel a screenshot shows names it best.
    let subject: Option<String> = provider.clone().or_else(|| match x.report.panels.as_slice() {
        [only] => Some(only.chars().take(MAX_TITLE_PANEL).collect()),
        _ => None,
    });
    let what = if imaging { "Imaging study" } else { "Checkup report" };
    let title = match &subject {
        Some(s) => format!("{what} · {s} · {date}"),
        None => format!("{what} · {date}"),
    };
    let mut details = serde_json::Map::new();
    if let Some(kind) = &x.report.kind {
        details.insert("kind".into(), json!(kind));
    }
    if let Some(capture) = &x.report.capture {
        details.insert("capture".into(), json!(capture));
    }
    if !x.report.panels.is_empty() {
        details.insert("panels".into(), json!(x.report.panels));
    }
    if !x.blank.is_empty() {
        details.insert("rows_without_value".into(), serde_json::to_value(&x.blank)?);
    }
    if let Some(study) = x.report.study.as_ref().filter(|_| imaging) {
        details.insert("study".into(), serde_json::to_value(study)?);
    }
    if let Some(evidence) = &evidence {
        // Filed because of what it shows, not because someone said so.
        details.insert("recognised_by".into(), json!("content"));
        details.insert("evidence".into(), serde_json::to_value(evidence)?);
    }
    if !dict.packs().is_empty() {
        // The packs it was read with: name, version and content hash.
        details.insert("schema_packs".into(), serde_json::to_value(dict.packs())?);
    }
    conn.execute(
        "UPDATE documents SET issued_at = ?2, provider_name = ?3, provider_id = ?4, language = ?5, title = ?6, extractor = ?7,
           doc_type = ?8, details = ?9
         WHERE id = ?1",
        params![
            doc_id,
            issued.map(|d| d.to_string()),
            provider,
            provider.as_deref().map(provider_entity_id),
            x.report.language.clone().or(lang),
            title,
            models.extractor(),
            if imaging { DOC_TYPE_IMAGING } else { DOC_TYPE },
            (!details.is_empty()).then(|| Value::Object(details).to_string()),
        ],
    )?;

    let start_ts = format!("{date}T00:00:00Z");
    let mut stmt = conn.prepare_cached(INSERT_LAB)?;
    let mut seen: HashMap<(u32, String), u32> = HashMap::new();
    let mut reasons: BTreeMap<&str, u64> = BTreeMap::new();
    let (mut added, mut pending) = (0u64, 0u64);
    for r in &x.results {
        let v = models::validate(r, &ctx);
        let n = seen.entry((r.page, v.code.clone())).or_default();
        *n += 1;
        let fp = fingerprint(&["lab", raw_id, &r.page.to_string(), &v.code, &n.to_string()]);
        let status = if v.reasons.is_empty() { "auto" } else { "pending" };
        for reason in &v.reasons {
            *reasons.entry(reason.as_str()).or_default() += 1;
        }
        let review = json!({ "reasons": v.reasons.iter().map(|r| r.as_str()).collect::<Vec<_>>() });
        added += stmt.execute(params![
            from_fp("lab", &fp),
            fp,
            v.code_system,
            v.code,
            r.value,
            r.value_text,
            v.unit,
            start_ts,
            date,
            Option::<String>::None,
            r.ref_low,
            r.ref_high,
            r.flag_as_printed,
            doc_id,
            raw_id,
            run_id,
            r.confidence,
            status,
            r.page,
            serde_json::to_string(&r.bbox)?,
            r.analyte_name,
            r.ref_text,
            v.value_canonical,
            v.unit_canonical,
            serde_json::to_string(r)?,
            review.to_string(),
            r.panel,
            v.value_as_printed
        ])? as u64;
        if status == "pending" {
            pending += 1;
        }
    }

    // One event per document: a checkup, or the imaging study a viewer shows.
    let event_fp = fingerprint(&["checkup", raw_id]);
    let (event_type, category, event_title, data) = if imaging {
        let time = x.report.study.as_ref().and_then(|s| s.time.clone());
        ("imaging_study", None, title.clone(), json!({ "document_id": doc_id, "provider": provider, "time_as_printed": time }))
    } else {
        let mut data = json!({ "document_id": doc_id, "provider": provider, "results": x.results.len(), "pending_review": pending });
        if !x.report.panels.is_empty() {
            data["panels"] = json!(x.report.panels);
        }
        if !x.blank.is_empty() {
            data["rows_without_value"] = json!(x.blank.len());
        }
        ("checkup", Some("labs"), format!("{title} ({} results)", x.results.len()), data)
    };
    conn.execute(
        "INSERT OR REPLACE INTO events
           (id, fp, type, category_id, start_ts, end_ts, tz_offset, local_date, title, data, raw_id, run_id, derived)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 0, ?6, ?7, ?8, ?9, ?10, 0)",
        params![from_fp("evt", &event_fp), event_fp, event_type, category, start_ts, date, event_title, data.to_string(), raw_id, run_id],
    )?;
    let mut out = json!({
        "document_id": doc_id,
        "extractor": models.extractor(),
        "kind": x.report.kind,
        "issued_at": issued.map(|d| d.to_string()),
        "provider": provider,
        "panels": x.report.panels,
        "results": added,
        "pending_review": pending,
        "rows_without_value": x.blank.len(),
        "review_reasons": reasons,
    });
    if let Some(evidence) = &evidence {
        out["recognised"] = json!(true);
        out["evidence"] = serde_json::to_value(evidence)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BlankRow, LabResult, ReportInfo};

    fn row(name: &str, value: f64, unit: &str) -> LabResult {
        LabResult {
            analyte_name: name.into(),
            loinc: None,
            value: Some(value),
            value_text: None,
            value_as_printed: None,
            unit: Some(unit.into()),
            ref_low: None,
            ref_high: None,
            flag_as_printed: None,
            page: 1,
            bbox: [0.0; 4],
            confidence: 1.0,
            ref_text: None,
            panel: None,
            specimen: None,
        }
    }

    fn evidence(results: Vec<LabResult>, blank: Vec<BlankRow>, kind: Option<&str>) -> Evidence {
        let x = LabExtraction { report: ReportInfo { kind: kind.map(str::to_string), ..Default::default() }, results, blank };
        Evidence::of(&x, &ValidateContext { dict: Dictionary::builtin(), threshold: 0.9, prints_flags: false, has_date: true })
    }

    fn blank(name: &str, loinc: Option<&str>) -> BlankRow {
        BlankRow { analyte_name: name.into(), loinc: loinc.map(str::to_string), page: 1, panel: None }
    }

    #[test]
    fn one_bare_value_is_not_a_report_but_a_range_or_a_second_row_makes_one() {
        // A glucose reading in a chat or a meter app: a known analyte, the
        // right unit, and nothing else that says "lab report".
        let bare = evidence(vec![row("葡萄糖", 5.6, "mmol/L")], vec![], Some("lab_report"));
        assert_eq!((bare.lab_rows, bare.anchored_rows), (1, 0));
        assert!(!bare.is_report());

        let mut ranged = row("葡萄糖", 5.6, "mmol/L");
        ranged.ref_low = Some(3.9);
        ranged.ref_high = Some(6.1);
        assert!(evidence(vec![ranged], vec![], Some("lab_report")).is_report());

        // Whatever line sits above a row becomes its panel; that is no anchor.
        let mut titled = row("葡萄糖", 5.6, "mmol/L");
        titled.panel = Some("今天早上自己测的".into());
        assert!(!evidence(vec![titled], vec![], Some("lab_report")).is_report());

        let two = evidence(vec![row("葡萄糖", 5.6, "mmol/L"), row("尿酸", 356.0, "μmol/L")], vec![], Some("lab_report"));
        assert_eq!((two.lab_rows, two.anchored_rows), (2, 0));
        assert!(two.is_report());
    }

    #[test]
    fn familiar_words_with_the_wrong_units_do_not_count() {
        // A nutrition label: sodium and calcium in milligrams, with a
        // range-like column that anchors nothing.
        let mut sodium = row("钠", 300.0, "mg");
        sodium.ref_text = Some("15%".into());
        let mut calcium = row("钙", 120.0, "mg");
        calcium.panel = Some("营养成分表".into());
        let e = evidence(vec![sodium, calcium, row("能量", 1823.0, "kJ")], vec![], Some("lab_report"));
        assert_eq!((e.lab_rows, e.anchored_rows), (0, 0));
        assert!(!e.is_report());
        // A value no body produces is a misread or something else entirely.
        assert!(!evidence(vec![row("葡萄糖", 5600.0, "mmol/L"), row("尿酸", 9.0e6, "μmol/L")], vec![], None).is_report());
    }

    #[test]
    fn rows_without_values_and_viewer_overlays() {
        let glu = Dictionary::builtin().match_name("葡萄糖", false).unwrap().0.code.as_str();
        assert!(!evidence(vec![], vec![blank("葡萄糖", Some(glu))], Some("lab_report")).is_report(), "one name is not a table");
        let two = evidence(vec![], vec![blank("葡萄糖", Some(glu)), blank("尿酸", Some("3084-1"))], Some("lab_report"));
        assert_eq!(two.rows_without_value, 2);
        assert!(two.is_report());
        assert!(!evidence(vec![], vec![blank("套餐A", None), blank("套餐B", None)], Some("lab_report")).is_report());

        let overlay = evidence(vec![], vec![], Some(DOC_TYPE_IMAGING));
        assert!(overlay.imaging_overlay && overlay.is_report());
        assert!(!evidence(vec![], vec![], None).is_report());
    }

    /// Every report in the eval and acceptance sets (PDFs, scans, photos,
    /// screenshots; 67 recordings) would be filed if it arrived as an upload.
    /// One of them shows only analytes a schema pack defines: it is a report
    /// to a home with that pack, and a plain file to one without.
    #[test]
    fn every_fixture_report_passes_as_an_upload() {
        use crate::models::recorded::Recording;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reports");
        let (mut seen, mut with_a_pack) = (0, 0);
        for set in ["eval", "acceptance"] {
            for entry in std::fs::read_dir(root.join(set)).unwrap() {
                let path = entry.unwrap().path();
                if !path.to_string_lossy().ends_with(".ocr.json") {
                    continue;
                }
                let rec: Recording = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                let evidence = |dict: &Dictionary| {
                    let x = models::rules::extract(&rec.ocr, None, dict);
                    let ctx = ValidateContext {
                        dict,
                        threshold: 0.9,
                        prints_flags: x.results.iter().any(|r| r.flag_as_printed.is_some()),
                        has_date: x.report.issued_at.is_some(),
                    };
                    Evidence::of(&x, &ctx)
                };
                let id = rec.file.split('.').next().unwrap();
                let dict = crate::eval::fixture_dictionary(&root.join(set), id).unwrap();
                let e = evidence(&dict);
                assert!(e.is_report(), "{}: {e:?}", rec.file);
                if !dict.packs().is_empty() {
                    let bare = evidence(Dictionary::builtin());
                    assert!(!bare.is_report(), "{}: only its pack's analytes make it a report: {bare:?}", rec.file);
                    with_a_pack += 1;
                }
                seen += 1;
            }
        }
        assert_eq!((seen, with_a_pack), (67, 1));
    }
}
