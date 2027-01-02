//! Google as the one who says who somebody is: the authorization address,
//! the code exchange, and what an ID token must say.
//!
//! The ID token is read from Google's token endpoint over TLS and from
//! nowhere else. OpenID Connect (Core, 3.1.3.7) lets that connection stand in
//! for checking the signature, so this must never be used on a token that a
//! client sent. Everything else in it is checked here.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::Home;
use crate::crypto::{random_bytes, SubKeys};
use crate::error::{denied, invalid};
use crate::sync::secrets::{Secret, SecretStore};

const AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const ISSUERS: [&str; 2] = ["https://accounts.google.com", "accounts.google.com"];
const SECRET_NAME: &str = "google-client-secret";
const TIMEOUT_SECS: &str = "20";
const MAX_ANSWER_BYTES: &str = "262144";
/// How far this machine's clock may be behind or ahead of Google's.
const LEEWAY_SECS: i64 = 120;

/// The OAuth client of this home and who may enter (`[auth.google]`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoogleConfig {
    pub client_id: String,
    /// Exact addresses. Empty admits nobody.
    #[serde(default)]
    pub allowed_emails: Vec<String>,
    /// For tests: a stand-in for Google on this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
}

impl GoogleConfig {
    pub fn admits(&self, email: &str) -> bool {
        self.allowed_emails.iter().any(|e| !e.trim().is_empty() && e.trim().eq_ignore_ascii_case(email))
    }

    fn check(&self) -> Result<()> {
        let id = &self.client_id;
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
        if !id.ends_with(".apps.googleusercontent.com") || !id.chars().all(plain) {
            return Err(invalid(format!("[auth.google] client_id '{id}' must end in .apps.googleusercontent.com")));
        }
        if let Some(bad) = self.allowed_emails.iter().find(|e| !e.contains('@') || e.contains('*')) {
            return Err(invalid(format!("[auth.google] allowed_emails: '{bad}' is not an address (patterns are not supported)")));
        }
        match (&self.authorize_url, &self.token_url) {
            (None, None) => Ok(()),
            (Some(a), Some(t)) if is_loopback_http(a) && is_loopback_http(t) => Ok(()),
            _ => Err(invalid(
                "[auth.google] authorize_url and token_url are for tests: set both, to http:// on 127.0.0.1, or neither",
            )),
        }
    }
}

fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://127.0.0.1:") else { return false };
    let (port, path) = rest.split_once('/').unwrap_or((rest, ""));
    port.parse::<u16>().is_ok() && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'))
}

/// The client secret, sealed in a file of its own. `sync-secrets.json` would
/// be wrong for it: a sync recipe can name any secret in there, and an agent
/// can propose a recipe.
pub fn secret_store(home: &Home, keys: &SubKeys) -> SecretStore {
    SecretStore::open_as(home, keys, "auth-secrets.json", b"mirrorself/v1/auth-secrets")
}

pub fn set_client_secret(home: &Home, keys: &SubKeys, value: &str) -> Result<()> {
    secret_store(home, keys).set(SECRET_NAME, value)
}

pub fn has_client_secret(home: &Home, keys: &SubKeys) -> Result<bool> {
    Ok(secret_store(home, keys).names()?.iter().any(|n| n == SECRET_NAME))
}

/// Somebody Google vouched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Lower case.
    pub email: String,
    /// Google's permanent id for the account.
    pub sub: String,
}

/// What must be known when a browser comes back from Google. The nonce and the
/// verifier are secret: whoever holds an attempt keeps it sealed.
#[derive(Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub state: String,
    nonce: String,
    verifier: String,
    redirect_uri: String,
}

pub struct Google {
    config: GoogleConfig,
    secret: Secret,
}

impl Google {
    /// `None` when sign-in is not set up. A wrong setting is an error; a
    /// missing secret is a warning to the one who reads the log.
    pub fn from_config(config: Option<&GoogleConfig>, home: &Home, keys: &SubKeys) -> Result<Option<Self>> {
        let Some(config) = config else { return Ok(None) };
        config.check()?;
        if !has_client_secret(home, keys)? {
            eprintln!("warning: Google sign-in is off: run `mirrorself auth google set-secret`, then restart");
            return Ok(None);
        }
        if config.allowed_emails.is_empty() {
            eprintln!("warning: [auth.google] allowed_emails is empty, so nobody can sign in with Google");
        }
        let secret = secret_store(home, keys).get(SECRET_NAME).context("reading the Google client secret")?;
        Ok(Some(Self { config: config.clone(), secret }))
    }

