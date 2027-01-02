//! `mirrorself auth`: Google sign-in and the sessions it starts
//! (docs/google-sign-in.md).

use anyhow::{Context, Result};
use chrono::Utc;
use clap::Subcommand;
use mirrorself_core::auth::{google, stamp, SessionStore};
use mirrorself_core::error::{invalid, not_found};
use mirrorself_core::App;
use serde_json::{json, Value};

use crate::cmd_sync::read_stdin_secret;
use crate::render::{plain, Out};

#[derive(Subcommand)]
pub enum AuthCmd {
    /// Google sign-in for this home
    #[command(subcommand)]
    Google(GoogleCmd),
    /// Who is signed in, and on what
    Sessions,
    /// End a session, or all of them; a running server obeys at once
    Revoke {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
pub enum GoogleCmd {
    /// What is set up, what is missing, and the redirect addresses to register at Google
    Status,
    /// Store the OAuth client's secret, read from stdin (or from an environment variable)
    SetSecret {
        /// Read the value from this environment variable instead of stdin
        #[arg(long, value_name = "VAR")]
        from_env: Option<String>,
    },
}

pub fn run(app: &App, cmd: AuthCmd, out: Out<'_>) -> Result<()> {
    let keys = app.vault().subkeys();
    let store = SessionStore::new(app.home(), app.config().auth.clone());
    match cmd {
        AuthCmd::Google(GoogleCmd::Status) => {
            let config = &app.config().auth.google;
            let server = &app.config().server;
            let mut redirects: Vec<String> = Vec::new();
            redirects.extend(server.public_url.as_ref().map(|u| format!("{}/auth/google/callback", u.trim_end_matches('/'))));
            redirects.push(format!("http://{}/auth/google/callback", server.addr));
            out(
                json!({
                    "client_id": config.as_ref().map(|g| &g.client_id),
                    "secret_stored": google::has_client_secret(app.home(), keys)?,
                    "allowed_emails": config.as_ref().map(|g| g.allowed_emails.clone()).unwrap_or_default(),
                    "redirect_uris": redirects,
                }),
                render_status,
            );
        }
        AuthCmd::Google(GoogleCmd::SetSecret { from_env }) => {
            let value = match from_env {
                Some(var) => std::env::var(&var).with_context(|| format!("environment variable {var} is not set"))?,
                None => read_stdin_secret()?,
            };
            google::set_client_secret(app.home(), keys, value.trim())?;
            out(json!({ "stored": true }), |_| "Stored the Google client secret (encrypted). Restart `mirrorself serve` to use it.\n".into());
        }
        AuthCmd::Sessions => {
            let sessions: Vec<Value> = store
                .on_file(Utc::now())?
                .iter()
                .map(|(s, standing)| {
                    json!({
                        "standing": standing.as_str(),
                        "session_id": s.id, "email": s.email, "client": s.client, "device": s.device,
                        "created_at": stamp(s.created_at), "last_used_at": stamp(s.last_used_at),
                        "expires_at": stamp(store.expires_at(s)),
                    })
                })
                .collect();
            out(json!({ "count": sessions.len(), "sessions": sessions }), render_sessions);
        }
        AuthCmd::Revoke { id, all } => {
            let ended = match (id, all) {
                (_, true) => store.end_all(Utc::now())?,
                (Some(id), false) if store.end(&id, Utc::now())? => 1,
                (Some(id), false) => return Err(not_found(format!("there is no session '{}'", plain(&id)))),
                (None, false) => return Err(invalid("name a session or pass --all")),
            };
            out(json!({ "ended": ended }), |v| format!("Ended {} session(s).\n", v["ended"]));
        }
    }
    Ok(())
}

fn render_status(v: &Value) -> String {
    let list = |k: &str| -> Vec<String> { v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(plain).collect() };
    let emails = list("allowed_emails");
    let mut s = format!(
        "Client id:       {}\nClient secret:   {}\nAllowed:         {}\n",
        v["client_id"].as_str().map_or("not set ([auth.google] client_id in mirrorself.toml)".into(), plain),
        if v["secret_stored"] == true { "stored" } else { "not set (mirrorself auth google set-secret)" },
        if emails.is_empty() { "nobody ([auth.google] allowed_emails)".into() } else { emails.join(", ") },
    );
    s.push_str("Authorized redirect URIs to register for the client at Google:\n");
    for uri in list("redirect_uris") {
        s.push_str(&format!("  {uri}\n"));
    }
    s
}

fn render_sessions(v: &Value) -> String {
    let sessions = v["sessions"].as_array().map(Vec::as_slice).unwrap_or_default();
    if sessions.is_empty() {
        return "Nobody is signed in.\n".into();
    }
    let text = |s: &Value, k: &str| plain(s[k].as_str().unwrap_or_default());
    sessions
        .iter()
        .map(|s| {
            let ends = match s["standing"].as_str() {
                Some("expired") => "has ended".into(),
                Some("not_allowed") => "NO LONGER ALLOWED: ends when `mirrorself serve` restarts, or with `auth revoke`".into(),
                _ => format!("ends {} without use", text(s, "expires_at")),
            };
            format!(
                "{}  {:<8} {}  {}\n              last used {}, {ends}\n",
                text(s, "session_id"), text(s, "client"), text(s, "email"), text(s, "device"), text(s, "last_used_at"),
            )
        })
        .collect()
}
