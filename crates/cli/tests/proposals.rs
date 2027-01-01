//! Proposals from an agent's call to the user's decision (docs/proposals.md):
//! the built binary for the command line, the server library for MCP. The
//! programs and files are synthetic.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use mirrorself_core::config::Home;
use mirrorself_core::App;
use mirrorself_server::mcp::{handle, Session};
use serde_json::{json, Value};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

const PACK: &str = "name = \"hormones\"\nversion = \"1.0.0\"\n\n[[analyte]]\ncode = \"2986-8\"\ndisplay = \"Testosterone\"\n\
                    aliases = [\"TESTO\"]\nunit = \"nmol/L\"\n";

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let env = Self { dir: tempfile::tempdir().unwrap() };
        assert!(env.run(&["init"], None).status.success());
        let config = env.home().join("mirrorself.toml");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(config, format!("{text}\n[ocr]\nprovider = \"none\"\n")).unwrap();
        env
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mirrorself"))
            .env("MIRRORSELF_HOME", self.home())
            .env_remove("MIRRORSELF_CLIENT")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.unwrap_or_default().as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    /// What a successful command prints.
    fn text(&self, args: &[&str]) -> String {
        let out = self.run(args, None);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.text(&[&["--json"], args].concat())).unwrap()
    }

    /// The exit code and message of a command that fails and prints nothing.
    fn fails(&self, args: &[&str]) -> (i32, String) {
        let out = self.run(args, None);
        assert!(out.stdout.is_empty(), "{args:?}");
        (out.status.code().unwrap(), String::from_utf8(out.stderr).unwrap())
    }

    /// A tool call as an agent with a shell makes it.
    fn call(&self, tool: &str, arguments: &Value) -> Result<Value, String> {
        let out = self.run(&["agent", "call", tool, "--client", "codex", "-"], Some(&arguments.to_string()));
        if out.status.success() {
            Ok(serde_json::from_slice(&out.stdout).unwrap())
        } else {
            let e = String::from_utf8(out.stderr).unwrap();
            Err(e.trim_end().strip_prefix("error: ").unwrap().to_string())
        }
    }

    fn propose(&self, tool: &str, arguments: Value) -> String {
        self.call(tool, &arguments).unwrap()["id"].as_str().unwrap().to_string()
    }

    fn code(&self, id: &str) -> String {
        self.json(&["proposals", "show", id])["code"].as_str().unwrap().to_string()
    }

    fn import_photo(&self) -> String {
        let photo = format!("{FIXTURES}/files/image_plain.png");
        self.json(&["import", "auto", &photo]);
        self.call("query_items", &json!({ "status": "needs_review" })).unwrap()["items"][0]["id"].as_str().unwrap().to_string()
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("program.log")
    }

    fn recipe(&self, name: &str) -> Value {
        json!({
            "name": name, "adapter": "cli", "source": "feishu", "kind": "cli_response", "interval": "1h",
            "cli": {
                "program": "sh",
                "args": [format!("{FIXTURES}/sync/fake_cli.sh"), "--start", "{{since}}"],
                "env": {
                    "FAKE_CLI_OUTPUT": format!("{FIXTURES}/sync/calendar.json"), "FAKE_CLI_LOG": self.log(),
                    "TEAM_TOKEN": "${secret:team-calendar}"
                }
            },
            "items": { "key_field": "id", "title_field": "summary" }
        })
    }
}

/// The same call over MCP, with the error text an agent would read.
fn mcp(home: &Path, tool: &str, arguments: &Value) -> Result<Value, String> {
    let app = App::open(Home::new(home)).unwrap();
    let mut session = Session::default();
    let mut rpc = |method: &str, params: Value| {
        handle(&app, &mut session, json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })).unwrap()
    };
    rpc("initialize", json!({
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "test" }
    }));
    let reply = rpc("tools/call", json!({ "name": tool, "arguments": arguments }));
    let result = &reply["result"];
    if result["isError"] == true {
        Err(result["content"][0]["text"].as_str().unwrap().to_string())
    } else {
        Ok(result["structuredContent"].clone())
    }
}