    /// A new attempt and the address at Google to send the browser to.
    pub fn begin(&self, redirect_uri: &str) -> (Attempt, String) {
        let attempt = Attempt {
            state: random_token(),
            nonce: random_token(),
            verifier: random_token(),
            redirect_uri: redirect_uri.to_string(),
        };
        let query = form(&[
            ("client_id", &self.config.client_id),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("scope", "openid email"),
            ("state", &attempt.state),
            ("nonce", &attempt.nonce),
            ("code_challenge", &s256(&attempt.verifier)),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ]);
        let base = self.config.authorize_url.as_deref().unwrap_or(AUTHORIZE_URL);
        (attempt, format!("{base}?{query}"))
    }

    /// Trades Google's code for the identity. Blocks on the network.
    pub fn finish(&self, attempt: &Attempt, code: &str) -> Result<Identity> {
        let body = form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &self.config.client_id),
            ("client_secret", self.secret.expose()),
            ("redirect_uri", &attempt.redirect_uri),
            ("code_verifier", &attempt.verifier),
        ]);
        let (status, answer) = post(self.config.token_url.as_deref(), &body)?;
        let answer: Value = serde_json::from_slice(&answer).context("Google's token endpoint did not answer with JSON")?;
        if status != 200 {
            // `error` is a fixed word such as invalid_client; the rest of
            // the answer is not repeated.
            let word: String = answer["error"].as_str().unwrap_or("no reason given").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
            bail!("Google refused the code exchange ({status}, {word})");
        }
        let token = answer["id_token"].as_str().ok_or_else(|| anyhow!("Google's answer holds no ID token"))?;
        identity(&claims(token)?, &self.config.client_id, &attempt.nonce, chrono::Utc::now().timestamp())
    }
}

/// The payload of an ID token. Its signature is not looked at; see the
/// module's first lines.
fn claims(token: &str) -> Result<Value> {
    let parts: Vec<&str> = token.split('.').collect();
    let [_, payload, _] = parts[..] else { bail!("the ID token is malformed") };
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).map_err(|_| anyhow!("the ID token is malformed"))?;
    serde_json::from_slice(&bytes).context("the ID token is malformed")
}

fn identity(claims: &Value, client_id: &str, nonce: &str, now: i64) -> Result<Identity> {
    let text = |k: &str| claims[k].as_str().unwrap_or_default();
    if !ISSUERS.contains(&text("iss")) {
        bail!("the ID token is not from Google");
    }
    if text("aud") != client_id || !(claims["azp"].is_null() || text("azp") == client_id) {
        bail!("the ID token is for another client");
    }
    if text("nonce") != nonce {
        bail!("the ID token belongs to another sign-in");
    }
    let time = |k: &str| claims[k].as_i64().ok_or_else(|| anyhow!("the ID token has no {k}"));
    if time("exp")? + LEEWAY_SECS <= now || time("iat")? - LEEWAY_SECS > now {
        bail!("the ID token is not valid now; is this machine's clock right?");
    }
    if claims["email_verified"] != Value::Bool(true) {
        return Err(denied("Google has not verified this account's address"));
    }
    let (email, sub) = (text("email").to_ascii_lowercase(), text("sub").to_string());
    if sub.is_empty() || !email.contains('@') {
        bail!("the ID token names nobody");
    }
    Ok(Identity { email, sub })
}

