//! Text that OCR read from an uploaded image or scan belongs to the file's
//! item, whether or not the file is a checkup report (the Text workstream of
//! `docs/extension-plan.md`).
//!
//! The screenshots in `fixtures/reports/other` are synthetic; their OCR is
//! replayed from recordings of Apple Vision, so no test here runs OCR.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use anyhow::Result;
use mirrorself_core::config::{Config, Home};
use mirrorself_core::enrich::review::{self, Edit, Review};
use mirrorself_core::enrich::{self, EnrichOptions, ModelClient, ModelConfig};
use mirrorself_core::models::{DocumentInput, ModelProvider, OcrDocument, OcrLine, OcrPage};
use mirrorself_core::pipeline::report::{document_id, MAX_CANDIDATE_PAGES};
use mirrorself_core::query::{ItemQuery, SearchQuery};
use mirrorself_core::App;
use rusqlite::types::ValueRef;
use serde_json::{json, Value};

const TAKEAWAY: &str = "other/zh-takeaway-2026.screenshot-p1.jpg";
const TRAIN: &str = "other/zh-train-2026.screenshot-p1.jpg";
const REPORT: &str = "acceptance/zh-app-2025.screenshot-p1.jpg";

const TAKEAWAY_TEXT: &str = "12:47\n5G\n订单已送达\n感谢使用示例外卖，期待再次光临\n青柠小馆（测试路店）\n宫保鸡丁饭\nx1\n¥28.00\n\
Iced Americano\nx2\n¥25.00\n配送费\n¥3.50\n实付\n¥56.50\n送达时间\n2026-11-20 12:41\n收货地址\n样例大厦8层\n订单号码\n8000 0012 3456";

const SCAN: &[u8] = include_bytes!("../../../fixtures/files/scan.pdf");
const ITINERARY: &[u8] = include_bytes!("../../../fixtures/files/itinerary.pdf");
const PHOTO_EXIF: &[u8] = include_bytes!("../../../fixtures/files/photo_exif.jpg");
const PLAIN_PNG: &[u8] = include_bytes!("../../../fixtures/files/image_plain.png");
/// A model's answer: title 示例咖啡店收据, subtype receipt, and a text.
const MODEL_RECEIPT: &[u8] = include_bytes!("../../../fixtures/files/model/valid_receipt.json");

fn reports() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reports")
}

fn home_with(provider: &str, recognise: Option<bool>) -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    configure(&home, |c| {
        c.ocr.provider = Some(provider.into());
        c.ocr.recognise_uploads = recognise;
    });
    (dir, home)
}

fn configure(home: &Home, change: impl FnOnce(&mut Config)) {
    let mut config = Config::load(home).unwrap();
    change(&mut config);
    config.save(home).unwrap();
}

fn recorded() -> String {
    format!("recorded:{}", reports().display())
}

/// A home that replays the recorded OCR of every fixture.
fn new_app() -> (tempfile::TempDir, App) {
    let (dir, home) = home_with(&recorded(), None);
    (dir, App::open(home).unwrap())
}

/// Uploads a file under `name`; returns its raw id and item id.
fn upload(app: &App, name: &str, bytes: &[u8]) -> (String, String) {
    let report = app.import_auto(Some(name.into()), bytes, true).unwrap();
    let errors: Vec<_> = report.process.as_ref().unwrap().errors().collect();
    assert!(errors.is_empty(), "{name}: {errors:?}");
    let item = enrich::item_id_for(&report.raw_id);
    (report.raw_id, item)
}

fn upload_fixture(app: &App, name: &str, path: &str) -> (String, String) {
    upload(app, name, &std::fs::read(reports().join(path)).unwrap())
}

/// The item as `mirrorself items show` and `v_items_all` have it.
fn item(app: &App, id: &str) -> Value {
    review::show(app.conn(), id).unwrap()["item"].clone()
}

fn edit(app: &App, id: &str, e: Edit) {
    review::review(app, id, Review::Edit(e)).unwrap();
}

/// `(kind, id)` of every hit.
fn search(app: &App, q: &str) -> Vec<(String, String)> {
    let found = app.query().search(&SearchQuery { query: q.into(), ..Default::default() }).unwrap();
    found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["kind"].as_str().unwrap().to_string(), r["id"].as_str().unwrap().to_string()))
        .collect()
}