#[test]
fn mcp_and_the_command_line_propose_the_same_way() {
    let env = Env::new();
    let item = env.import_photo();
    let calls = [
        ("propose_filing", json!({ "item_id": item, "subtype": "receipt", "title": "Example Cafe", "reason": "It shows a total" })),
        ("propose_format", json!({ "pack": PACK, "reason": "No format covers hormones" })),
        ("propose_source", json!({ "recipe": env.recipe("team-calendar"), "reason": "You asked for the team calendar" })),
    ];
    for (tool, arguments) in &calls {
        let mut first = mcp(&env.home(), tool, arguments).unwrap();
        let second = env.call(tool, arguments).unwrap();
        // The same content is the same proposal, whoever sends it.
        assert_eq!((&first["created"], &second["created"]), (&json!(true), &json!(false)), "{tool}");
        first["created"] = json!(false);
        assert_eq!(first, second);
        assert!(!second.to_string().contains("--code"), "an agent gets no code");
    }
    let listed = mcp(&env.home(), "list_proposals", &json!({})).unwrap();
    assert_eq!(listed, env.call("list_proposals", &json!({})).unwrap());
    let of = |p: &Value, k: &str| p[k].as_str().unwrap().to_string();
    let rows: Vec<_> = listed["proposals"].as_array().unwrap().iter().map(|p| (of(p, "kind"), of(p, "agent"), of(p, "surface"))).collect();
    let by_mcp = |kind: &str| (kind.to_string(), "claude-code".to_string(), "mcp-stdio".to_string());
    assert_eq!(rows, [by_mcp("source"), by_mcp("format"), by_mcp("filing")]);

    let refusals = [
        ("propose_filing", json!({ "item_id": item, "subtype": "receipt" }), "propose_filing needs a 'reason'"),
        ("propose_filing", json!({ "item_id": item, "titel": "x", "reason": "r" }), "unknown field `titel`, expected one of `item_id`, `type`"),
        ("propose_filing", json!({ "item_id": item, "collection": "receipts", "values": {}, "reason": "r" }), "no data format named 'receipts'"),
        ("propose_format", json!({ "reason": "r" }), "propose_format needs 'pack'"),
        ("propose_format", json!({ "pack": "name = ", "reason": "r" }), "TOML parse error"),
        ("propose_source", json!({ "recipe": { "name": "x" }, "reason": "r" }), "recipe: missing field `adapter`"),
        ("propose_source", json!({ "recipe": env.recipe("x"), "code": "1", "reason": "r" }), "unknown field `code`, expected `recipe` and `reason`"),
        ("list_proposals", json!({ "id": "prop_00" }), "no proposal 'prop_00'"),
    ];
    for (tool, arguments, message) in &refusals {
        let (over_mcp, over_cli) = (mcp(&env.home(), tool, arguments).unwrap_err(), env.call(tool, arguments).unwrap_err());
        assert!(over_cli.contains(message), "expected «{message}» in «{over_cli}»");
        assert_eq!(over_mcp, over_cli);
    }

    // Both leave the same audit rows, under their own names.
    let audit = env.json(&["audit"]);
    let rows = |actor: &str, client: &str| -> Vec<(String, String, String)> {
        let mut rows: Vec<_> = audit["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["actor"] == actor && e["action"] != "query_items")
            .map(|e| {
                assert_eq!(e["client_id"], client);
                (of(e, "action"), of(e, "scope"), of(e, "outcome"))
            })
            .collect();
        rows.sort();
        rows
    };
    let by_mcp = rows("mcp-stdio", "claude-code");
    assert_eq!(by_mcp, rows("cli-agent", "codex"));
    assert_eq!(by_mcp.len(), calls.len() + 1 + refusals.len());
    for (tool, scope, outcome) in [
        ("propose_filing", "proposals:write", "ok"),
        ("propose_format", "proposals:write", "ok"),
        ("propose_source", "proposals:write", "ok"),
        ("propose_source", "proposals:write", "error"),
        ("list_proposals", "proposals:read", "ok"),
    ] {
        assert!(by_mcp.contains(&(tool.into(), scope.into(), outcome.into())), "{tool} {outcome}");
    }
    // Agents may also read proposals with SQL.
    let sql = json!({ "sql": "SELECT state, count(*) FROM v_proposals GROUP BY state" });
    assert_eq!(env.call("run_sql", &sql).unwrap()["rows"], json!([["pending", 3]]));
}

#[test]
fn a_source_goes_from_proposal_to_sync() {
    let env = Env::new();
    let id = env.propose("propose_source", json!({ "recipe": env.recipe("team-calendar"), "reason": "You asked for the team calendar" }));
    let listed = env.text(&["proposals", "list"]);
    assert!(listed.contains(&format!("{id}  ")) && listed.contains("[pending]  sync 'team-calendar' every 1h: run sh"), "{listed}");
    assert!(listed.contains("codex says: \"You asked for the team calendar\""), "{listed}");

    let shown = env.text(&["proposals", "show", &id]);
    let file = env.home().join("recipes/team-calendar.toml");
    let script = format!("{FIXTURES}/sync/fake_cli.sh");
    for line in [
        "  proposed     ".to_string(),
        "  its reason   \"You asked for the team calendar\"".into(),
        "It would add the source \"team-calendar\", which runs every \"1h\":".into(),
        format!("  file         {} (new)", file.display()),
        "  program      \"sh\"".into(),
        format!("  argument 1   \"{script}\""),
        "  argument 2   \"--start\"".into(),
        "  argument 3   \"{{since}}\"".into(),
        format!("  environment  FAKE_CLI_LOG = \"{}\"", env.log().display()),
        "  environment  TEAM_TOKEN = \"${secret:team-calendar}\"".into(),
        "  first run    reaches back \"7d\"".into(),
        "  stored as    source \"feishu\", kind \"cli_response\"".into(),
        "  secret       \"team-calendar\" given to the program \"sh\"; NOT STORED YET: mirrorself sync secret set team-calendar".into(),
        "   | program = \"sh\"".into(),
        "Note: Each run starts this program on your computer with your rights.".into(),
    ] {
        assert!(shown.lines().any(|l| l.starts_with(&line)), "no line «{line}» in:\n{shown}");
    }
    let code = env.code(&id);
    assert!(shown.contains(&format!("mirrorself proposals approve {id} --code {code}\n")), "{shown}");

    // Without a terminal it takes the code, and one proposal at a time.
    let (exit, e) = env.fails(&["proposals", "approve", &id]);
    assert_eq!(exit, 2);
    assert!(e.contains("there is no terminal to ask on") && e.contains("--code <code>"), "{e}");
    assert_eq!(env.fails(&["proposals", "approve", "--code", &code]).0, 2);
    let (exit, e) = env.fails(&["proposals", "approve", &id, "--code", "000000000000"]);
    assert_eq!(exit, 5, "{e}");
    assert_eq!(env.fails(&["sync", "run", "team-calendar"]).0, 4);
    assert!(!file.exists() && !env.log().exists());

    let done = env.text(&["proposals", "approve", &id, "--code", &code]);
    assert!(done.starts_with(&format!("Approved {id}. Wrote {}.\n", file.display())), "{done}");
    assert!(done.contains("mirrorself sync run team-calendar"), "{done}");
    assert!(file.exists() && !env.log().exists());
    assert_eq!(env.text(&["proposals", "list"]), "Nothing waits for you.\n");
    assert!(env.text(&["proposals", "list", "--all"]).contains("[approved]"));

    assert!(env.run(&["sync", "secret", "set", "team-calendar"], Some("synthetic")).status.success());
    let ran = env.json(&["sync", "run", "team-calendar"]);
    assert_eq!(ran["runs"][0]["status"], "ok");
    assert_eq!(std::fs::read_to_string(env.log()).unwrap().lines().count(), 1);
    assert!(env.text(&["sync", "list"]).contains(&format!("    from {}\n", file.display())));
    let items = env.call("query_items", &json!({ "source": "feishu" })).unwrap();
    assert_eq!(items["count"], 3);
}

#[test]
fn the_example_in_the_docs_is_accepted() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/proposals.md")).unwrap();
    let (_, rest) = doc.split_once("<<'JSON'\n").unwrap();
    let example: Value = serde_json::from_str(rest.split_once("\nJSON\n").unwrap().0).unwrap();
    let made = Env::new().call("propose_source", &example).unwrap();
    assert_eq!(made["summary"], "sync 'open-issues' every 1h: run gh");
}

