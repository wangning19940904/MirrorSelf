//! Proposals (docs/proposals.md): what an agent suggests is stored, shown
//! in full and applied once, when the user approves exactly what was shown.
//! Every file, pack and program here is synthetic.

use std::path::{Path, PathBuf};

use mirrorself_core::config::{Config, Home};
use mirrorself_core::enrich::review::{self, Edit, Review};
use mirrorself_core::error::user_error;
use mirrorself_core::proposals::{self, Draft, Filing, ListQuery, MAX_PENDING};
use mirrorself_core::sync::{self, RecipeDef};
use mirrorself_core::{enrich, App, UserError};
use serde_json::{json, Value};

const PHOTO: &[u8] = include_bytes!("../../../fixtures/files/image_plain.png");
const NOTE: &[u8] = include_bytes!("../../../fixtures/files/note.md");
const FAKE_CLI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/sync/fake_cli.sh");
const CALENDAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/sync/calendar.json");

const PACK: &str = r#"name = "hormones"
version = "1.0.0"

[[analyte]]
code = "2986-8"
display = "Testosterone"
aliases = ["TESTO"]
unit = "nmol/L"
"#;

struct Env {
    dir: tempfile::TempDir,
    home: Home,
}

impl Env {
    fn new() -> (Self, App) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().join("home"));
        App::init(&home, "server", None).unwrap();
        // No test here reads an image.
        let mut config = Config::load(&home).unwrap();
        config.ocr.provider = Some("none".into());
        config.save(&home).unwrap();
        let app = App::open(home.clone()).unwrap();
        (Self { dir, home }, app)
    }

    fn open(&self) -> App {
        App::open(self.home.clone()).unwrap()
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("program.log")
    }

    /// A source that runs a program which leaves a trace in [`Env::log`].
    fn recipe(&self, name: &str) -> Value {
        json!({
            "name": name, "adapter": "cli", "source": "feishu", "kind": "cli_response", "interval": "1h",
            "cli": {
                "program": "sh",
                "args": [FAKE_CLI, "--start", "{{since}}"],
                "env": { "FAKE_CLI_OUTPUT": CALENDAR, "FAKE_CLI_LOG": self.log() }
            },
            "items": { "key_field": "id", "title_field": "summary" }
        })
    }
}

fn import(app: &App, name: &str, bytes: &[u8]) -> String {
    enrich::item_id_for(&app.import_auto(Some(name.into()), bytes, true).unwrap().raw_id)
}

fn filing(v: Value) -> Draft {
    Draft::Filing(serde_json::from_value(v).unwrap())
}

fn format(pack: &str) -> Draft {
    Draft::Format { pack: pack.into() }
}

fn source(v: Value) -> Draft {
    Draft::Source(Box::new(serde_json::from_value::<RecipeDef>(v).unwrap()))
}

fn propose(app: &App, draft: Draft) -> Value {
    proposals::propose(app, draft, "because it fits", "codex", "mcp-stdio").unwrap()
}

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn show(app: &App, id: &str) -> Value {
    proposals::show(app, id).unwrap()
}

fn code(app: &App, id: &str) -> String {
    show(app, id)["code"].as_str().expect("it can be approved").to_string()
}

fn state(app: &App, id: &str) -> String {
    let q = ListQuery { id: Some(id.into()), ..Default::default() };
    proposals::list(app.conn(), &q).unwrap()["proposals"][0]["state"].as_str().unwrap().to_string()
}

/// The message of a refusal and the exit code the CLI gives it. An error
/// of any other kind is a bug: an agent would read "internal error".
fn refused(result: anyhow::Result<Value>) -> (String, i32) {
    let e = result.expect_err("expected a refusal");
    let code = match user_error(&e) {
        Some(UserError::Invalid(_)) => 2,
        Some(UserError::NotFound(_)) => 4,
        Some(UserError::Conflict(_)) => 5,
        _ => panic!("not a refusal: {e:#}"),
    };
    (format!("{e:#}"), code)
}

fn item(app: &App, id: &str) -> Value {
    review::show(app.conn(), id).unwrap()["item"].clone()
}

fn pick(v: &Value, keys: &[&str]) -> Value {
    keys.iter().map(|k| (k.to_string(), v[k].clone())).collect::<serde_json::Map<_, _>>().into()
}

const FILED: &[&str] = &["type", "subtype", "title", "event_start", "local_date", "place", "status"];