fn hit(kind: &str, id: &str) -> Vec<(String, String)> {
    vec![(kind.to_string(), id.to_string())]
}

fn count(app: &App, sql: &str) -> i64 {
    app.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Every row of a query, rendered for exact comparison.
fn dump(app: &App, sql: &str) -> Vec<String> {
    let mut stmt = app.conn().prepare(sql).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| match r.get_ref(i).unwrap() {
                ValueRef::Null => "NULL".to_string(),
                ValueRef::Integer(v) => v.to_string(),
                ValueRef::Real(v) => format!("{v:?}"),
                ValueRef::Text(t) => format!("{:?}", String::from_utf8_lossy(t)),
                ValueRef::Blob(b) => format!("blob:{}", b.len()),
            })
            .collect::<Vec<_>>()
            .join(" | "))
    })
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}

/// Items, documents and search rows: what this workstream changes.
fn snapshot(app: &App) -> [Vec<String>; 3] {
    [
        dump(app, "SELECT * FROM v_items_all ORDER BY id"),
        dump(app, "SELECT * FROM v_documents ORDER BY id"),
        dump(app, "SELECT kind, ref_id, local_date, title, body FROM search_fts ORDER BY kind, ref_id"),
    ]
}

/// OCR from a script: lines for the files it knows, an error for others.
struct Scripted(Vec<(Vec<u8>, Vec<&'static str>)>);

impl ModelProvider for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }

    fn ocr(&self, input: &DocumentInput<'_>) -> Result<OcrDocument> {
        let (_, texts) = self.0.iter().find(|(bytes, _)| bytes == input.bytes).ok_or_else(|| anyhow::anyhow!("cannot decode this file"))?;
        let line = |(i, t): (usize, &&'static str)| {
            let y = 100.0 + 60.0 * i as f64;
            OcrLine { text: t.to_string(), bbox: [50.0, y, 600.0, y + 30.0], confidence: 1.0, words: Vec::new() }
        };
        let lines = texts.iter().enumerate().map(line).collect();
        let page = OcrPage { page: 1, width: 1080.0, height: 1920.0, source: "ocr".into(), lines, alt_lines: None };
        Ok(OcrDocument { engine: "scripted".into(), engine_version: "1".into(), pages: vec![page] })
    }
}

/// A provider for steps that must not run OCR.
struct NoOcr;

impl ModelProvider for NoOcr {
    fn name(&self) -> String {
        "no-ocr".into()
    }

    fn ocr(&self, _input: &DocumentInput<'_>) -> Result<OcrDocument> {
        panic!("OCR must not run again");
    }
}

/// A model endpoint that gives one canned answer.
struct OneAnswer(RefCell<Option<Vec<u8>>>);

impl ModelClient for OneAnswer {
    fn chat(&self, _request: &Value) -> Result<Vec<u8>> {
        Ok(self.0.borrow_mut().take().expect("one call"))
    }
}

/// Asks the (canned) model about an item and confirms its answer.
fn confirm_model_answer(app: &App, id: &str) {
    let opts = EnrichOptions { ids: vec![id.into()], ..Default::default() };
    let report = enrich::enrich(app, Some(&OneAnswer(RefCell::new(Some(MODEL_RECEIPT.to_vec())))), &opts).unwrap();
    assert_eq!(report["needs_review"], 1, "{report}");
    review::review(app, id, Review::Confirm { annotation: None }).unwrap();
}

