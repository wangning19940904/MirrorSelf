//! Collections: kinds of record that schema packs define, filled by a sync
//! recipe or by filing an item (docs/extension-plan.md, "Formats"). Every
//! record here is synthetic.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use mirrorself_core::collections::{self, CATEGORIES};
use mirrorself_core::config::{Config, Home};
use mirrorself_core::enrich::review::{self, Review};
use mirrorself_core::error::user_error;
use mirrorself_core::labs::presets;
use mirrorself_core::pipeline::ProcessReport;
use mirrorself_core::query::{SearchQuery, TimelineQuery};
use mirrorself_core::{sync, App, UserError};
use serde_json::{json, Map, Value};

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/sync/fake_cli.sh");

fn t(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

struct Env {
    dir: tempfile::TempDir,
    home: Home,
}

impl Env {
    /// A home with these presets in `schema/`.
    fn new(packs: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().join("home"));
        App::init(&home, "server", None).unwrap();
        for name in packs {
            presets::install(&home.schema_dir(), name).unwrap();
        }
        Self { dir, home }
    }

    fn open(&self) -> App {
        App::open(self.home.clone()).unwrap()
    }

    fn output(&self) -> PathBuf {
        self.dir.path().join("out.json")
    }

    /// Writes mirrorself.toml anew: no OCR, and this recipe's item rules.
    fn configure(&self, name: &str, items: &str) {
        let base = std::fs::read_to_string(self.home.config_path()).unwrap();
        let base = base.split("# test\n").next().unwrap().trim_end().to_string();
        let recipe = format!(
            "{base}\n# test\n[[sync]]\nname = \"{name}\"\nadapter = \"cli\"\nsource = \"{name}\"\nkind = \"cli_response\"\ninterval = \"1h\"\n\
             overlap = \"7d\"\nlookback = \"30d\"\nutc_offset = \"+08:00\"\n[sync.cli]\nprogram = \"sh\"\nargs = [\"{SCRIPT}\", \"{{{{since}}}}\"]\n\
             [sync.cli.env]\nFAKE_CLI_OUTPUT = \"{}\"\n{items}",
            self.output().display()
        );
        std::fs::write(self.home.config_path(), recipe).unwrap();
    }

    fn answer(&self, v: Value) {
        std::fs::write(self.output(), v.to_string()).unwrap();
    }

    fn pack(&self, file: &str, text: &str) {
        std::fs::create_dir_all(self.home.schema_dir()).unwrap();
        std::fs::write(self.home.schema_dir().join(file), text).unwrap();
    }

    fn delete_index(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.home.index_path().display()));
        }
    }
}

/// Fetches what `env.answer` holds now.
fn sync(app: &App, name: &str, now: &str) -> ProcessReport {
    let run = sync::run_recipe(app, name, t(now)).unwrap();
    assert_eq!(run.status, "ok", "{:?}", run.error);
    let report = run.process.unwrap();
    no_errors(&report);
    report
}

