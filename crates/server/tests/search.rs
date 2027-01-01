//! `search_records`: the kinds it offers are the kinds the index holds.

use std::path::{Path, PathBuf};

use mirrorself_core::config::{Config, Home};
use mirrorself_core::{collections, App};
use mirrorself_server::tools;
use serde_json::{json, Value};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

#[test]
fn search_kinds_are_what_the_index_holds() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let mut config = Config::load(&home).unwrap();
    config.ocr.provider = Some(format!("recorded:{}", fixtures().join("reports").display()));
    config.save(&home).unwrap();
    std::fs::create_dir_all(home.schema_dir()).unwrap();
    std::fs::copy(fixtures().join("../examples/schema/receipt.toml"), home.schema_dir().join("receipt.toml")).unwrap();
    let app = App::open(home).unwrap();
    // A bill, a report and a screenshot of something else, as uploads.
    for path in [
        "alipay/alipay_record_20261020_101500.csv",
        "reports/acceptance/zh-app-2025.screenshot-p1.jpg",
        "reports/other/zh-takeaway-2026.screenshot-p1.jpg",
    ] {
        let name = path.rsplit('/').next().map(str::to_string);
        app.import_auto(name, &std::fs::read(fixtures().join(path)).unwrap(), false).unwrap();
    }
    assert!(app.process(false).unwrap().errors().next().is_none());
    // The screenshot, kept as a record as well.
    let item: String =
        app.conn().query_row("SELECT id FROM v_items WHERE text LIKE '%宫保鸡丁%'", [], |r| r.get(0)).unwrap();
    let values = json!({ "merchant": "Example Diner", "total": "60.50" });
    collections::file_item(&app, &item, "receipt", values.as_object().unwrap(), "user:test").unwrap();

    let mut held: Vec<String> = app
        .conn()
        .prepare("SELECT DISTINCT kind FROM search_fts ORDER BY kind")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let schema = (tools::find("search_records").unwrap().input_schema)();
    let mut offered: Vec<String> = serde_json::from_value(schema["properties"]["kinds"]["items"]["enum"].clone()).unwrap();
    offered.sort();
    held.sort();
    assert_eq!(offered, held);

    // Each narrows the search to its own rows.
    let found = |query: &str, kinds: Value| -> Vec<(String, String)> {
        let r = tools::call(&app, "test", "test", "search_records", &json!({ "query": query, "kinds": kinds })).unwrap();
        let text = |v: &Value| v.as_str().unwrap().to_string();
        r["results"].as_array().unwrap().iter().map(|h| (text(&h["kind"]), text(&h["citations"][0]["source"]))).collect()
    };
    let one = |kind: &str, source: &str| vec![(kind.to_string(), source.to_string())];
    assert_eq!(found("宫保鸡丁", json!(["item"])), one("item", "items"));
    assert_eq!(found("宫保鸡丁", json!(["document", "event", "record"])), []);
    assert_eq!(found("Diner", json!(["record"])), one("record", "records"));
    assert_eq!(found("尿素", json!(["document"])), one("document", "documents"));
    assert_eq!(found("尿素", json!(["item"])), []);
    // 尿素 and 尿素氮.
    assert_eq!(found("尿素", json!(["analyte"])), [one("analyte", "codes"), one("analyte", "codes")].concat());
}