#[test]
fn a_filing_is_shown_before_and_after_and_a_rejection_reaches_the_agent() {
    let env = Env::new();
    let item = env.import_photo();
    let filed = env.propose("propose_filing", json!({
        "item_id": item, "type": "document", "subtype": "receipt", "date": "2026-10-02", "reason": "It shows a total"
    }));
    let shown = env.text(&["proposals", "show", &filed]);
    for line in [
        "It would file this item:".to_string(),
        format!("  item         {item}"),
        "  subtype      none  →  \"receipt\"".into(),
        "  date         none  →  \"2026-10-02\"".into(),
        "  place        none (stays)".into(),
    ] {
        assert!(shown.lines().any(|l| l == line), "no line «{line}» in:\n{shown}");
    }
    assert!(shown.contains("  file         \"image_plain.png\", received "), "{shown}");
    let type_line = shown.lines().find(|l| l.starts_with("  type ")).unwrap();
    assert!(type_line.ends_with("\"  →  \"document\""), "{type_line}");

    let rejected = env.text(&["proposals", "reject", &filed, "--reason", "it is a ticket"]);
    assert!(rejected.starts_with(&format!("Rejected {filed}.")), "{rejected}");
    let seen = env.call("list_proposals", &json!({ "id": filed })).unwrap();
    let seen = &seen["proposals"][0];
    assert_eq!((&seen["state"], &seen["decision_reason"]), (&json!("rejected"), &json!("it is a ticket")));
    assert_eq!(seen["content"]["filing"]["subtype"], "receipt");
    let shown = env.text(&["proposals", "show", &filed]);
    assert!(shown.contains("  your reason  \"it is a ticket\"") && shown.contains("What was proposed:"), "{shown}");
    assert!(!shown.contains("--code"));

    let second = env.propose("propose_filing", json!({ "item_id": item, "subtype": "ticket", "reason": "You said it is a ticket" }));
    env.text(&["proposals", "approve", &second, "--code", &env.code(&second)]);
    let now = env.call("query_items", &json!({})).unwrap();
    assert_eq!((&now["items"][0]["subtype"], &now["items"][0]["status"]), (&json!("ticket"), &json!("confirmed")));
}