#[test]
fn a_screenshot_of_anything_is_found_by_its_text() {
    let (_dir, app) = new_app();
    let (_, order) = upload_fixture(&app, "IMG_2001.jpg", TAKEAWAY);
    let (_, ticket) = upload_fixture(&app, "IMG_2002.jpg", TRAIN);

    // Chinese words match as substrings, Latin ones as words.
    assert_eq!(search(&app, "宫保鸡丁"), hit("item", &order));
    assert_eq!(search(&app, "americano"), hit("item", &order));
    assert_eq!(search(&app, "云杉南站 二等座"), hit("item", &ticket));
    assert_eq!(search(&app, "G1234"), hit("item", &ticket));
    assert_eq!(search(&app, "gate closes"), hit("item", &ticket));
    // And the file name still does.
    assert_eq!(search(&app, "IMG_2001"), hit("item", &order));

    let i = item(&app, &order);
    assert_eq!(i["text"], TAKEAWAY_TEXT);
    assert_eq!(i["text_source"], "ocr");
    assert_eq!((&i["type"], &i["subtype"], &i["title"]), (&json!("photo"), &Value::Null, &json!("IMG_2001")));
    assert_eq!((&i["status"], &i["method"]), (&json!("needs_review"), &json!("rule")));
    assert_eq!(i["data"]["reason"], "text_not_classified");
    assert_eq!(i["data"].get("unread"), None);
    // The rule values are not touched.
    let rule = review::show(app.conn(), &order).unwrap()["rule"].clone();
    assert_eq!((&rule["text"], &rule["status"]), (&Value::Null, &json!("needs_review")));
    assert_eq!(count(&app, "SELECT count(*) FROM items WHERE json_extract(data, '$.reason') = 'no_metadata'"), 2);

    // Every way of reading items agrees.
    let q = app.query().items(&ItemQuery { status: Some("needs_review".into()), include_text: Some(true), ..Default::default() }).unwrap();
    assert_eq!(q["count"], 2);
    let listed = q["items"].as_array().unwrap().iter().find(|r| r["id"] == order.as_str()).unwrap();
    assert_eq!((&listed["text"], &listed["text_source"]), (&json!(TAKEAWAY_TEXT), &json!("ocr")));
    assert_eq!(listed["text_chars"], TAKEAWAY_TEXT.chars().count());
    let queue = review::queue(app.conn(), None).unwrap();
    assert_eq!(queue["items"].as_array().unwrap().iter().map(|i| &i["reason"]).collect::<Vec<_>>(), ["text_not_classified", "text_not_classified"]);
    assert_eq!(count(&app, "SELECT count(*) FROM documents"), 0);

    // Once someone says what it is, it no longer waits, and keeps its text.
    edit(&app, &order, Edit { title: Some("午饭".into()), subtype: Some("receipt".into()), ..Default::default() });
    let i = item(&app, &order);
    assert_eq!((&i["status"], &i["title"], &i["subtype"]), (&json!("confirmed"), &json!("午饭"), &json!("receipt")));
    assert_eq!((&i["text"], &i["text_source"]), (&json!(TAKEAWAY_TEXT), &json!("ocr")));
    assert_eq!(i["data"].get("reason"), None);
    assert_eq!(search(&app, "宫保鸡丁"), hit("item", &order));
    assert_eq!(search(&app, "午饭"), hit("item", &order));
}

#[test]
fn text_is_the_edit_then_the_rule_then_ocr_then_the_model() {
    let (_dir, home) = home_with("none", None);
    configure(&home, |c| {
        c.model = ModelConfig { endpoint: Some("http://127.0.0.1:1/v1".into()), model: Some("synthetic-vl".into()), ..Default::default() };
    });
    let mut app = App::open(home).unwrap();
    app.set_model_provider(Box::new(Scripted(vec![
        (ITINERARY.to_vec(), vec!["pixels of the itinerary"]),
        (SCAN.to_vec(), vec!["pixels of the scan"]),
        (PLAIN_PNG.to_vec(), vec![]),
    ])));
    let text = |app: &App, id: &str| {
        let i = item(app, id);
        (i["text"].as_str().map(str::to_string), i["text_source"].as_str().map(str::to_string))
    };
    let from = |t: &str, source: &str| (Some(t.to_string()), Some(source.to_string()));

    // A PDF's own text layer beats OCR of the same pages.
    let (_, pdf) = upload(&app, "itinerary.pdf", ITINERARY);
    let (t, source) = text(&app, &pdf);
    assert!(t.unwrap().starts_with("行程单\nSynthetic itinerary"));
    assert_eq!(source.as_deref(), Some("rule"));
    assert_eq!(item(&app, &pdf)["status"], "auto");
    assert!(search(&app, "pixels itinerary").is_empty());

    // OCR beats a confirmed model answer, which still fills what is missing.
    let (_, scan) = upload(&app, "scan.pdf", SCAN);
    assert_eq!(text(&app, &scan), from("pixels of the scan", "ocr"));
    confirm_model_answer(&app, &scan);
    assert_eq!(text(&app, &scan), from("pixels of the scan", "ocr"));
    let i = item(&app, &scan);
    assert_eq!((&i["title"], &i["subtype"], &i["method"], &i["status"]), (&json!("示例咖啡店收据"), &json!("receipt"), &json!("ai"), &json!("confirmed")));

    // An edit beats all of them, also one that empties the field.
    edit(&app, &scan, Edit { text: Some("what it really says".into()), ..Default::default() });
    assert_eq!(text(&app, &scan), from("what it really says", "user"));
    assert_eq!(search(&app, "really says"), hit("item", &scan));
    assert!(search(&app, "pixels scan").is_empty());
    edit(&app, &scan, Edit { clear: vec!["text".into()], ..Default::default() });
    assert_eq!(text(&app, &scan), (None, None));

    // With nothing in the pixels, the confirmed model answer is all there is.
    let (_, png) = upload(&app, "plain.png", PLAIN_PNG);
    assert_eq!(text(&app, &png), (None, None));
    confirm_model_answer(&app, &png);
    assert_eq!(text(&app, &png), from("示例咖啡店\n拿铁 x2\n合计 CNY 38.00", "ai"));
}