fn count(app: &App, sql: &str) -> i64 {
    app.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_filing_changes_the_item_when_it_is_approved_and_not_before() {
    let (_env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let before = item(&app, &item_id);
    assert_eq!(before["status"], "needs_review");

    let made = propose(&app, filing(json!({
        "item_id": item_id, "type": "document", "subtype": "receipt", "title": "Example Cafe", "date": "2026-10-02T09:30:00+08:00"
    })));
    let id = id(&made);
    assert!(id.starts_with("prop_"));
    assert_eq!(
        pick(&made, &["created", "state", "kind", "target", "summary"]),
        json!({
            "created": true, "state": "pending", "kind": "filing", "target": item_id,
            "summary": format!("file {item_id} as document/receipt titled 'Example Cafe' dated '2026-10-02T09:30:00+08:00'")
        })
    );
    assert_eq!(item(&app, &item_id), before);

    let listed = proposals::list(app.conn(), &ListQuery::default()).unwrap();
    assert_eq!((&listed["count"], &listed["pending"]), (&json!(1), &json!(1)));
    assert_eq!(
        pick(&listed["proposals"][0], &["id", "state", "reason", "agent", "surface", "decided_at", "decision_reason", "applied"]),
        json!({
            "id": id, "state": "pending", "reason": "because it fits", "agent": "codex", "surface": "mcp-stdio",
            "decided_at": null, "decision_reason": null, "applied": null
        })
    );

    let shown = show(&app, &id);
    assert_eq!(
        shown["change"]["fields"],
        json!([
            { "field": "type", "before": before["type"], "after": "document" },
            { "field": "subtype", "before": before["subtype"], "after": "receipt" },
            { "field": "title", "before": before["title"], "after": "Example Cafe" },
            { "field": "date", "before": null, "after": "2026-10-02T01:30:00Z (local date 2026-10-02)" },
        ])
    );
    assert_eq!(shown["change"]["item"]["file_name"], "image_plain.png");
    assert_eq!(shown["change"]["record"], Value::Null);
    assert_eq!(item(&app, &item_id), before, "looking changes nothing");

    let done = proposals::approve(&app, &id, &code(&app, &id), "user:cli").unwrap();
    assert_eq!(done["proposal"]["state"], "approved");
    assert_eq!(done["applied"]["item"], json!(item_id));
    assert_eq!(
        pick(&item(&app, &item_id), FILED),
        json!({
            "type": "document", "subtype": "receipt", "title": "Example Cafe", "event_start": "2026-10-02T01:30:00Z",
            "local_date": "2026-10-02", "place": before["place"], "status": "confirmed"
        })
    );
    // It is the user's own decision, made once.
    assert_eq!(count(&app, "SELECT count(*) FROM ops_log WHERE op = 'item.edit'"), 1);
    let (e, exit) = refused(proposals::approve(&app, &id, "000000000000", "user:cli"));
    assert_eq!((e, exit), (format!("proposal '{id}' is already approved"), 5));
    assert_eq!(count(&app, "SELECT count(*) FROM ops_log WHERE op = 'item.edit'"), 1);
}

/// `plan::edit_of` repeats rules that `review::Edit` keeps private.
#[test]
fn filings_are_refused_exactly_when_an_edit_is() {
    let (_env, app) = Env::new();
    let (by_proposal, by_edit) = (import(&app, "a.png", PHOTO), import(&app, "b.md", NOTE));
    let long = "x".repeat(300);
    for fields in [
        json!({ "type": "photo" }),
        json!({ "type": "invoice" }),
        json!({ "subtype": "train_ticket_2" }),
        json!({ "subtype": "Train ticket" }),
        json!({ "subtype": "" }),
        json!({ "subtype": "a".repeat(41) }),
        json!({ "title": "  two\n lines\u{7} " }),
        json!({ "title": long }),
        json!({ "title": " \n " }),
        json!({ "place": "Example Street" }),
        json!({ "place": "\t" }),
        json!({ "date": "2026-10-02" }),
        json!({ "date": "2026-10-02T09:30:00" }),
        json!({ "date": "2026-10-02T09:30:00+08:00" }),
        json!({ "date": "2 October 2026" }),
        json!({ "date": "2026-02-30" }),
        json!({}),
    ] {
        let mut f = fields.clone();
        f["item_id"] = json!(by_proposal);
        let proposed = proposals::propose(&app, filing(f), "r", "codex", "mcp-stdio");
        let text = |k: &str| fields[k].as_str().map(String::from);
        let edit = Edit {
            item_type: text("type"), subtype: text("subtype"), title: text("title"), place: text("place"),
            event_time: text("date"), ..Default::default()
        };
        let edited = review::review(&app, &by_edit, Review::Edit(edit));
        assert_eq!(proposed.is_ok(), edited.is_ok(), "{fields}: {proposed:?} {edited:?}");
        let Ok(proposed) = proposed else {
            refused(proposed);
            continue;
        };
        let id = id(&proposed);
        proposals::approve(&app, &id, &code(&app, &id), "user:cli").unwrap();
        for key in fields.as_object().unwrap().keys() {
            let columns: &[&str] = if key == "date" { &["event_start", "local_date", "tz_offset"] } else { &[key.as_str()] };
            assert_eq!(pick(&item(&app, &by_proposal), columns), pick(&item(&app, &by_edit), columns), "{fields}");
        }
    }
}

#[test]
fn a_format_is_written_when_it_is_approved_and_replaced_only_as_a_change() {
    let (env, app) = Env::new();
    let file = env.home.schema_dir().join("hormones.toml");
    let first = propose(&app, format(PACK));
    assert_eq!(first["target"], "hormones");
    assert_eq!(first.get("replaces_existing"), None);
    assert!(!file.exists());

    let first = id(&first);
    let shown = show(&app, &first);
    assert_eq!(
        shown["change"],
        json!({
            "kind": "format", "file": file, "before": null, "after": PACK,
            "pack": { "name": "hormones", "version": "1.0.0", "analytes": 1, "collections": [] }
        })
    );
    assert!(!file.exists());
    let done = proposals::approve(&app, &first, &code(&app, &first), "user:cli").unwrap();
    assert_eq!(done["applied"]["file"], json!(file));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PACK);
    assert_eq!(app.refresh_dictionary().unwrap().packs().len(), 1);

    // The same file again has nothing to approve; another text replaces it.
    let (e, exit) = refused(proposals::propose(&app, format(PACK), "r", "codex", "cli-agent"));
    assert!(e.ends_with("already holds exactly this; there is nothing to approve"), "{e}");
    assert_eq!(exit, 5);
    let newer = PACK.replace("1.0.0", "1.1.0");
    let second = propose(&app, format(&newer));
    assert_eq!(second["replaces_existing"], true);
    let second = id(&second);
    assert_eq!(pick(&show(&app, &second)["change"], &["before", "after"]), json!({ "before": PACK, "after": newer }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PACK);
    proposals::approve(&app, &second, &code(&app, &second), "user:cli").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
}

#[test]
fn a_source_does_not_run_before_it_is_approved() {
    let (env, app) = Env::new();
    let mut recipe = env.recipe("team-calendar");
    recipe["cli"]["env"]["TEAM_TOKEN"] = json!("${secret:team-calendar}");
    let made = propose(&app, source(recipe));
    assert_eq!(made["summary"], "sync 'team-calendar' every 1h: run sh");
    assert_eq!(made["secrets_the_user_must_store"], json!(["team-calendar"]));
    let id = id(&made);

    let file = env.home.recipes_dir().join("team-calendar.toml");
    let shown = show(&app, &id);
    let change = &shown["change"];
    assert_eq!(pick(change, &["kind", "file", "before", "runs", "goes_to"]), json!({
        "kind": "source", "file": file, "before": null, "runs": "program", "goes_to": "sh"
    }));
    assert_eq!(change["secrets"], json!([{ "name": "team-calendar", "stored": false, "goes_to": "sh" }]));
    assert_eq!(change["recipe"]["cli"]["args"], json!([FAKE_CLI, "--start", "{{since}}"]));
    let notes = shown["notes"].to_string();
    assert!(notes.contains("with your rights") && notes.contains("the arguments decide what happens"), "{notes}");

    // Neither here nor in a process started now is there anything to run.
    for app in [&app, &env.open()] {
        assert!(sync::run_recipe(app, "team-calendar", chrono::Utc::now()).is_err());
        assert!(sync::run_due(app, chrono::Utc::now()).unwrap().is_empty());
    }
    let done = proposals::approve(&app, &id, &code(&app, &id), "user:cli").unwrap();
    assert!(!env.log().exists(), "approving does not run it either");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), change["after"].as_str().unwrap());
    let next = done["next"].to_string();
    assert!(next.contains("mirrorself sync secret set team-calendar") && next.contains("without a restart"), "{next}");

    let app = env.open();
    sync::SecretStore::open(&env.home, app.vault().subkeys()).set("team-calendar", "synthetic").unwrap();
    let ran = sync::run_recipe(&app, "team-calendar", chrono::Utc::now()).unwrap();
    assert_eq!(ran.status, "ok", "{:?}", ran.error);
    assert_eq!(std::fs::read_to_string(env.log()).unwrap().lines().count(), 1);
    assert_eq!(count(&app, "SELECT count(*) FROM v_items WHERE source = 'feishu'"), 3);
}

