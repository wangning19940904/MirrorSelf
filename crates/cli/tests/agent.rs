//! `mirrorself agent`, run as an agent runs it: the built binary, arguments
//! on the command line or stdin, JSON and exit codes back.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const TOOLS: &[&str] = &[
    "get_overview",
    "query_timeline",
    "get_metric_series",
    "compare_periods",
    "get_lab_results",
    "compare_lab_results",
    "search_records",
    "get_entity",
    "get_document",
    "query_transactions",
    "query_items",
    "run_sql",
    "propose_filing",
    "propose_format",
    "propose_source",
    "list_proposals",
];

fn mirrorself(home: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mirrorself"))
        .env("MIRRORSELF_HOME", home)
        .env_remove("MIRRORSELF_CLIENT")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or_default().as_bytes()).unwrap();
    drop(pipe);
    child.wait_with_output().unwrap()
}

fn json_of(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A home holding the Apple Health fixture.
fn home_with_data() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    assert!(mirrorself(&home, &["init"], None).status.success());
    let health = fixtures.join("apple-health/export.xml");
    json_of(&mirrorself(&home, &["--json", "import", "apple-health", health.to_str().unwrap()], None));
    (dir, home)
}

fn audit(home: &Path) -> Vec<Value> {
    json_of(&mirrorself(home, &["--json", "audit"], None))["items"].as_array().unwrap().clone()
}

#[test]
fn calls_return_json_and_are_audited_under_the_agents_name() {
    let (_dir, home) = home_with_data();
    let series = json_of(&mirrorself(
        &home,
        &["agent", "call", "get_metric_series", r#"{"metric": "steps", "from": "2026-10-01", "to": "2026-10-03"}"#, "--client", "codex"],
        None,
    ));
    assert_eq!(series["metric"], "ms:steps");
    assert_eq!(series["points"][0]["value"], 1800.0);

    // From stdin, where SQL needs no shell quoting, and with no arguments.
    let sql = r#"{"sql": "SELECT value FROM v_metrics_daily WHERE code = 'ms:steps' AND date = '2026-10-02'"}"#;
    let rows = json_of(&mirrorself(&home, &["agent", "call", "run_sql", "--client", "codex", "-"], Some(sql)));
    assert_eq!(rows["rows"], json!([[2000.0]]));
    json_of(&mirrorself(&home, &["agent", "call", "get_overview"], None));

    let log = audit(&home);
    assert_eq!(log.len(), 3, "{log:?}");
    assert!(log.iter().all(|e| e["actor"] == "cli-agent" && e["outcome"] == "ok"));
    let client_of = |action: &str| log.iter().find(|e| e["action"] == action).unwrap()["client_id"].clone();
    assert_eq!(client_of("get_metric_series"), "codex");
    assert_eq!(client_of("run_sql"), "codex");
    assert_eq!(client_of("get_overview"), "unknown-client");
}

#[test]
fn failures_leave_stdout_empty_and_name_their_kind_in_the_exit_code() {
    let (_dir, home) = home_with_data();
    for (args, code, reason) in [
        (vec!["agent", "call", "get_overview", "not json"], 2, "not valid JSON"),
        (vec!["agent", "call", "get_overview", "[1]"], 2, "JSON object"),
        (vec!["agent", "call", "get_metric_series", r#"{"metrics": "steps"}"#], 2, "bad arguments"),
        (vec!["agent", "call", "get_metric_series", r#"{"metric": "nope"}"#], 4, "unknown metric"),
        (vec!["agent", "call", "delete_everything"], 4, "no tool named"),
        (vec!["agent", "tools", "delete_everything"], 4, "no tool named"),
        (vec!["agent", "call", "run_sql", r#"{"sql": "SELECT * FROM observations"}"#], 6, "v_* views"),
    ] {
        let out = mirrorself(&home, &args, None);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {stderr}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(stderr.contains(reason), "{args:?}: {stderr}");
    }
    // What reached a tool is logged, the refusal included.
    let log = audit(&home);
    let outcomes: Vec<&str> = log.iter().map(|e| e["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["denied", "error", "error"]);
}

#[test]
fn the_guide_and_tool_list_need_no_home() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("my home");
    let listed = json_of(&mirrorself(&home, &["agent", "tools"], None));
    let names: Vec<&str> = listed["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    let one = json_of(&mirrorself(&home, &["agent", "tools", "run_sql"], None));
    assert_eq!(one["inputSchema"]["required"], json!(["sql"]));

    let out = mirrorself(&home, &["agent", "guide", "--skill"], None);
    assert!(out.status.success());
    let guide = String::from_utf8(out.stdout).unwrap();
    assert!(guide.starts_with("---\nname: mirrorself\ndescription: "));
    for name in TOOLS {
        assert!(guide.contains(&format!("- `{name}`: ")), "{name}");
    }
    assert!(guide.contains("`metric` (required)"));
    // Commands work from any directory and keep the home they were made for.
    let command = format!("{} --home '{}' agent call", env!("CARGO_BIN_EXE_mirrorself"), home.display());
    assert!(guide.contains(&command), "{guide}");
    assert!(!guide.contains("COMMAND"));
    // What an agent must know before it proposes anything.
    for rule in [
        "query_items with status 'needs_review'",
        "read mirrorself://schema first",
        "run that command or tool yourself once",
        "Never put a password, token or other secret in a proposal",
        "never run `mirrorself proposals approve`",
    ] {
        assert!(guide.contains(rule), "{rule}");
    }
    assert!(guide.contains("agent schema` prints what the tools call `mirrorself://schema`"));
    assert!(!home.exists());

    let missing = mirrorself(&home, &["agent", "call", "get_overview"], None);
    assert_eq!(missing.status.code(), Some(3));
}

#[cfg(unix)]
#[test]
fn a_home_that_cannot_be_written_says_so() {
    use std::fs::{set_permissions, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let (_dir, home) = home_with_data();
    set_permissions(&home, Permissions::from_mode(0o500)).unwrap();
    let out = mirrorself(&home, &["agent", "call", "get_overview"], None);
    set_permissions(&home, Permissions::from_mode(0o700)).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(out.stdout.is_empty());
    assert!(stderr.contains("needs write access to its home directory"), "{stderr}");
}