#[test]
fn a_recognised_report_is_classified_and_found_once() {
    let (_dir, app) = new_app();
    let (raw, report) = upload_fixture(&app, "IMG_3001.jpg", REPORT);
    let doc = document_id(&raw);

    let i = item(&app, &report);
    assert_eq!((&i["status"], &i["type"], &i["subtype"]), (&json!("auto"), &json!("photo"), &json!("checkup_report")));
    assert_eq!(i["title"], "Checkup report · 肾功一号(UREA,UA,CREA, eGFR) · 2025-08-21", "its document's title, not the file name");
    assert_eq!((&i["data"]["title_source"], i["data"].get("reason")), (&json!("document"), None));
    assert_eq!(i["text_source"], "ocr");
    let doc_text: String = app.conn().query_row("SELECT text FROM documents WHERE id = ?1", [&doc], |r| r.get(0)).unwrap();
    assert_eq!(i["text"], doc_text);
    assert_eq!(review::queue(app.conn(), None).unwrap()["count"], 0);

    // Its words lead to the document alone, and so does the file name.
    let of_analyte = |id: &str| ("analyte".to_string(), id.to_string());
    assert_eq!(search(&app, "尿素"), [("document".to_string(), doc.clone()), of_analyte("22664-7"), of_analyte("3094-0")]);
    assert_eq!(search(&app, "当前就诊人"), hit("document", &doc));
    assert_eq!(search(&app, "IMG_3001"), hit("document", &doc));
    assert_eq!(count(&app, "SELECT count(*) FROM search_fts WHERE kind = 'item'"), 0);

    // What the user writes on the item finds the document too.
    edit(&app, &report, Edit { title: Some("爸爸的复查".into()), place: Some("Synthetic Clinic".into()), ..Default::default() });
    assert_eq!(item(&app, &report)["title"], "爸爸的复查");
    assert_eq!(search(&app, "爸爸的复查"), hit("document", &doc));
    assert_eq!(search(&app, "synthetic clinic"), hit("document", &doc));
    edit(&app, &report, Edit { text: Some("corrected wording".into()), ..Default::default() });
    assert_eq!(search(&app, "corrected wording"), hit("document", &doc));
    assert_eq!(search(&app, "当前就诊人"), hit("document", &doc), "the document keeps the text it was read with");

    // Hiding the item takes its words along; the document stays.
    review::review(&app, &report, Review::Reject { annotation: None }).unwrap();
    assert!(search(&app, "爸爸的复查").is_empty());
    assert_eq!(search(&app, "当前就诊人"), hit("document", &doc));

    // An imaging viewer's screen is classified as what it is.
    let (_, viewer) = upload_fixture(&app, "IMG_3002.jpg", "acceptance/zh-viewer-2025.screenshot-p1.jpg");
    let i = item(&app, &viewer);
    assert_eq!((&i["status"], &i["subtype"]), (&json!("auto"), &json!("imaging_study")));
}

/// A PNG that records when it was taken and nothing else, as a phone's
/// screenshot does.
fn png_with_capture_time() -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    let ifd = |tag: u16, kind: u16, n: u32, value: u32| [&1u16.to_le_bytes()[..], &tag.to_le_bytes(), &kind.to_le_bytes(), &n.to_le_bytes(), &value.to_le_bytes(), &[0; 4]].concat();
    tiff.extend(ifd(0x8769, 4, 1, 26));
    tiff.extend(ifd(0x9003, 2, 20, 44));
    tiff.extend(b"2026:11:20 12:47:05\0");
    [&b"\x89PNG\r\n\x1a\n"[..], &(tiff.len() as u32).to_be_bytes(), b"eXIf", &tiff, &[0; 4]].concat()
}