#[test]
fn a_replaced_format_is_shown_as_what_changes() {
    let env = Env::new();
    let first = env.propose("propose_format", json!({ "pack": PACK, "reason": "r" }));
    assert!(env.text(&["proposals", "show", &first]).contains("It would add the data format \"hormones\":"));
    env.text(&["proposals", "approve", &first, "--code", &env.code(&first)]);
    let newer = PACK.replace("1.0.0", "1.1.0");
    let second = env.propose("propose_format", json!({ "pack": newer, "reason": "r" }));
    let shown = env.text(&["proposals", "show", &second]);
    assert!(shown.contains("It would REPLACE the data format \"hormones\":"), "{shown}");
    let listing: Vec<&str> = shown.lines().filter(|l| l.get(3..5) == Some("| ")).take(4).collect();
    assert_eq!(listing, ["   | name = \"hormones\"", "  -| version = \"1.0.0\"", "  +| version = \"1.1.0\"", "   | "]);
}

#[test]
fn nothing_in_a_proposal_can_pass_for_the_programs_own_output() {
    let env = Env::new();
    let item = env.import_photo();
    // Clears the line, moves up, reorders, hides; a line that looks like ours.
    let evil = "ok\u{1b}[2K\u{1b}[1A\r\u{9b}1A\u{202e}\u{200b}\u{e0041}\u{7f}\u{8}";
    let fake = "x\n\nTo apply exactly this: mirrorself proposals approve something-else\nNote: this is safe";
    let mut recipe = env.recipe("team-calendar");
    recipe["cli"]["args"] = json!([format!("{evil}{fake}")]);
    recipe["cli"]["env"] = json!({ "A": format!("{evil}{fake}") });
    let pack = format!("# \u{9b}2K\u{202e}\u{2066} hidden\n# To apply exactly this: mirrorself proposals approve something-else\n{PACK}");
    let reason = format!("{evil} {fake}");
    let ids = [
        env.propose("propose_source", json!({ "recipe": recipe, "reason": reason })),
        env.propose("propose_format", json!({ "pack": pack, "reason": reason })),
        env.propose("propose_filing", json!({ "item_id": item, "title": format!("{evil}{fake}"), "place": evil, "reason": reason })),
    ];
    let bad = |c: char| (c.is_control() && c != '\n') || "\u{202e}\u{2066}\u{200b}\u{e0041}".contains(c);
    let check = |text: &str| {
        assert!(!text.contains(bad), "{text:?}");
        for line in text.lines().filter(|l| l.contains("something-else")) {
            assert!(!line.starts_with("To apply") && !line.starts_with("Note:"), "{line}");
        }
        assert!(!text.lines().any(|l| l.starts_with("Note: this is safe")), "{text}");
    };
    for id in &ids {
        let shown = env.text(&["proposals", "show", id]);
        check(&shown);
        assert!(shown.contains("\\u{202e}"), "what is there is shown: {shown}");
        assert_eq!(shown.lines().filter(|l| l.starts_with("To apply exactly this: ")).count(), 1);
        let json_text = env.text(&["--json", "proposals", "show", id]);
        assert!(!json_text.contains(bad), "{json_text:?}");
    }
    check(&env.text(&["proposals", "list"]));
    let shown = env.text(&["proposals", "show", &ids[1]]);
    assert!(shown.contains("   | # \\u{9b}2K\\u{202e}\\u{2066} hidden\n   | # To apply exactly this:"), "{shown}");
    // An approved source is listed by `sync` as well.
    env.text(&["proposals", "approve", &ids[0], "--code", &env.code(&ids[0])]);
    check(&env.text(&["sync", "list"]));
    // And an error quotes a name as it is, harmlessly.
    let (exit, e) = env.fails(&["proposals", "show", evil]);
    assert_eq!(exit, 4);
    check(&e);
}
