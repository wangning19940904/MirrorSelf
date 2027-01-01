//! `mirrorself schema`, run as a user runs it: presets, adding one, and what
//! an agent then sees.

use std::path::Path;
use std::process::{Command, Output};

use serde_json::{json, Value};

fn mirrorself(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mirrorself")).env("MIRRORSELF_HOME", home).env_remove("MIRRORSELF_CLIENT").args(args).output().unwrap()
}

fn json_of(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn text_of(out: &Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn a_preset_is_listed_added_once_and_usable() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    assert!(mirrorself(&home, &["init"]).status.success());
    assert!(text_of(&mirrorself(&home, &["schema"])).contains("`mirrorself schema presets` lists some to start from."));

    let presets = json_of(&mirrorself(&home, &["--json", "schema", "presets"]));
    let listed: Vec<_> = presets["items"].as_array().unwrap().iter().map(|p| (p["name"].clone(), p["analytes"].clone(), p["in_home"].clone())).collect();
    let row = |name: &str, analytes: u32| (json!(name), json!(analytes), json!(false));
    assert_eq!(listed, [row("receipt", 0), row("ticket", 0), row("book", 0), row("specialist-tests", 9)]);

    let added = json_of(&mirrorself(&home, &["--json", "schema", "add", "book"]));
    let path = home.join("schema/book.toml");
    assert_eq!((&added["views"], &added["errors"], &added["path"]), (&json!(["v_c_book"]), &json!([]), &json!(path.display().to_string())));

    // Yours from now on: adding it again changes nothing and is a conflict.
    let mine = format!("# my notes\n{}", std::fs::read_to_string(&path).unwrap());
    std::fs::write(&path, &mine).unwrap();
    let again = mirrorself(&home, &["schema", "add", "book"]);
    assert_eq!(again.status.code(), Some(5));
    assert!(String::from_utf8_lossy(&again.stderr).contains("already exists and was not changed"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    assert_eq!(mirrorself(&home, &["schema", "add", "nothing"]).status.code(), Some(4));

    let shown = json_of(&mirrorself(&home, &["--json", "schema"]));
    let book = &shown["packs"][0]["collections"][0];
    assert_eq!((&shown["signature"], &book["view"], &book["records"], &book["fields"][0]["type"]), (&json!(null), &json!("v_c_book"), &json!(0), &json!("text")));
    let text = text_of(&mirrorself(&home, &["schema"]));
    assert!(text.contains("book 1.0.0  (0 analytes, 1 collections, ") && text.contains("  v_c_book  Book 书  0 record(s)\n"), "{text}");

    // An agent finds the format and can read it.
    assert!(text_of(&mirrorself(&home, &["agent", "schema"])).contains("### book (`v_c_book`)"));
    let rows = json_of(&mirrorself(&home, &["agent", "call", "run_sql", r#"{"sql": "SELECT title, price_minor FROM v_c_book"}"#]));
    assert_eq!((&rows["columns"], &rows["rows"]), (&json!(["title", "price_minor"]), &json!([])));
}