fn blank_pdf(pages: usize) -> Vec<u8> {
    let kids: String = (0..pages).map(|i| format!("{} 0 R ", i + 3)).collect();
    let mut out = format!("%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Count {pages} /Kids [{kids}] >>\nendobj\n");
    for i in 0..pages {
        out.push_str(&format!("{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>\nendobj\n", i + 3));
    }
    (out + "trailer\n<< /Root 1 0 R >>\n%%EOF\n").into_bytes()
}

#[test]
fn what_waits_for_review_says_whether_its_text_was_read() {
    let (_dir, home) = home_with("none", None);
    let mut app = App::open(home).unwrap();
    let timed = png_with_capture_time();
    app.set_model_provider(Box::new(Scripted(vec![
        (PLAIN_PNG.to_vec(), vec![" "]),
        (SCAN.to_vec(), vec!["scanned words"]),
        (PHOTO_EXIF.to_vec(), vec!["a street sign"]),
        (timed.clone(), vec!["words on a screen"]),
    ])));
    let state = |name: &str, bytes: &[u8]| {
        let (_, id) = upload(&app, name, bytes);
        let i = item(&app, &id);
        (i["status"].as_str().unwrap().to_string(), i["data"]["reason"].as_str().map(str::to_string), i["data"]["unread"].as_str().map(str::to_string))
    };
    let waits = |reason: &str, unread: Option<&str>| ("needs_review".to_string(), Some(reason.to_string()), unread.map(str::to_string));

    assert_eq!(state("scan.pdf", SCAN), waits("text_not_classified", None));
    assert_eq!(state("plain.png", PLAIN_PNG), waits("no_text_read", Some("no_text_found")));
    assert_eq!(state("broken.png", b"\x89PNG\r\n\x1a\nnot really"), waits("no_text_read", Some("ocr_failed")));
    assert_eq!(state("anim.gif", b"GIF89a......"), waits("no_text_read", Some("unsupported_format")));
    assert_eq!(state("manual.pdf", &blank_pdf(MAX_CANDIDATE_PAGES + 1)), waits("no_text_read", Some("too_many_pages")));
    // Why OCR failed is known here: the rules saw that the PDF is encrypted.
    let locked = String::from_utf8(blank_pdf(1)).unwrap().replace("/Root 1 0 R", "/Root 1 0 R /Encrypt 9 0 R");
    assert_eq!(state("locked.pdf", locked.as_bytes()), waits("no_text_read", Some("encrypted")));
    // OCR never looks at other kinds of file; their reason is the rules'.
    assert_eq!(state("archive.zip", b"PK\x03\x04 synthetic"), waits("unsupported_format", None));

    // A camera's photo is a photo, whatever is written in it: found by that
    // text, not queued. A capture time alone says nothing about a screenshot.
    assert_eq!(state("IMG_0001.jpg", PHOTO_EXIF), ("auto".to_string(), None, None));
    assert_eq!(search(&app, "street sign").len(), 1);
    assert_eq!(state("IMG_0002.png", &timed), waits("text_not_classified", None));
    assert_eq!(count(&app, "SELECT count(*) FROM v_items WHERE local_date = '2026-11-20' AND text_source = 'ocr'"), 1);
}

/// Puts the index in the state the build before this one left: pages stored
/// by `report.ocr` that no item shows.
fn forget_file_text(app: &App) {
    app.conn()
        .execute_batch(
            "DELETE FROM item_effective;
             DELETE FROM processor_runs WHERE processor IN ('files.review_apply', 'report.index');
             DELETE FROM search_fts WHERE kind IN ('item', 'document');
             INSERT INTO search_fts (kind, ref_id, local_date, title, body)
               SELECT 'item', id, local_date, coalesce(title, type), type || ' ' || coalesce(text, '') FROM items;",
        )
        .unwrap();
}

