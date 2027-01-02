//! The pieces together (docs/extension-plan.md, "Integration"): a screenshot
//! is found by its text, an agent proposes the format it belongs in and files
//! it there, then a source that fills the same format, and a rebuild leaves
//! every row as it was. Everything is synthetic.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let env = Self { dir: tempfile::tempdir().unwrap() };
        env.text(&["init"]);
        let config = env.home().join("mirrorself.toml");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(config, format!("{text}\n[ocr]\nprovider = \"recorded:{REPO}/fixtures/reports\"\n")).unwrap();
        env
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn run(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mirrorself"))
            .env("MIRRORSELF_HOME", self.home())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let out = self.run(args, "");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// A tool call as an agent with a shell makes it: the result, or what it
    /// reads when it is refused.
    fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let out = self.run(&["agent", "call", tool, "--client", "codex", "-"], &arguments.to_string());
        if out.status.success() {
            return Ok(serde_json::from_slice(&out.stdout).unwrap());
        }
        Err(String::from_utf8(out.stderr).unwrap())
    }

    fn get(&self, tool: &str, arguments: Value) -> Value {
        self.call(tool, arguments).unwrap_or_else(|e| panic!("{tool}: {e}"))
    }

    fn sql(&self, sql: &str) -> Value {
        self.get("run_sql", json!({ "sql": sql }))["rows"].clone()
    }

    /// Proposes as the agent and approves as the user; returns what the user
    /// was shown.
    fn teach(&self, tool: &str, arguments: Value) -> String {
        let id = self.get(tool, arguments)["id"].as_str().unwrap().to_string();
        let shown = self.text(&["proposals", "show", &id]);
        let code = shown.split("--code ").nth(1).expect("it can be approved").split_whitespace().next().unwrap();
        self.text(&["proposals", "approve", &id, "--code", code]);
        shown
    }
}

#[test]
fn a_screenshot_and_a_source_end_up_in_a_format_the_agent_proposed() {
    let env = Env::new();
    env.text(&["import", "auto", &format!("{REPO}/fixtures/reports/other/zh-takeaway-2026.screenshot-p1.jpg")]);

    // Found by its text, and waiting for someone to say what it is.
    let hits = env.get("search_records", json!({ "query": "宫保鸡丁" }));
    assert_eq!((&hits["count"], &hits["results"][0]["kind"]), (&json!(1), &json!("item")));
    let waiting = env.get("query_items", json!({ "status": "needs_review", "include_text": true }));
    let item = waiting["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(hits["results"][0]["citations"][0]["record_id"], json!(item));

    let values = |total: &str| json!({ "merchant": "青柠小馆（测试路店）", "paid_at": "2026-05-17 12:05", "total": total });
    let filing = |total: &str| json!({ "item_id": item, "collection": "receipt", "values": values(total), "reason": "It shows an order" });
    let refused = env.call("propose_filing", filing("61.50")).unwrap_err();
    assert!(refused.contains("no data format named 'receipt'"), "{refused}");

    // The format first, then the screenshot in it.
    let pack = std::fs::read_to_string(format!("{REPO}/examples/schema/receipt.toml")).unwrap();
    let shown = env.teach("propose_format", json!({ "pack": pack, "reason": "You keep receipts" }));
    assert!(shown.contains("  records      a kind of record named \"receipt\"\n"), "{shown}");
    let shown = env.teach("propose_filing", filing("60.50"));
    assert!(shown.contains("and keep it as a record in the format \"receipt\":\n") && !shown.contains("REPLACES"), "{shown}");
    let receipts = "SELECT merchant, paid_at, total_minor, total_currency FROM v_c_receipt ORDER BY paid_at";
    assert_eq!(env.sql(receipts), json!([["青柠小馆（测试路店）", "2026-05-17 12:05:00", 6050, "CNY"]]));
    // Filed is classified: it waits for nobody, and keeps its text.
    assert_eq!(env.get("query_items", json!({ "status": "needs_review" }))["count"], 0);
    assert_eq!(env.sql("SELECT status, text_source FROM v_items"), json!([["confirmed", "ocr"]]));
    assert_eq!(env.get("search_records", json!({ "query": "青柠小馆", "kinds": ["record"] }))["count"], 1);

    // A correction says what it replaces, and replaces it.
    let shown = env.teach("propose_filing", filing("61.50"));
    let (after, before) = shown.split_once("That REPLACES the record it has now, in the format \"receipt\":\n").expect(&shown);
    assert!(after.contains("61.50") && !after.contains("60.50") && before.contains("60.5"), "{shown}");
    assert_eq!(env.sql(receipts), json!([["青柠小馆（测试路店）", "2026-05-17 12:05:00", 6150, "CNY"]]));

    // A source for the same format. A mapping that does not fit is refused.
    let answer = env.dir.path().join("orders.json");
    std::fs::write(
        &answer,
        json!([
            { "no": "A1", "shop": "Example Books", "at": "2026-06-01T10:00:00+08:00", "cents": 1280 },
            { "no": "A2", "shop": "Sample Tea", "at": "2026-06-02T15:30:00+08:00", "cents": 900 },
        ])
        .to_string(),
    )
    .unwrap();
    let source = |fields: Value| {
        json!({
            "recipe": {
                "name": "shop-orders", "adapter": "cli", "source": "shop", "kind": "cli_response", "interval": "1d",
                "utc_offset": "+08:00", "cli": { "program": "/bin/cat", "args": [answer] },
                "items": { "key_field": "no", "title_field": "shop", "time_field": "at", "collection": "receipt", "fields": fields }
            },
            "reason": "You asked to keep your orders up to date"
        })
    };
    let refused = env.call("propose_source", source(json!({ "merchant": "shop", "price": "cents" }))).unwrap_err();
    assert!(refused.contains("'receipt' has no field 'price'") && refused.contains("the required field total is not mapped"), "{refused}");
    env.teach(
        "propose_source",
        source(json!({ "merchant": "shop", "paid_at": "at", "total": { "path": "cents", "currency": "CNY", "minor_units": true } })),
    );
    for _ in 0..2 {
        env.text(&["sync", "run", "shop-orders"]);
    }
    assert_eq!(
        env.sql(receipts),
        json!([
            ["青柠小馆（测试路店）", "2026-05-17 12:05:00", 6150, "CNY"],
            ["Example Books", "2026-06-01 10:00:00", 1280, "CNY"],
            ["Sample Tea", "2026-06-02 15:30:00", 900, "CNY"],
        ])
    );
    assert_eq!(
        env.get("get_overview", json!({}))["records"],
        json!([{ "collection": "receipt", "view": "v_c_receipt", "count": 3, "first_date": "2026-05-17", "last_date": "2026-06-02" }])
    );

    // Everything derived is the same after a rebuild, and without an index.
    let rows = || ["v_records", "v_items", "v_timeline", "v_proposals"].map(|v| env.sql(&format!("SELECT * FROM {v} ORDER BY id")));
    let before = rows();
    env.text(&["process", "--rebuild"]);
    assert_eq!(rows(), before);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(env.home().join(format!("index.db{ext}")));
    }
    env.text(&["process"]);
    assert_eq!(rows(), before);
}