/// Sent with the system `curl`, like the other `https://` calls of this
/// program. The body, which holds the secret and the code, goes in on stdin:
/// it is never in the arguments, a file or an error.
fn post(test_url: Option<&str>, body: &str) -> Result<(u16, Vec<u8>)> {
    // `--disable` comes first: nothing in a ~/.curlrc applies.
    let mut cmd = Command::new("curl");
    cmd.args(["--disable", "--silent", "--show-error", "--request", "POST", "--max-time", TIMEOUT_SECS, "--max-filesize", MAX_ANSWER_BYTES])
        .args(["--proto", if test_url.is_some() { "=http" } else { "=https" }]);
    if test_url.is_some() {
        cmd.args(["--noproxy", "*"]);
    }
    let mut child = cmd
        .args(["--header", "Content-Type: application/x-www-form-urlencoded", "--header", "Accept: application/json"])
        .args(["--data-binary", "@-", "--write-out", "\n%{http_code}", "--url", test_url.unwrap_or(TOKEN_URL)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running curl to reach Google (is curl installed?)")?;
    child.stdin.take().expect("piped").write_all(body.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!("could not reach Google: {}", crate::importers::files::clean_line(&why, 300));
    }
    let split = out.stdout.iter().rposition(|&b| b == b'\n').ok_or_else(|| anyhow!("curl gave no status"))?;
    let status = std::str::from_utf8(&out.stdout[split + 1..])?.trim().parse().context("curl gave no status")?;
    Ok((status, out.stdout[..split].to_vec()))
}

/// 256 random bits, base64url: a state, a nonce, a PKCE verifier or a code.
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// The PKCE challenge of a verifier (RFC 7636, S256).
pub fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// `application/x-www-form-urlencoded`, which is also a URL's query.
pub fn form(pairs: &[(&str, &str)]) -> String {
    let encode = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CLIENT: &str = "me.apps.googleusercontent.com";
    const NOW: i64 = 1_800_000_000;

    fn good() -> Value {
        json!({ "iss": "https://accounts.google.com", "aud": CLIENT, "azp": CLIENT, "nonce": "n", "iat": NOW - 1, "exp": NOW + 3600,
                "email": "Owner@Example.com", "email_verified": true, "sub": "123" })
    }

    #[test]
    fn a_good_id_token_names_somebody() {
        let who = identity(&good(), CLIENT, "n", NOW).unwrap();
        assert_eq!(who, Identity { email: "owner@example.com".into(), sub: "123".into() });
        let mut c = good();
        c["iss"] = json!("accounts.google.com");
        c.as_object_mut().unwrap().remove("azp");
        assert!(identity(&c, CLIENT, "n", NOW).is_ok());
    }

    #[test]
    fn every_claim_is_checked() {
        for (key, bad) in [
            ("iss", json!("https://accounts.google.com.evil.test")),
            ("iss", Value::Null),
            ("aud", json!("other.apps.googleusercontent.com")),
            ("aud", json!([CLIENT, "other"])),
            ("azp", json!("other.apps.googleusercontent.com")),
            ("nonce", json!("another")),
            ("nonce", Value::Null),
            ("exp", json!(NOW - LEEWAY_SECS)),
            ("exp", Value::Null),
            ("iat", json!(NOW + 3600)),
            ("email_verified", json!(false)),
            ("email_verified", json!("true")),
            ("email_verified", Value::Null),
            ("email", json!("")),
            ("sub", json!("")),
            ("sub", Value::Null),
        ] {
            let mut c = good();
            c[key] = bad.clone();
            assert!(identity(&c, CLIENT, "n", NOW).is_err(), "{key} = {bad}");
        }
    }

    #[test]
    fn a_malformed_token_is_an_error() {
        for bad in ["", "a", "a.b", "a.b.c.d", "a.!!.c", "a.e30"] {
            assert!(claims(bad).is_err(), "{bad}");
        }
        assert_eq!(claims("x.e30.y").unwrap(), json!({}));
        assert_eq!(claims("x.e30=.y").unwrap(), json!({}));
    }

    #[test]
    fn settings_are_checked() {
        let cfg = |id: &str, emails: &[&str], a: Option<&str>, t: Option<&str>| GoogleConfig {
            client_id: id.into(),
            allowed_emails: emails.iter().map(|e| e.to_string()).collect(),
            authorize_url: a.map(Into::into),
            token_url: t.map(Into::into),
        };
        assert!(cfg(CLIENT, &["a@example.com"], None, None).check().is_ok());
        assert!(cfg(CLIENT, &[], Some("http://127.0.0.1:1/a"), Some("http://127.0.0.1:1/token")).check().is_ok());
        for bad in [
            cfg("me", &[], None, None),
            cfg("x&y.apps.googleusercontent.com", &[], None, None),
            cfg(CLIENT, &["*@example.com"], None, None),
            cfg(CLIENT, &["example.com"], None, None),
            cfg(CLIENT, &[], Some("http://127.0.0.1:1/a"), None),
            cfg(CLIENT, &[], Some("https://evil.test/a"), Some("https://evil.test/t")),
            cfg(CLIENT, &[], Some("http://127.0.0.1:1/a"), Some("http://127.0.0.1.evil.test/t")),
            cfg(CLIENT, &[], Some("http://127.0.0.1:1@evil.test/"), Some("http://127.0.0.1:1/t")),
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn addresses_match_exactly_but_for_case() {
        let g = GoogleConfig { client_id: CLIENT.into(), allowed_emails: vec![" Me@Example.com ".into(), "".into()], authorize_url: None, token_url: None };
        assert!(g.admits("me@example.com"));
        for other in ["", " ", "e@example.com", "me@example.com.evil.test", "me+x@example.com"] {
            assert!(!g.admits(other), "{other}");
        }
    }

    #[test]
    fn pkce_and_form_encoding() {
        // RFC 7636, appendix B.
        assert_eq!(s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(random_token().len(), 43);
        assert_eq!(form(&[("a b", "1&2=3"), ("é", "~x_y-z.")]), "a%20b=1%262%3D3&%C3%A9=~x_y-z.");
    }
}