#[test]
fn an_existing_index_gains_the_text_without_ocr() {
    let (_dir, mut app) = new_app();
    let (_, order) = upload_fixture(&app, "IMG_2001.jpg", TAKEAWAY);
    let (raw, report) = upload_fixture(&app, "IMG_3001.jpg", REPORT);
    let expected = snapshot(&app);
    app.set_model_provider(Box::new(NoOcr));

    forget_file_text(&app);
    assert_eq!((&item(&app, &order)["text"], &item(&app, &report)["status"]), (&Value::Null, &json!("needs_review")));
    assert!(search(&app, "宫保鸡丁").is_empty());

    let run = app.process(false).unwrap();
    assert!(run.errors().next().is_none());
    assert!(run.runs.iter().all(|r| r.raw_id.is_none()), "no file was read again");
    assert_eq!(search(&app, "宫保鸡丁"), hit("item", &order));
    assert_eq!(search(&app, "当前就诊人"), hit("document", &document_id(&raw)));
    assert_eq!(snapshot(&app), expected);
    assert!(app.process(false).unwrap().runs.is_empty(), "and then it is up to date");

    // A new version of the file rules, or of the extractor, rewrites its own
    // rows from the vault and the stored pages.
    for processor in ["files.rule", "report.extract"] {
        app.conn().execute("UPDATE processor_runs SET version = '0.0.1' WHERE processor = ?1", [processor]).unwrap();
        let run = app.process(false).unwrap();
        assert_eq!(run.runs.iter().filter(|r| r.raw_id.is_some()).map(|r| r.processor.as_str()).collect::<Vec<_>>(), [processor; 2]);
        assert_eq!(snapshot(&app), expected, "{processor}");
    }
}

#[test]
fn a_rebuild_reproduces_every_row() {
    let (_dir, app) = new_app();
    let (_, order) = upload_fixture(&app, "IMG_2001.jpg", TAKEAWAY);
    upload_fixture(&app, "IMG_2002.jpg", TRAIN);
    let (_, report) = upload_fixture(&app, "IMG_3001.jpg", REPORT);
    upload_fixture(&app, "checkup.pdf", "acceptance/zh-clinic-2026.pdf");
    upload(&app, "itinerary.pdf", ITINERARY);
    edit(&app, &order, Edit { subtype: Some("receipt".into()), ..Default::default() });
    edit(&app, &report, Edit { title: Some("爸爸的复查".into()), ..Default::default() });
    let before = snapshot(&app);
    assert_eq!((before[0].len(), before[1].len()), (5, 2));

    app.process(true).unwrap();
    assert_eq!(snapshot(&app), before, "process --rebuild");

    let home = app.home().clone();
    drop(app);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", home.index_path().display()));
    }
    let app = App::open(home).unwrap();
    assert!(app.process(false).unwrap().errors().next().is_none());
    assert_eq!(snapshot(&app), before, "from the vault alone");
}

/// Without OCR, and with recognition switched off, items are what the rules
/// made them.
#[test]
fn without_ocr_nothing_changes() {
    for (provider, recognise) in [("none".to_string(), None), (recorded(), Some(false))] {
        let (_dir, home) = home_with(&provider, recognise);
        let app = App::open(home).unwrap();
        let (_, order) = upload_fixture(&app, "IMG_2001.jpg", TAKEAWAY);
        let (_, report) = upload_fixture(&app, "IMG_3001.jpg", REPORT);
        for id in [&order, &report] {
            let i = item(&app, id);
            assert_eq!((&i["status"], &i["data"]["reason"]), (&json!("needs_review"), &json!("no_metadata")));
            assert_eq!((&i["text"], &i["text_source"], i["data"].get("unread")), (&Value::Null, &Value::Null, None));
        }
        assert_eq!(count(&app, "SELECT count(*) FROM item_effective"), 0);
        assert!(search(&app, "宫保鸡丁").is_empty());
        assert_eq!(search(&app, "IMG_3001"), hit("item", &report));
    }
}

/// Columns are only ever added at the end of an agent-facing view.
#[test]
fn v_items_keeps_its_columns_in_order() {
    let (_dir, app) = new_app();
    for view in ["v_items", "v_items_all"] {
        let stmt = app.conn().prepare(&format!("SELECT * FROM {view}")).unwrap();
        assert_eq!(
            stmt.column_names(),
            [
                "id", "type", "subtype", "category", "title", "text", "event_start", "event_end", "tz_offset", "local_date",
                "received_at", "source_updated_at", "lat", "lon", "place", "data", "confidence", "method", "status", "raw_id",
                "source", "raw_kind", "file_name", "mime", "annotation_id", "pending_annotations", "edited", "text_source",
            ],
            "{view}"
        );
    }
}