fn no_errors(report: &ProcessReport) {
    let errors: Vec<_> = report.errors().collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn sql(app: &App, sql: &str) -> Value {
    app.query().run_sql(sql).unwrap_or_else(|e| panic!("{sql}: {e:#}"))["rows"].take()
}

fn outputs(report: &ProcessReport, processor: &str) -> Value {
    report.runs.iter().find(|r| r.processor == processor).unwrap_or_else(|| panic!("{processor} did not run")).outputs.clone()
}

fn values(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

/// An item with nothing but a name and a line of text.
fn note(app: &App, name: &str, text: &str) -> String {
    let report = app.import_bytes("auto", Some(name.into()), text.as_bytes(), true).unwrap();
    no_errors(report.process.as_ref().unwrap());
    app.conn().query_row("SELECT id FROM items WHERE raw_id = ?1", [&report.raw_id], |r| r.get(0)).unwrap()
}

/// Everything derived that a rebuild has to reproduce.
fn snapshot(app: &App) -> Vec<String> {
    let mut out = Vec::new();
    for query in [
        "SELECT * FROM records ORDER BY id",
        "SELECT * FROM record_items ORDER BY item_id",
        "SELECT * FROM v_timeline ORDER BY kind, id",
        "SELECT kind, ref_id, local_date, title, body FROM search_fts ORDER BY kind, ref_id",
        "SELECT name, sql FROM sqlite_master WHERE type = 'view' ORDER BY name",
        "SELECT id, hlc, actor, op, target, payload FROM ops_log ORDER BY id",
    ] {
        let mut stmt = app.conn().prepare(query).unwrap();
        let n = stmt.column_count();
        let rows: Vec<String> = stmt
            .query_map([], |r| (0..n).map(|i| r.get_ref(i).map(|v| format!("{v:?}"))).collect::<Result<Vec<_>, _>>().map(|v| v.join("|")))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        out.push(format!("{query}: {}", rows.len()));
        out.extend(rows);
    }
    out
}

const BOOK_ITEMS: &str = r#"[sync.items]
subtype = "book"
records = "books"
collection = "book"
[sync.items.fields]
title = "title"
author = "authors"
status = "shelf"
finished_on = "finished"
rating = "stars"
pages = "pages"
isbn = "isbn"
owned = { value = true }
price = { path = "price.fen", currency = "CNY", minor_units = true }
"#;

fn first_books() -> Value {
    json!({ "books": [
        { "title": "The Paper Harbour", "authors": ["Lin Xi", "Zhou Ye"], "shelf": "Read", "finished": "2026-10-28",
          "stars": 4.5, "pages": 312, "isbn": 9780000000019i64, "price": { "fen": 6850 } },
        { "title": "远山来信", "authors": ["沈予"], "shelf": "reading", "finished": null, "pages": "1,024", "price": { "fen": 9900 } },
        { "title": "Small Machines", "authors": [], "shelf": "want" },
    ]})
}

/// A week later: the first book is unchanged, the second is finished, a new
/// one appears, and the third has left the window.
fn later_books() -> Value {
    json!({ "books": [
        first_books()["books"][0],
        { "title": "远山来信", "authors": ["沈予"], "shelf": "read", "finished": "2026-11-05", "stars": 5, "pages": 1024, "price": { "fen": 9900 } },
        { "title": "Salt Maps", "authors": ["A. Brandt"], "shelf": "read", "finished": "2026-11-06T23:30:00Z", "stars": "about four" },
    ]})
}

/// A recipe fills a collection. Windows overlap, so the same book arrives
/// more than once: it stays one record, with what the newest response says.
#[test]
fn a_recipe_fills_a_collection_and_the_newest_response_wins() {
    let env = Env::new(&["book"]);
    env.configure("shelf", BOOK_ITEMS);
    env.answer(first_books());
    let app = env.open();
    let report = sync(&app, "shelf", "2026-11-01T00:00:00Z");
    assert_eq!(
        outputs(&report, "collections.records"),
        json!({
            "records": 3, "filed": 0, "replaced": 0, "records_with_problems": 1, "filings_waiting": 0,
            "recipes": [{ "recipe": "shelf", "collection": "book", "records_read": 3, "problems": [] }],
        })
    );
    // A book without an author lacks part of the key, and says what follows.
    let keyless = r#"[{"field":"author","problem":"part of the key, but it has no value, so a later response adds this record again"}]"#;
    let select = "SELECT title, author, status, finished_on, rating, pages, isbn, owned, price, price_minor, price_text, price_currency,
                         local_date, record_origin, record_problems FROM v_c_book ORDER BY title";
    assert_eq!(
        sql(&app, select),
        json!([
            ["Small Machines", null, "want", null, null, null, null, 1, null, null, null, null, null, "sync", keyless],
            ["The Paper Harbour", "Lin Xi, Zhou Ye", "read", "2026-10-28", 4.5, 312, "9780000000019", 1, 68.5, 6850, "68.50", "CNY", "2026-10-28", "sync", "[]"],
            ["远山来信", "沈予", "reading", null, null, 1024, null, 1, 99.0, 9900, "99.00", "CNY", null, "sync", "[]"],
        ])
    );

    env.answer(later_books());
    let report = sync(&app, "shelf", "2026-11-08T00:00:00Z");
    let out = outputs(&report, "collections.records");
    // Six items hold four books: the two that came twice are one record each.
    assert_eq!((&out["records"], &out["replaced"], &out["records_with_problems"]), (&json!(4), &json!(2), &json!(2)));
    let what = r#"[{"field":"rating","problem":"'about four' is not a number"}]"#;
    assert_eq!(
        sql(&app, select),
        json!([
            ["Salt Maps", "A. Brandt", "read", "2026-11-07", null, null, null, 1, null, null, null, null, "2026-11-07", "sync", what],
            ["Small Machines", null, "want", null, null, null, null, 1, null, null, null, null, null, "sync", keyless],
            ["The Paper Harbour", "Lin Xi, Zhou Ye", "read", "2026-10-28", 4.5, 312, "9780000000019", 1, 68.5, 6850, "68.50", "CNY", "2026-10-28", "sync", "[]"],
            ["远山来信", "沈予", "read", "2026-11-05", 5.0, 1024, null, 1, 99.0, 9900, "99.00", "CNY", "2026-11-05", "sync", "[]"],
        ])
    );
    // v_records spans collections, and each record points at the item and
    // the response it was read from.
    assert_eq!(
        sql(&app, "SELECT r.title, r.sources, r.recipe, r.category, i.subtype, r.raw_id = i.raw_id, r.source FROM v_records r JOIN v_items i ON i.id = r.item_id ORDER BY r.title"),
        json!([
            ["Salt Maps", 1, "shelf", "culture", "book", 1, "shelf"],
            ["Small Machines", 1, "shelf", "culture", "book", 1, "shelf"],
            ["The Paper Harbour", 2, "shelf", "culture", "book", 1, "shelf"],
            ["远山来信", 2, "shelf", "culture", "book", 1, "shelf"],
        ])
    );
    // Exact sums, and a count without naming a column.
    assert_eq!(sql(&app, "SELECT price_currency, sum(price_minor) FROM v_c_book WHERE price_minor IS NOT NULL GROUP BY 1"), json!([["CNY", 16750]]));
    assert_eq!(sql(&app, "SELECT count(*) FROM v_c_book"), json!([[4]]));
    // The base tables stay out of reach.
    assert!(app.query().run_sql("SELECT * FROM records").is_err());
    assert!(app.process(false).unwrap().runs.is_empty());

    let before = snapshot(&app);
    no_errors(&app.process(true).unwrap());
    assert_eq!(snapshot(&app), before);
    drop(app);
    env.delete_index();
    let app = env.open();
    no_errors(&app.process(false).unwrap());
    assert_eq!(snapshot(&app), before);
}

/// With `key_field` the newer response replaces the item itself; without a
/// full key in the record, the recipe's key is what identifies it.
#[test]
fn a_recipes_own_key_identifies_records_that_lack_the_collections() {
    let env = Env::new(&["book"]);
    env.configure("shelf", &BOOK_ITEMS.replace("collection = ", "key_field = \"id\"\ncollection = "));
    env.answer(json!({ "books": [{ "id": "b-1", "title": "Untitled draft", "authors": [], "shelf": "want" }, { "id": "b-2", "title": "Untitled draft", "authors": [] }] }));
    let app = env.open();
    sync(&app, "shelf", "2026-11-01T00:00:00Z");
    let id = "SELECT record_id FROM v_c_book WHERE status IS NOT NULL";
    let first = sql(&app, id);
    env.answer(json!({ "books": [{ "id": "b-1", "title": "A Name at Last", "authors": [], "shelf": "reading" }] }));
    sync(&app, "shelf", "2026-11-08T00:00:00Z");
    assert_eq!(sql(&app, "SELECT title, status FROM v_c_book ORDER BY title"), json!([["A Name at Last", "reading"], ["Untitled draft", null]]));
    assert_eq!(sql(&app, id), first, "the same record, renamed");
}

/// Nothing is dropped in silence: a value that does not fit leaves a note on
/// its record, and a mapping that cannot work is reported with the run.
#[test]
fn what_does_not_fit_is_said_where_the_user_looks() {
    let env = Env::new(&["ticket"]);
    env.configure(
        "trips",
        "[sync.items]\ncollection = \"ticket\"\n[sync.items.fields]\nkind = { value = \"train\" }\nname = \"no\"\nstarts_at = \"departs\"\n\
         ends_at = \"arrives.at\"\nprice = { path = \"fare\", currency_path = \"cur\" }\ncoach = \"coach\"\ncancelled = \"void\"\n",
    );
    env.answer(json!([
        { "no": "G7", "departs": "2026-11-02T07:00:00+08:00", "fare": 662.5, "cur": "CNY", "void": false },
        { "no": "G8", "departs": "tomorrow", "fare": "1,2 EUR", "cur": "EUR", "void": "maybe" },
        { "departs": "2026-11-03 09:15", "fare": 10.005, "cur": "USD" },
    ]));
    let app = env.open();
    let report = sync(&app, "trips", "2026-11-04T00:00:00Z");
    let out = outputs(&report, "collections.records");
    let recipe = json!({
        "recipe": "trips", "collection": "ticket", "records_read": 3,
        "problems": ["'ticket' has no field 'coach'", "ends_at: none of the 3 records has anything at 'arrives.at'", "coach: none of the 3 records has anything at 'coach'"],
    });
    assert_eq!((&out["records"], &out["records_with_problems"]), (&json!(3), &json!(2)));
    assert_eq!(out["recipes"], json!([recipe]));
    assert_eq!(collections::overview(app.conn(), &app.dictionary()).unwrap()["recipes"], json!([recipe]));

    let rows = sql(&app, "SELECT name, starts_at, starts_at_utc, price_text, price_currency, cancelled, record_problems FROM v_c_ticket ORDER BY starts_at");
    let problems = |i: usize| serde_json::from_str::<Value>(rows[i][6].as_str().unwrap()).unwrap();
    assert_eq!(rows[0].as_array().unwrap()[..6], [json!("G8"), json!(null), json!(null), json!(null), json!(null), json!(null)]);
    assert_eq!(
        problems(0),
        json!([
            { "field": "starts_at", "problem": "'tomorrow' is not a date and time (2026-11-02T18:30:00+08:00, 2026-11-02 18:30, or the date alone)" },
            { "field": "price", "problem": "'1,2 EUR' is not an amount (write {\"amount\": \"12.50\", \"currency\": \"CNY\"})" },
            { "field": "cancelled", "problem": "'maybe' is not true or false" },
            { "field": "starts_at", "problem": "part of the key, but it has no value, so a later response adds this record again" },
        ])
    );
    assert_eq!(rows[1].as_array().unwrap()[..6], [json!("G7"), json!("2026-11-02 07:00:00"), json!("2026-11-01T23:00:00Z"), json!("662.50"), json!("CNY"), json!(0)]);
    assert_eq!(problems(1), json!([]));
    // Without an offset the recipe's own applies. The record is kept under
    // its collection's name, since its title is what is missing.
    assert_eq!(rows[2].as_array().unwrap()[..3], [json!(null), json!("2026-11-03 09:15:00"), json!("2026-11-03T01:15:00Z")]);
    assert_eq!(
        problems(2),
        json!([
            { "field": "name", "problem": "required, but it has no value" },
            { "field": "price", "problem": "'10.005' has more decimals than USD has (2)" },
            { "field": "name", "problem": "part of the key, but it has no value, so a later response adds this record again" },
        ])
    );
    assert_eq!(sql(&app, "SELECT title FROM v_records WHERE local_date = '2026-11-03'"), json!([["Ticket"]]));
    // The whole record is still in the item.
    assert_eq!(sql(&app, "SELECT count(*) FROM v_items WHERE json_extract(data, '$.record.fare') = '1,2 EUR'"), json!([[1]]));

    // A recipe whose collection no pack defines fills nothing, and says so.
    std::fs::remove_file(env.home.schema_dir().join("ticket.toml")).unwrap();
    let out = outputs(&app.process(false).unwrap(), "collections.records");
    assert_eq!((&out["records"], &out["recipes"][0]["problems"]), (&json!(0), &json!(["no schema pack defines the collection 'ticket', so nothing is kept in it"])));
}

/// A changed mapping is read from the items already there: no import, no
/// response is parsed again.
#[test]
fn changing_a_mapping_re_reads_records_and_nothing_else() {
    let env = Env::new(&["book"]);
    env.configure("shelf", BOOK_ITEMS);
    env.answer(first_books());
    let app = env.open();
    sync(&app, "shelf", "2026-11-01T00:00:00Z");
    drop(app);
    env.configure("shelf", &BOOK_ITEMS.replace("owned = { value = true }", "owned = { value = false }\nnote = \"shelf\""));
    let app = env.open();
    let report = app.process(false).unwrap();
    assert!(report.runs.iter().all(|r| r.raw_id.is_none()), "{:?}", report.runs);
    assert_eq!(sql(&app, "SELECT note, owned FROM v_c_book ORDER BY title"), json!([["want", 0], ["Read", 0], ["reading", 0]]));
    assert!(app.process(false).unwrap().runs.is_empty());
    let version = &report.runs.iter().find(|r| r.processor == "collections.records").unwrap().version;
    assert!(version.starts_with("1.0.0+formats.") && version.contains(".recipes."), "{version}");
}

/// Filing an item makes it a record at once; filing it again replaces the
/// record. Both decisions stay in the vault.
#[test]
fn filing_an_item_and_filing_it_again() {
    let env = Env::new(&["receipt", "ticket"]);
    let app = env.open();
    let item = note(&app, "scan.md", "Harbour Cafe 2026-11-02 18:30 total 128.50");
    let raw: String = app.conn().query_row("SELECT raw_id FROM items WHERE id = ?1", [&item], |r| r.get(0)).unwrap();
    assert_eq!(collections::record_of(app.conn(), &item).unwrap(), None);

    let record = collections::file_item(
        &app,
        &item,
        "receipt",
        &values(json!({ "merchant": "Harbour Cafe", "paid_at": "2026-11-02T18:30:00+08:00", "total": { "amount": "128.5", "currency": "CNY" }, "items": "2 coffee\n1 cake" })),
        "test",
    )
    .unwrap();
    let id = record["id"].as_str().unwrap().to_string();
    let filing = record["filing_raw_id"].as_str().unwrap().to_string();
    assert_eq!(
        record,
        json!({
            "id": id, "collection": "receipt", "category": "finance", "title": "Harbour Cafe",
            "start_ts": "2026-11-02T10:30:00Z", "local_time": "2026-11-02 18:30:00", "local_date": "2026-11-02",
            "fields": {
                "merchant": "Harbour Cafe", "paid_at": "2026-11-02T18:30:00+08:00",
                "total": { "amount": "128.50", "currency": "CNY" }, "items": "2 coffee\n1 cake",
            },
            "problems": [], "origin": "filed", "recipe": null, "actor": "test", "sources": 1,
            "item_id": item, "raw_id": raw, "filing_raw_id": filing,
            "citations": [{ "record_id": id, "source": "records", "raw_id": raw }],
        })
    );
    let kind: String = app.conn().query_row("SELECT kind FROM raw_objects WHERE id = ?1", [&filing], |r| r.get(0)).unwrap();
    assert_eq!(kind, collections::KIND_ITEM_FILING);
    assert_eq!(
        sql(&app, "SELECT merchant, paid_at, paid_at_utc, total, total_minor, total_text, total_currency, items, tax_minor, item_id = '' FROM v_c_receipt"),
        json!([["Harbour Cafe", "2026-11-02 18:30:00", "2026-11-02T10:30:00Z", 128.5, 12850, "128.50", "CNY", "2 coffee\n1 cake", null, 0]])
    );

    // Again, corrected: one record, the later values, both decisions kept.
    let again = collections::file_item(
        &app,
        &item,
        "receipt",
        &values(json!({ "merchant": "Harbour Café", "paid_at": "2026-11-02 18:30", "total": "1280.50", "refunded": true })),
        "test",
    )
    .unwrap();
    assert_eq!(
        (&again["title"], &again["start_ts"], &again["local_time"], &again["fields"]),
        (
            &json!("Harbour Café"),
            &json!(null),
            &json!("2026-11-02 18:30:00"),
            &json!({ "merchant": "Harbour Café", "paid_at": "2026-11-02 18:30:00", "total": { "amount": "1280.50", "currency": "CNY" }, "refunded": true })
        )
    );
    assert_eq!(sql(&app, "SELECT merchant, total_minor, refunded, items FROM v_c_receipt"), json!([["Harbour Café", 128050, 1, null]]));
    assert_eq!(app.conn().query_row("SELECT count(*) FROM raw_objects WHERE kind = 'item_filing'", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    // As another kind: it leaves the first collection.
    collections::file_item(&app, &item, "ticket", &values(json!({ "kind": "Event", "name": "Harbour Night", "starts_at": "2026-11-02" })), "test").unwrap();
    assert_eq!(sql(&app, "SELECT (SELECT count(*) FROM v_c_receipt), kind, name, starts_at, starts_at_utc FROM v_c_ticket"), json!([[0, "event", "Harbour Night", "2026-11-02", null]]));

    // A second item with the same key is the same record, not a second one.
    let other = note(&app, "mail.md", "Your ticket for Harbour Night");
    let twin = collections::file_item(&app, &other, "ticket", &values(json!({ "kind": "event", "name": "Harbour Night", "starts_at": "2026-11-02", "seat": "B12" })), "test").unwrap();
    assert_eq!((&twin["sources"], &twin["item_id"], &twin["fields"]["seat"]), (&json!(2), &json!(other), &json!("B12")));
    assert_eq!(collections::record_of(app.conn(), &item).unwrap().unwrap()["id"], twin["id"]);

    let before = snapshot(&app);
    drop(app);
    env.delete_index();
    let app = env.open();
    no_errors(&app.process(false).unwrap());
    assert_eq!(snapshot(&app), before);

    // Rejecting the item takes its record away with it.
    review::review(&app, &other, Review::Reject { annotation: None }).unwrap();
    assert_eq!(sql(&app, "SELECT item_id, seat FROM v_c_ticket"), json!([[item, null]]));
    review::review(&app, &item, Review::Reject { annotation: None }).unwrap();
    assert_eq!(sql(&app, "SELECT count(*) FROM v_records"), json!([[0]]));
}

#[test]
fn a_filing_that_does_not_fit_is_refused_and_stores_nothing() {
    let env = Env::new(&["receipt"]);
    let app = env.open();
    let item = note(&app, "scan.md", "a receipt");
    let objects = |app: &App| app.conn().query_row("SELECT count(*) FROM raw_objects", [], |r| r.get::<_, i64>(0)).unwrap();
    let before = objects(&app);
    let file = |item: &str, collection: &str, v: Value, actor: &str| {
        let err = collections::file_item(&app, item, collection, &values(v), actor).unwrap_err();
        let kind = match user_error(&err) {
            Some(UserError::Invalid(_)) => "invalid",
            Some(UserError::NotFound(_)) => "not found",
            other => panic!("{other:?}: {err:#}"),
        };
        (kind, err.to_string())
    };
    let good = || json!({ "merchant": "Harbour Cafe", "total": "12.50 CNY" });
    // Every problem at once, so they can be corrected in one go.
    assert_eq!(
        file(&item, "receipt", json!({ "total": "12.345", "refunded": "perhaps", "shop": "x" }), "test"),
        (
            "invalid",
            "the values do not fit 'receipt': there is no field 'shop' (the fields are merchant, paid_at, total, tax, items, payment_method, order_number, refunded); \
             merchant is required; total: '12.345' has more decimals than CNY has (2); refunded: 'perhaps' is not true or false"
                .to_string()
        )
    );
    assert_eq!(file(&item, "recipe", good(), "test"), ("not found", "no data format named 'recipe' (there are: receipt)".into()));
    assert_eq!(file("item_nope", "receipt", good(), "test"), ("not found", "no item 'item_nope'".into()));
    assert_eq!(file(&item, "receipt", good(), "two\nlines").0, "invalid");
    assert!(file(&item, "receipt", json!({ "merchant": "x".repeat(300_000), "total": "1" }), "test").1.contains("larger than 256 KiB"));
    assert_eq!(objects(&app), before);
    assert_eq!(sql(&app, "SELECT count(*) FROM v_records"), json!([[0]]));
}

/// A filing says what the user decided; a source that later sends the same
/// record again, as a new item, does not undo it.
#[test]
fn a_filing_outlives_the_response_it_was_made_on() {
    let env = Env::new(&["receipt"]);
    env.configure("mail", "[sync.items]\nsubtype = \"mail\"\nkey_field = \"id\"\ntitle_field = \"subject\"\n");
    env.answer(json!([{ "id": "m1", "subject": "Your order" }, { "id": "m2", "subject": "Newsletter" }]));
    let app = env.open();
    sync(&app, "mail", "2026-11-01T00:00:00Z");
    let item = |app: &App| sql(app, "SELECT id FROM v_items WHERE title LIKE 'Your order%'")[0][0].as_str().unwrap().to_string();
    let first = item(&app);
    collections::file_item(&app, &first, "receipt", &values(json!({ "merchant": "Tern Books", "total": "88 CNY" })), "test").unwrap();

    env.answer(json!([{ "id": "m1", "subject": "Your order has shipped" }]));
    sync(&app, "mail", "2026-11-08T00:00:00Z");
    let second = item(&app);
    assert_ne!(first, second);
    let record = collections::record_of(app.conn(), &second).unwrap().unwrap();
    assert_eq!((&record["title"], &record["origin"], &record["item_id"]), (&json!("Tern Books"), &json!("filed"), &json!(second)));
    assert_eq!(sql(&app, "SELECT merchant, total_minor FROM v_c_receipt"), json!([["Tern Books", 8800]]));
}

/// The user's filing stands before what a recipe says about the same record.
#[test]
fn a_filed_record_stands_before_a_synced_one() {
    let env = Env::new(&["book"]);
    env.configure("shelf", BOOK_ITEMS);
    env.answer(first_books());
    let app = env.open();
    sync(&app, "shelf", "2026-11-01T00:00:00Z");
    let item = sql(&app, "SELECT item_id FROM v_c_book WHERE title = 'The Paper Harbour'")[0][0].as_str().unwrap().to_string();
    let record = collections::file_item(
        &app,
        &item,
        "book",
        &values(json!({ "title": "The Paper Harbour", "author": "Lin Xi, Zhou Ye", "status": "read", "finished_on": "2026-10-29" })),
        "test",
    )
    .unwrap();
    assert_eq!((&record["origin"], &record["local_date"], &record["sources"]), (&json!("filed"), &json!("2026-10-29"), &json!(1)));
    env.answer(later_books());
    sync(&app, "shelf", "2026-11-08T00:00:00Z");
    let row = sql(&app, "SELECT r.origin, r.sources, b.finished_on, b.pages FROM v_records r JOIN v_c_book b ON b.record_id = r.id WHERE r.title = 'The Paper Harbour'");
    assert_eq!(row, json!([["filed", 2, "2026-10-29", null]]));
}

/// Dated records are on the timeline once, and every record is found by
/// title, by the collection's names and by the text in it, with a citation.
#[test]
fn records_join_the_timeline_and_search() {
    let env = Env::new(&["book"]);
    env.configure("shelf", &BOOK_ITEMS.replace("records = ", "time_field = \"finished\"\nrecords = "));
    env.answer(first_books());
    let app = env.open();
    sync(&app, "shelf", "2026-11-01T00:00:00Z");
    let q = app.query();
    let timeline = |types: &[&str]| {
        let types = types.iter().map(|t| t.to_string()).collect();
        q.timeline(&TimelineQuery { from: Some("2026-10-01".into()), to: Some("2026-11-30".into()), types, ..Default::default() }).unwrap()
    };
    let all = timeline(&[]);
    assert_eq!(all["count"], 1, "the book that is finished, and not its item as well: {all}");
    let entry = &all["items"][0];
    let (id, raw): (String, String) = app.conn().query_row("SELECT id, raw_id FROM records WHERE title = 'The Paper Harbour'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(
        (&entry["kind"], &entry["type"], &entry["category"], &entry["title"], &entry["start"], &entry["local_date"]),
        (&json!("record"), &json!("book"), &json!("culture"), &json!("The Paper Harbour"), &json!("2026-10-28T12:00:00Z"), &json!("2026-10-28"))
    );
    assert_eq!((&entry["data"]["fields"]["pages"], &entry["data"]["collection"]), (&json!(312), &json!("book")));
    assert_eq!(entry["citations"], json!([{ "record_id": id, "source": "records", "raw_id": raw }]));
    assert_eq!((&timeline(&["book"])["count"], &timeline(&["culture"])["count"], &timeline(&["travel"])["count"]), (&json!(1), &json!(1), &json!(0)));

    let search = |query: &str| {
        q.search(&SearchQuery { query: query.into(), kinds: vec!["record".into()], from: Some("2026-01-01".into()), to: Some("2026-12-31".into()), ..Default::default() }).unwrap()
    };
    for query in ["paper harbour", "zhou ye", "9780000000019"] {
        let hits = search(query);
        assert_eq!((&hits["count"], &hits["results"][0]["id"]), (&json!(1), &json!(id)), "{query}: {hits}");
        assert_eq!(hits["results"][0]["citations"], json!([{ "record_id": id, "source": "records", "raw_id": raw }]));
        // What a source wrote is marked as data.
        assert!(hits["results"][0]["snippet"]["notice"].is_string(), "{hits}");
    }
    assert_eq!(search("沈予")["results"][0]["title"], "远山来信");
    assert_eq!((&search("book")["count"], &search("书")["count"]), (&json!(3), &json!(3)));
}

const TEA: &str = "name = \"tea\"\nversion = \"1\"\n[[collection]]\nid = \"tea\"\ndisplay = \"Tea\"\ncategory = \"nutrition\"\ntime = \"on_day\"\ntitle = \"name\"\n\
    [[collection.field]]\nid = \"name\"\ntype = \"text\"\ndisplay = \"Name\"\nrequired = true\n\
    [[collection.field]]\nid = \"grams\"\ntype = \"integer\"\ndisplay = \"Grams\"\n\
    [[collection.field]]\nid = \"on_day\"\ntype = \"date\"\ndisplay = \"Day\"\n";

/// Views and records follow the packs, also in a home that stays open, as a
/// server's does.
#[test]
fn adding_changing_and_removing_a_pack_in_an_open_home() {
    let env = Env::new(&[]);
    let app = env.open();
    let item = note(&app, "tea.md", "Dragon Well, 5.5 g");
    let filed = values(json!({ "name": "Dragon Well", "grams": 5, "on_day": "2026-11-02" }));
    let e = collections::file_item(&app, &item, "tea", &filed, "test").unwrap_err();
    assert!(e.to_string().starts_with("no data format named 'tea': no schema pack in this home defines one"), "{e}");
    assert!(app.query().run_sql("SELECT * FROM v_c_tea").is_err());
    assert!(app.query().schema_doc().unwrap().contains("No schema pack in this home defines one."));

    // Added: usable at once, without opening the home again.
    env.pack("tea.toml", TEA);
    collections::file_item(&app, &item, "tea", &filed, "test").unwrap();
    assert_eq!(sql(&app, "SELECT name, grams, on_day, local_date FROM v_c_tea"), json!([["Dragon Well", 5, "2026-11-02", "2026-11-02"]]));
    // Opening and refreshing again leaves the schema alone.
    let version = |app: &App| app.conn().query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0)).unwrap();
    let before = version(&app);
    app.dictionary().seed(app.conn()).unwrap();
    drop(env.open());
    assert_eq!(version(&app), before);

    // Changed: a renamed and a retyped field. The filing is read again in
    // the new format; what no longer has a place is named, not lost.
    env.pack("tea.toml", &TEA.replace("id = \"grams\"\ntype = \"integer\"", "id = \"weight\"\ntype = \"number\"").replace("id = \"name\"\ntype = \"text\"", "id = \"name\"\ntype = \"text\"\nchoices = [\"dragon well\"]"));
    let report = app.process(false).unwrap();
    no_errors(&report);
    assert!(report.runs.iter().all(|r| r.raw_id.is_none()), "stages only: {:?}", report.runs);
    assert_eq!(
        sql(&app, "SELECT name, weight, on_day, record_problems FROM v_c_tea"),
        json!([["dragon well", null, "2026-11-02", r#"[{"field":"grams","problem":"filed with a value, but the format no longer has this field"}]"#]])
    );
    assert!(app.query().run_sql("SELECT grams FROM v_c_tea").is_err());

    // A pack that does not load changes nothing.
    env.pack("broken.toml", &TEA.replace("name = \"tea\"", "name = \"other\""));
    let e = app.process(false).unwrap_err().to_string();
    assert!(e.contains("broken.toml") || e.contains("tea.toml"), "{e}");
    assert!(e.contains("the collection 'tea' is already defined by pack '"), "{e}");
    assert_eq!(sql(&app, "SELECT count(*) FROM v_c_tea"), json!([[1]]));
    std::fs::remove_file(env.home.schema_dir().join("broken.toml")).unwrap();

    // Removed: the view and the records go, the decision stays and waits.
    std::fs::remove_file(env.home.schema_dir().join("tea.toml")).unwrap();
    let out = outputs(&app.process(false).unwrap(), "collections.records");
    assert_eq!((&out["records"], &out["filings_waiting"]), (&json!(0), &json!(1)));
    assert!(app.query().run_sql("SELECT * FROM v_c_tea").is_err());
    let left: i64 = app.conn().query_row("SELECT count(*) FROM sqlite_master WHERE name LIKE 'v\\_c\\_%' ESCAPE '\\'", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);

    // Back again, in another file: the record is back too.
    env.pack("drinks.toml", TEA);
    no_errors(&app.process(false).unwrap());
    assert_eq!(sql(&app, "SELECT name, grams FROM v_c_tea"), json!([["Dragon Well", 5]]));
    // The same definition from another pack is the same format.
    env.pack("drinks.toml", &TEA.replace("name = \"tea\"", "name = \"drinks\"").replace("version = \"1\"", "version = \"2\""));
    assert!(app.process(false).unwrap().runs.is_empty());
}

#[test]
fn the_schema_document_lists_collections_and_their_fields() {
    let env = Env::new(&["ticket"]);
    env.pack("tea.toml", &TEA.replace("display = \"Grams\"", "display = \"Grams | <b>\"\ndescription = \"Dry leaf.\""));
    let app = env.open();
    let doc = app.query().schema_doc().unwrap();
    assert!(doc.contains("\n## v_records\n") && doc.contains("\n## Collections\n"), "{doc}");
    assert!(!doc.contains("## v_c_") && !doc.contains("json_extract(r.cells"), "the generated SQL says less than the field table");
    assert!(doc.contains("### ticket (`v_c_ticket`)\n\nTicket / 票. A seat on a train or a flight"), "{doc}");
    assert!(doc.contains("Category `travel`. Called by `name`. Dated by `starts_at`. Two records with the same `kind`, `name`, `starts_at` are one."), "{doc}");
    for row in [
        "| kind | text | yes | Kind | 类型 | `kind` | One of: train, flight, event. |\n",
        "| starts_at | datetime | yes | Departs or starts | 出发或开始时间 | `starts_at`, `starts_at_utc` |  |\n",
        "| price | money |  | Price | 票价 | `price`, `price_minor`, `price_text`, `price_currency` | CNY unless another currency is given. |\n",
        "| grams | integer |  | Grams / <b> |  | `grams` | Dry leaf. |\n",
    ] {
        assert!(doc.contains(row), "{row}\n{doc}");
    }
}

#[test]
fn categories_a_pack_may_name_are_the_ones_in_the_index() {
    let app = Env::new(&[]).open();
    let mut known: Vec<String> =
        app.conn().prepare("SELECT id FROM categories").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    known.sort();
    let mut allowed: Vec<&str> = CATEGORIES.to_vec();
    allowed.sort();
    assert_eq!(known, allowed);
}

/// The documented examples work: the recipe fits the preset it names, and
/// the README's pack loads.
#[test]
fn the_examples_in_the_docs_fit_together() {
    let doc = |path: &str| std::fs::read_to_string(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let block = |text: &str, with: &str| text.split("```toml\n").skip(1).filter_map(|b| b.split("```").next()).find(|b| b.contains(with)).unwrap().to_string();
    let env = Env::new(&["book"]);
    env.pack("tea.toml", &block(&doc("README.md"), "[[collection]]"));
    let base = std::fs::read_to_string(env.home.config_path()).unwrap();
    let recipe = block(&doc("docs/sync.md"), "collection = \"book\"");
    std::fs::write(env.home.config_path(), format!("{base}\n{}", recipe.replace("/path/to/reading-list.json", &env.output().display().to_string()))).unwrap();
    env.answer(json!({ "books": [{ "name": "Salt Maps", "authors": ["A. Brandt"], "finished_at": "2026-11-06T18:30:00Z", "my": { "stars": 4 }, "paid": { "cents": 1999, "currency": "EUR" } }] }));
    let app = env.open();
    collections::check_recipe(&app.dictionary(), &app.config().sync[0].def.items).unwrap();
    sync(&app, "reading-list", "2026-11-08T00:00:00Z");
    assert_eq!(
        sql(&app, "SELECT title, author, finished_on, rating, owned, price_text, price_currency, record_problems FROM v_c_book"),
        json!([["Salt Maps", "A. Brandt", "2026-11-07", 4.0, 1, "19.99", "EUR", "[]"]])
    );
    assert_eq!(sql(&app, "SELECT name, price_minor FROM v_c_tea"), json!([]));
}

/// The mapping in a recipe: what the config refuses, what only the packs
/// can tell, and that it survives being written back.
#[test]
fn a_recipes_mapping_is_checked() {
    let env = Env::new(&["ticket"]);
    let app = env.open();
    let load = |items: &str| {
        env.configure("trips", items);
        Config::load(&env.home)
    };
    let refused = |items: &str| format!("{:#}", load(items).err().unwrap_or_else(|| panic!("accepted: {items}")));
    let fields = |f: &str| format!("[sync.items]\ncollection = \"ticket\"\n[sync.items.fields]\n{f}\n");
    for (items, message) in [
        ("[sync.items]\n[sync.items.fields]\nname = \"no\"\n".to_string(), "items.fields needs items.collection"),
        ("[sync.items]\ncollection = \"ticket\"\n".to_string(), "items.collection needs a [sync.items.fields] table"),
        ("[sync.items]\ncollection = \"v_c_x; --\"\n[sync.items.fields]\nname = \"no\"\n".to_string(), "items.collection 'v_c_x; --' must be 1 to 40"),
        (fields("Name = \"no\""), "items.fields 'Name' must be 1 to 40"),
        (fields("name = \"a..b\""), "items.fields.name \"a..b\" is not a dot-separated path"),
        (fields("name = 5"), "a path such as \"price.value\", or a table with `path` or `value`"),
        (fields("name = { pth = \"no\" }"), "unknown field `pth`"),
        (fields("name = { value = [1] }"), "expected text, a number, true or false"),
        (fields("name = {}"), "items.fields.name needs exactly one of path and value"),
        (fields("name = { path = \"a\", value = \"b\" }"), "items.fields.name needs exactly one of path and value"),
        (fields("price = { path = \"a\", currency = \"CNY\", currency_path = \"b\" }"), "items.fields.price has both currency and currency_path"),
        (fields("price = { path = \"a\", currency = \"yuan\" }"), "items.fields.price: currency \"yuan\" must be a three-letter code"),
    ] {
        let e = refused(&items);
        assert!(e.contains(message), "{items}\n{e}");
    }

    let check = |items: &str| collections::check_recipe(&app.dictionary(), &load(items).unwrap().sync[0].def.items);
    check(&fields("kind = { value = \"train\" }\nname = \"no\"\nstarts_at = \"at\"")).unwrap();
    check("").unwrap();
    let e = check(&fields("kind = { value = \"boat\" }\nname = { path = \"no\", currency = \"CNY\" }\ncoach = \"c\"")).unwrap_err().to_string();
    assert_eq!(
        e,
        "the recipe does not fit 'ticket': 'ticket' has no field 'coach'; kind: 'boat' is not one of train, flight, event; \
         name is not a money field, so it takes no currency or minor_units; the required field starts_at is not mapped; \
         nothing identifies a record across responses, so each response adds its records again: map the collection's key fields or set key_field"
    );
    let e = check(&fields("x = \"y\"").replace("\"ticket\"", "\"voucher\"")).unwrap_err();
    assert!(matches!(user_error(&e), Some(UserError::NotFound(_))), "{e:#}");

    let config = load(&fields("kind = { value = \"train\" }\nname = \"no\"\nstarts_at = \"at\"\nprice = { path = \"fare.fen\", currency = \"rmb\", minor_units = true }")).unwrap();
    config.save(&env.home).unwrap();
    assert_eq!(Config::load(&env.home).unwrap().sync, config.sync);
}