#[test]
fn a_rejection_applies_nothing_and_says_why() {
    let (env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let before = item(&app, &item_id);
    let drafts = || {
        [
            filing(json!({ "item_id": item_id, "subtype": "receipt" })),
            format(PACK),
            source(env.recipe("team-calendar")),
        ]
    };
    for draft in drafts() {
        let id = id(&propose(&app, draft));
        let shown = code(&app, &id);
        proposals::reject(&app, &id, Some("wrong\n place"), "user:cli").unwrap();
        let listed = proposals::list(app.conn(), &ListQuery { state: Some("rejected".into()), ..Default::default() }).unwrap();
        let row = listed["proposals"].as_array().unwrap().iter().find(|p| p["id"] == json!(id)).unwrap();
        assert_eq!(row["decision_reason"], "wrong place");
        assert!(row["decided_at"].is_string());
        for result in [proposals::approve(&app, &id, &shown, "user:cli"), proposals::reject(&app, &id, None, "user:cli")] {
            assert_eq!(refused(result), (format!("proposal '{id}' is already rejected"), 5));
        }
        assert_eq!(show(&app, &id)["code"], Value::Null);
    }
    assert_eq!(item(&app, &item_id), before);
    assert!(!env.home.schema_dir().join("hormones.toml").exists());
    assert!(!env.home.recipes_dir().exists());
    assert!(!env.log().exists());

    // Proposing it again is a new proposal, and both sides are told.
    for draft in drafts() {
        let again = propose(&app, draft);
        assert_eq!(again["created"], true);
        assert_eq!(again["rejected_before"], "the user rejected the same proposal earlier: wrong place");
        let notes = show(&app, &id(&again))["notes"].to_string();
        assert!(notes.contains("You rejected the same proposal before: wrong place"), "{notes}");
    }
}

#[test]
fn what_cannot_be_applied_is_refused_and_not_stored() {
    let (env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let hidden = import(&app, "note.md", NOTE);
    review::review(&app, &hidden, Review::Reject { annotation: None }).unwrap();
    let recipe = |change: &dyn Fn(&mut Value)| {
        let mut r = env.recipe("team-calendar");
        change(&mut r);
        source(r)
    };
    let mcp = |mcp: Value| {
        source(json!({
            "name": "remote", "adapter": "mcp", "source": "github", "kind": "mcp_response", "interval": "1h", "mcp": mcp
        }))
    };
    let secret = "looks like a credential";
    let cases: Vec<(Draft, &str, i32)> = vec![
        (filing(json!({ "item_id": "item_00", "subtype": "receipt" })), "no item", 4),
        (filing(json!({ "item_id": "obs_00", "subtype": "receipt" })), "item_id must be the id of an item", 2),
        (filing(json!({ "item_id": hidden, "subtype": "receipt" })), "the user rejected item", 5),
        (filing(json!({ "item_id": item_id })), "nothing to file", 2),
        (filing(json!({ "item_id": item_id, "values": { "a": 1 } })), "values need a collection", 2),
        (filing(json!({ "item_id": item_id, "collection": "receipts", "values": { "total": 38 } })), "no data format named 'receipts'", 4),
        (format("name = \"x\"\nversion = \"1\"\nrun = \"ls\"\n"), "unknown field `run`", 2),
        (format(&PACK.replace("2986-8", "2986-7")), "2986-7", 2),
        (format(&PACK.replace("hormones", "../hormones")), "name", 2),
        (format(&format!("{PACK}# {}", "x".repeat(70_000))), "larger than 64 KiB", 2),
        (recipe(&|r| r["interval"] = json!("10s")), "interval must be at least 1m", 2),
        (recipe(&|r| r["name"] = json!("../evil")), "name \"../evil\" must be", 2),
        (recipe(&|r| r["kind"] = json!("proposal_decision")), "is reserved for what MirrorSelf itself records", 2),
        (recipe(&|r| r["cli"]["program"] = json!("./tool")), "give the program's full path", 2),
        (recipe(&|r| r["cli"]["args"] = json!(["--token", "abc"])), secret, 2),
        (recipe(&|r| r["cli"]["args"] = json!(["ghp_0123456789abcdefghij"])), secret, 2),
        (recipe(&|r| r["cli"]["env"] = json!({ "TEAM_TOKEN": "abc" })), secret, 2),
        (mcp(json!({ "url": "https://api.example.test@other.test/mcp", "tool": "list" })), "before the host", 2),
        (mcp(json!({ "url": "https://api.example.test/mcp?api_key=abc", "tool": "list" })), secret, 2),
        (mcp(json!({ "url": "http://api.example.test/mcp", "tool": "list" })), "plain http://", 2),
    ];
    for (draft, message, exit) in cases {
        let what = format!("{draft:?}");
        let (e, code) = refused(proposals::propose(&app, draft, "r", "codex", "mcp-stdio"));
        assert!(e.contains(message), "expected «{message}» in «{e}» for {what}");
        assert_eq!(code, exit, "{what}: {e}");
    }
    for (reason, message) in [(" \n", "reason is empty"), (&*"x".repeat(501), "longer than 500"), ("use ghp_0123456789abcdefghij", secret)] {
        let (e, _) = refused(proposals::propose(&app, format(PACK), reason, "codex", "mcp-stdio"));
        assert!(e.contains(message), "{e}");
    }
    assert_eq!(count(&app, "SELECT count(*) FROM raw_objects WHERE kind = 'agent_proposal'"), 0);
    assert!(!env.log().exists());
}

#[test]
fn recipe_names_are_unique_across_both_places() {
    let (env, app) = Env::new();
    let mut config = std::fs::read_to_string(env.home.config_path()).unwrap();
    config.push_str(
        "\n[[sync]]\nname = \"team-calendar\"\nadapter = \"cli\"\nsource = \"feishu\"\nkind = \"cli_response\"\ninterval = \"1h\"\n\
         [sync.cli]\nprogram = \"true\"\n",
    );
    std::fs::write(env.home.config_path(), config).unwrap();
    // `app` was opened before the edit, as a server would have been.
    let (e, exit) = refused(proposals::propose(&app, source(env.recipe("team-calendar")), "r", "codex", "mcp-stdio"));
    assert!(e.starts_with("a recipe named 'team-calendar' is already in mirrorself.toml."), "{e}");
    assert_eq!(exit, 5);

    // A file the user wrote that holds more than the recipe it is named for.
    std::fs::create_dir(env.home.recipes_dir()).unwrap();
    let other = toml::to_string(&json!({ "sync": [env.recipe("another")] })).unwrap();
    std::fs::write(env.home.recipes_dir().join("mine.toml"), other).unwrap();
    let (e, _) = refused(proposals::propose(&app, source(env.recipe("mine")), "r", "codex", "mcp-stdio"));
    assert!(e.contains("also holds the recipe 'another'"), "{e}");
}

#[test]
fn only_what_was_shown_can_be_approved() {
    let (env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let filed = id(&propose(&app, filing(json!({ "item_id": item_id, "subtype": "receipt" }))));
    let pack = id(&propose(&app, format(PACK)));
    let (filing_code, pack_code) = (code(&app, &filed), code(&app, &pack));
    assert_ne!(filing_code, pack_code);
    assert_eq!(code(&app, &filed), filing_code, "the same change has the same code");

    let stale = |id: &str, code: &str| {
        let (e, exit) = refused(proposals::approve(&app, id, code, "user:cli"));
        assert!(e.contains(&format!("does not stand for what {id} would change now")), "{e}");
        assert_eq!((exit, state(&app, id).as_str()), (5, "pending"));
    };
    for wrong in ["", "000000000000", &pack_code, &filing_code[..11]] {
        stale(&filed, wrong);
    }
    // The item changes after the user looked.
    review::review(&app, &item_id, Review::Edit(Edit { title: Some("Mine".into()), ..Default::default() })).unwrap();
    stale(&filed, &filing_code);
    assert_eq!(item(&app, &item_id)["subtype"], Value::Null);
    // So does the file that would now be replaced.
    let file = env.home.schema_dir().join("hormones.toml");
    std::fs::create_dir_all(env.home.schema_dir()).unwrap();
    let mine = PACK.replace("1.0.0", "0.9.0");
    std::fs::write(&file, &mine).unwrap();
    stale(&pack, &pack_code);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), mine);

    // Looked at again, both can be approved.
    for id in [&filed, &pack] {
        proposals::approve(&app, id, &code(&app, id), "user:cli").unwrap();
    }
    assert_eq!(pick(&item(&app, &item_id), &["title", "subtype"]), json!({ "title": "Mine", "subtype": "receipt" }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PACK);
}

#[test]
fn a_proposal_that_no_longer_applies_says_so() {
    let (env, app) = Env::new();
    let id = id(&propose(&app, source(env.recipe("team-calendar"))));
    std::fs::create_dir(env.home.recipes_dir()).unwrap();
    let mine = env.home.recipes_dir().join("calendars.toml");
    std::fs::write(&mine, toml::to_string(&json!({ "sync": [env.recipe("team-calendar")] })).unwrap()).unwrap();
    let shown = show(&app, &id);
    assert_eq!((&shown["code"], &shown["change"]), (&Value::Null, &Value::Null));
    let problem = shown["problem"].as_str().unwrap();
    assert!(problem.contains(&format!("is already in {}", mine.display())), "{problem}");
    assert!(shown["content"]["source"]["recipe"].as_str().unwrap().contains("team-calendar"));
    refused(proposals::approve(&app, &id, "000000000000", "user:cli"));
    assert_eq!(state(&app, &id), "pending");
}

#[cfg(unix)]
#[test]
fn a_failed_approval_leaves_the_home_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let (env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let before = item(&app, &item_id);
    let ids = [
        id(&propose(&app, filing(json!({ "item_id": item_id, "subtype": "receipt" })))),
        id(&propose(&app, format(PACK))),
        id(&propose(&app, source(env.recipe("team-calendar")))),
    ];
    let pack = env.home.schema_dir().join("hormones.toml");
    std::fs::create_dir_all(env.home.schema_dir()).unwrap();
    let old = PACK.replace("1.0.0", "0.9.0");
    std::fs::write(&pack, &old).unwrap();

    // The vault takes nothing new, so no decision can be recorded.
    let objects = env.home.root().join("vault/objects");
    let set = |dir: &Path, mode: u32| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    let shards = || -> Vec<PathBuf> { std::fs::read_dir(&objects).unwrap().map(|e| e.unwrap().path()).collect() };
    let vault = |mode: u32| {
        shards().iter().for_each(|d| set(d, mode));
        set(&objects, mode);
    };
    vault(0o500);
    for id in &ids {
        let result = proposals::approve(&app, id, &code(&app, id), "user:cli");
        assert!(result.is_err(), "{result:?}");
        assert_eq!(state(&app, id), "pending");
    }
    vault(0o700);
    assert_eq!(item(&app, &item_id), before);
    assert_eq!(std::fs::read_to_string(&pack).unwrap(), old, "the replaced file is back");
    assert!(!env.home.recipes_dir().exists());

    // The file itself cannot be written.
    set(&env.home.schema_dir(), 0o500);
    let result = proposals::approve(&app, &ids[1], &code(&app, &ids[1]), "user:cli");
    set(&env.home.schema_dir(), 0o700);
    assert!(format!("{:#}", result.unwrap_err()).contains("writing "));
    assert_eq!((state(&app, &ids[1]).as_str(), std::fs::read_to_string(&pack).unwrap()), ("pending", old));
    let left: Vec<_> = std::fs::read_dir(env.home.schema_dir()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["hormones.toml"]);

    // With the cause gone, the same proposals go through.
    for id in &ids {
        proposals::approve(&app, id, &code(&app, id), "user:cli").unwrap();
        assert_eq!(state(&app, id), "approved");
    }
}

#[test]
fn a_pending_proposal_is_kept_once_and_only_so_many_may_wait() {
    let (_env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let titled = |n: usize| filing(json!({ "item_id": item_id, "title": format!("Title {n}") }));
    let first = propose(&app, titled(0));
    let same = proposals::propose(&app, titled(0), "another reason", "claude-code", "cli-agent").unwrap();
    assert_eq!((&same["id"], &same["created"]), (&first["id"], &json!(false)));
    for n in 1..MAX_PENDING {
        propose(&app, titled(n));
    }
    let (e, exit) = refused(proposals::propose(&app, titled(MAX_PENDING), "r", "codex", "mcp-stdio"));
    assert!(e.starts_with("100 proposals already wait for the user"), "{e}");
    assert_eq!(exit, 5);
    assert_eq!(propose(&app, titled(0))["id"], first["id"], "one that waits already is still found");
    proposals::reject(&app, &id(&first), None, "user:cli").unwrap();
    propose(&app, titled(MAX_PENDING));
    assert_eq!(count(&app, "SELECT count(*) FROM v_proposals WHERE state = 'pending'"), MAX_PENDING as i64);
}

#[test]
fn a_rebuild_gives_identical_rows_and_applies_nothing_again() {
    let (env, app) = Env::new();
    let item_id = import(&app, "image_plain.png", PHOTO);
    let approve = |draft: Draft| {
        let id = id(&propose(&app, draft));
        proposals::approve(&app, &id, &code(&app, &id), "user:cli").unwrap();
    };
    approve(filing(json!({ "item_id": item_id, "subtype": "receipt" })));
    approve(format(PACK));
    approve(source(env.recipe("team-calendar")));
    let rejected = id(&propose(&app, filing(json!({ "item_id": item_id, "subtype": "ticket" }))));
    proposals::reject(&app, &rejected, Some("it is a receipt"), "user:cli").unwrap();
    propose(&app, filing(json!({ "item_id": item_id, "place": "Example Street" })));
    app.process(false).unwrap();

    let snapshot = |app: &App| {
        let rows = |table: &str, order: &str| -> Vec<String> {
            let mut stmt = app.conn().prepare(&format!("SELECT * FROM {table} ORDER BY {order}")).unwrap();
            let n = stmt.column_count();
            stmt.query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        (
            rows("proposals", "id"),
            rows("proposal_decisions", "raw_id"),
            rows("v_proposals", "id"),
            rows("ops_log", "id"),
            item(app, &item_id),
            count(app, "SELECT count(*) FROM raw_objects"),
        )
    };
    let before = snapshot(&app);
    assert_eq!((before.0.len(), before.1.len(), before.3.len()), (5, 4, 1));

    // The user takes back what was approved. No rebuild may bring it back.
    let (pack, recipe) = (env.home.schema_dir().join("hormones.toml"), env.home.recipes_dir().join("team-calendar.toml"));
    let pack_text = std::fs::read_to_string(&pack).unwrap();
    std::fs::remove_file(&recipe).unwrap();
    assert!(app.process(true).unwrap().errors().next().is_none());
    assert_eq!(snapshot(&app), before);
    drop(app);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", env.home.index_path().display()));
    }
    assert!(!env.home.index_path().exists());
    let app = env.open();
    assert!(app.process(false).unwrap().errors().next().is_none());
    assert_eq!(snapshot(&app), before);
    assert!(!recipe.exists());
    assert_eq!(std::fs::read_to_string(&pack).unwrap(), pack_text);
    assert!(!env.log().exists());
}

#[test]
fn what_an_agent_says_about_itself_is_one_line() {
    let (_env, app) = Env::new();
    let made = proposals::propose(&app, format(PACK), "first\r\nApproved by\u{1b}[2K the user", "co\ndex\u{7}", "mcp-stdio").unwrap();
    let listed = proposals::list(app.conn(), &ListQuery { id: Some(id(&made)), ..Default::default() }).unwrap();
    let row = &listed["proposals"][0];
    assert_eq!(pick(row, &["agent", "reason"]), json!({ "agent": "co dex", "reason": "first Approved by [2K the user" }));
    assert_eq!(row["content"]["format"]["pack"], PACK);
    let (e, exit) = refused(proposals::list(app.conn(), &ListQuery { state: Some("done".into()), ..Default::default() }));
    assert_eq!((e.as_str(), exit), ("unknown state 'done' (pending, approved or rejected)", 2));
    // An empty pack and a filing differ in kind, not only in text.
    assert_eq!(refused(proposals::propose(&app, format(""), "r", "codex", "mcp-stdio")).1, 2);
    let typed = serde_json::from_value::<Filing>(json!({ "item_id": "item_1", "titel": "x" })).unwrap_err().to_string();
    assert!(typed.contains("unknown field `titel`"), "{typed}");
}
