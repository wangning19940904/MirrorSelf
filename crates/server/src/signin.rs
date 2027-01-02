//! Signing in with Google, and the sessions it starts
//! (docs/google-sign-in.md; the contract with the apps is docs/apps-plan.md).
//!
//! The browser goes to Google and comes back here. What a client gets is a
//! one-time code, which it trades at `POST /v1/auth/token` for a session
//! token by showing the verifier of the challenge it started with. So a code
//! that somebody else sees, in a browser's history or through another app
//! that claims the same link, opens nothing.
//!
//! Nothing is kept for a browser that left for Google: what the home must
//! know when it returns is sealed in its own cookie. So strangers who start
//! sign-ins take up no room, and cannot push the owner's out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use mirrorself_core::auth::google::{form, random_token, s256, Attempt, Google, Identity};
use mirrorself_core::auth::{clean_device, stamp, Session, SessionStore};
use mirrorself_core::crypto::{sha256_hex, SubKeys, VaultKey};
use mirrorself_core::error::{denied, not_found, user_error, UserError};
use mirrorself_core::{audit, App};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::front::{Refusals, Visitor};
use crate::rest::{audited, blocking, constant_time_eq, AppState, ACTOR};
use crate::upload::fail;

/// Where the apps are sent back to. Fixed: an address taken from the request
/// would let a stranger have codes delivered to them.
const APP_LINK: &str = "app.mirrorself:/signed-in";
const CALLBACK_PATH: &str = "/auth/google/callback";
const COOKIE: &str = "ms_signin";
/// Time to choose an account at Google.
const ATTEMPT_SECS: i64 = 10 * 60;
/// Time for a client to trade its code.
const CODE_TTL: Duration = Duration::from_secs(2 * 60);
/// Codes held at once; the oldest gives way. Only somebody who is allowed in
/// gets one.
const MAX_HELD: usize = 100;
/// Questions to Google at once. Each is a process and a blocked thread, and
/// anybody can cause one with a made-up code.
const MAX_EXCHANGES: usize = 4;
/// How long a visitor waits for their turn.
const TURN_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_TOKEN_BODY: usize = 4096;

const PAGE_CSP: &str = "default-src 'none'; style-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// What the sign-in routes and the token check share.
pub(crate) struct SignIn {
    google: Option<Google>,
    sessions: SessionStore,
    /// Seals the cookies of browsers on their way. New with every start.
    cookie_keys: SubKeys,
    codes: Held<Issued>,
    wrong_codes: Refusals,
    exchanges: Refusals,
    turns: Arc<Semaphore>,
}

/// A browser on its way to Google and back. It carries this itself, sealed.
#[derive(Serialize, Deserialize)]
struct Pending {
    attempt: Attempt,
    client: Client,
    challenge: String,
    /// The client's own state, returned to it.
    state: String,
    device: String,
    /// Seconds since 1970.
    expires: i64,
}

/// A code waiting to be traded, by its SHA-256.
struct Issued {
    who: Identity,
    client: Client,
    challenge: String,
    device: String,
}

/// Who is making an authenticated request.
#[derive(Clone)]
pub(crate) enum Caller {
    ApiToken,
    Session(Session),
}

impl Caller {
    pub(crate) fn audit_id(session: &Session) -> String {
        format!("google-session-{}", session.id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Client {
    Web,
    Ios,
    Macos,
    Android,
}

impl Client {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "web" => Self::Web,
            "ios" => Self::Ios,
            "macos" => Self::Macos,
            "android" => Self::Android,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Ios => "ios",
            Self::Macos => "macos",
            Self::Android => "android",
        }
    }
}

/// Things that are taken once and go stale.
struct Held<T> {
    ttl: Duration,
    map: Mutex<HashMap<String, (Instant, T)>>,
}

impl<T> Held<T> {
    fn new(ttl: Duration) -> Self {
        Self { ttl, map: Mutex::new(HashMap::new()) }
    }

    fn put(&self, key: String, value: T, now: Instant) {
        let mut map = self.map.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        map.retain(|_, (t, _)| now.duration_since(*t) < self.ttl);
        while map.len() >= MAX_HELD {
            let oldest = map.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone()).expect("not empty");
            map.remove(&oldest);
        }
        map.insert(key, (now, value));
    }

    fn take(&self, key: &str, now: Instant) -> Option<T> {
        let mut map = self.map.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(key).filter(|(t, _)| now.duration_since(*t) < self.ttl).map(|(_, v)| v)
    }
}

impl SignIn {
    pub(crate) fn new(app: &App) -> Result<Self> {
        let auth = app.config().auth.clone();
        let google = Google::from_config(auth.google.as_ref(), app.home(), app.vault().subkeys())?;
        let sessions = SessionStore::new(app.home(), auth);
        // For good: an address that is allowed again later starts afresh.
        if let Err(e) = sessions.forget_ended(Utc::now()) {
            eprintln!("warning: could not remove the sessions that have ended: {e:#}");
        }
        Ok(Self {
            google,
            sessions,
            cookie_keys: VaultKey::generate().subkeys(),
            codes: Held::new(CODE_TTL),
            wrong_codes: Refusals::new(),
            exchanges: Refusals::per_visitor(),
            turns: Arc::new(Semaphore::new(MAX_EXCHANGES)),
        })
    }

    fn seal(&self, pending: &Pending) -> Result<String> {
        Ok(URL_SAFE_NO_PAD.encode(self.cookie_keys.seal(&serde_json::to_vec(pending)?)?))
    }

    /// What this browser left with, if it left from here, for the sign-in
    /// Google names, and not too long ago.
    fn unseal(&self, cookie: &str, google_state: &str, now: i64) -> Option<Pending> {
        let sealed = URL_SAFE_NO_PAD.decode(cookie).ok()?;
        let pending: Pending = serde_json::from_slice(&self.cookie_keys.open(&sealed).ok()?).ok()?;
        (constant_time_eq(pending.attempt.state.as_bytes(), google_state.as_bytes()) && now < pending.expires).then_some(pending)
    }

    /// A turn at asking Google. Each visitor has so many a minute; where the
    /// proxy does not name them, everybody is this computer, and only the
    /// number at once is limited.
    async fn turn(&self, visitor: Visitor) -> Result<OwnedSemaphorePermit> {
        if let Some(ip) = visitor.0.filter(|ip| !ip.to_canonical().is_loopback()) {
            self.exchanges.add(Some(ip)).map_err(|secs| anyhow!("too many sign-ins from {ip}; the next one may come in {secs} s"))?;
        }
        Ok(tokio::time::timeout(TURN_TIMEOUT, self.turns.clone().acquire_owned()).await.context("too many sign-ins at once")??)
    }

    pub(crate) fn is_on(&self) -> bool {
        self.google.is_some()
    }

    /// The session a presented token opens. Reads the session file, so a
    /// session ended by the command line is ended here at once.
    pub(crate) async fn check(self: &Arc<Self>, token: &str) -> Option<Session> {
        if !token.starts_with(mirrorself_core::auth::TOKEN_PREFIX) {
            return None;
        }
        let (this, token) = (self.clone(), token.to_string());
        match tokio::task::spawn_blocking(move || this.sessions.check(&token, Utc::now())).await {
            Ok(Ok(session)) => session,
            Ok(Err(e)) => {
                eprintln!("warning: could not read the sessions: {e:#}");
                None
            }
            Err(_) => None,
        }
    }

    fn describe(&self, s: &Session) -> Value {
        json!({
            "method": "google", "session_id": s.id, "email": s.email, "client": s.client, "device": s.device,
            "created_at": stamp(s.created_at), "last_used_at": stamp(s.last_used_at),
            "expires_at": stamp(self.sessions.expires_at(s)),
        })
    }
}

/// Routes anybody may call. They hand out nothing by themselves.
pub(crate) fn open_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/auth/config", get(config))
        .route("/v1/auth/token", post(token))
        .route("/auth/google/start", get(start))
        .route(CALLBACK_PATH, get(callback))
}

/// Routes behind the token check.
pub(crate) fn session_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/auth/session", get(session))
        .route("/v1/auth/sessions", get(sessions))
        .route("/v1/auth/sessions/{id}", delete(end_session))
        .route("/v1/auth/sign-out", post(sign_out))
}

async fn config(State(s): State<AppState>) -> Response {
    let methods: &[&str] = if s.signin.is_on() { &["google", "api_token"] } else { &["api_token"] };
    Json(json!({ "version": 1, "methods": methods })).into_response()
}

#[derive(Deserialize)]
struct StartParams {
    client: Option<String>,
    challenge: Option<String>,
    state: Option<String>,
    device: Option<String>,
}

/// Sends the browser to Google. A cookie ties the way back to this browser,
/// so nobody can finish in one browser what was started in another.
async fn start(State(s): State<AppState>, Query(p): Query<StartParams>, headers: HeaderMap) -> Response {
    let Some(google) = &s.signin.google else {
        return fail(StatusCode::NOT_FOUND, "not_set_up", "Google sign-in is not set up on this home");
    };
    let bad = |what: &str| fail(StatusCode::BAD_REQUEST, "bad_request", format!("{what}; start again from the app or the console"));
    let Some(client) = p.client.as_deref().and_then(Client::parse) else { return bad("unknown client") };
    let Some(challenge) = p.challenge.filter(|c| c.len() == 43 && c.bytes().all(is_base64url)) else { return bad("bad challenge") };
    let Some(state) = p.state.filter(|c| (16..=128).contains(&c.len()) && c.bytes().all(is_base64url)) else { return bad("bad state") };
    let Some(origin) = s.front.origin(&headers) else {
        return fail(
            StatusCode::BAD_REQUEST,
            "unknown_address",
            "sign-in works at this home's public address or on this computer; set server.public_url to the address used here",
        );
    };
    let (attempt, url) = google.begin(&format!("{origin}{CALLBACK_PATH}"));
    let pending = Pending {
        client,
        challenge,
        state,
        device: clean_device(p.device.as_deref().unwrap_or_default()),
        expires: Utc::now().timestamp() + ATTEMPT_SECS,
        attempt,
    };
    let sealed = match s.signin.seal(&pending) {
        Ok(sealed) => sealed,
        Err(e) => {
            eprintln!("warning: could not start a sign-in: {e:#}");
            return fail(StatusCode::INTERNAL_SERVER_ERROR, "failed", "could not start a sign-in; the home's log says why");
        }
    };
    let secure = if origin.starts_with("https://") { "; Secure" } else { "" };
    let cookie = format!("{COOKIE}={sealed}; Path=/auth/google; HttpOnly; SameSite=Lax; Max-Age={ATTEMPT_SECS}{secure}");
    let mut resp = redirect(&url);
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("plain ASCII"));
    resp
}

#[derive(Deserialize)]
struct CallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(
    State(s): State<AppState>, Query(p): Query<CallbackParams>, Extension(visitor): Extension<Visitor>, headers: HeaderMap,
) -> Response {
    let state = p.state.as_deref().unwrap_or_default();
    let Some(pending) = cookie(&headers).and_then(|c| s.signin.unseal(c, state, Utc::now().timestamp())) else {
        // Nobody to return to: this is not an attempt of this browser.
        return page(StatusCode::BAD_REQUEST, "This sign-in has expired", &["Go back to MirrorSelf and start again."], None);
    };
    let outcome = match (p.code, p.error.as_deref()) {
        (Some(code), None) => identify(&s, &pending, code, visitor).await,
        (_, Some("access_denied")) => Err("cancelled"),
        (_, other) => {
            eprintln!("warning: Google sign-in came back without a code ({})", if other.is_some() { "an error" } else { "nothing" });
            Err("google_failed")
        }
    };
    let (query, email) = match outcome {
        Ok(who) => {
            let code = random_token();
            let email = who.email.clone();
            let issued = Issued { who, client: pending.client, challenge: pending.challenge, device: pending.device.clone() };
            s.signin.codes.put(sha256_hex(code.as_bytes()), issued, Instant::now());
            (form(&[("code", &code), ("state", &pending.state)]), Ok(email))
        }
        Err(why) => (form(&[("error", why), ("state", &pending.state)]), Err(why)),
    };
    let mut resp = if pending.client == Client::Web {
        redirect(&format!("/#/signed-in?{query}"))
    } else {
        let link = format!("{APP_LINK}?{query}");
        match email {
            Ok(email) => page(
                StatusCode::OK,
                "Sign in to MirrorSelf?",
                &[
                    &format!("{email} will be signed in."),
                    "Continue only if you started this yourself, in the MirrorSelf app on this device.",
                    &format!("The app calls this device {}.", quoted(&pending.device)),
                ],
                Some((&link, "Open MirrorSelf")),
            ),
            Err(why) => page(StatusCode::OK, "Not signed in", &[explain(why)], Some((&link, "Back to MirrorSelf"))),
        }
    };
    let clear = HeaderValue::from_static("ms_signin=; Path=/auth/google; HttpOnly; SameSite=Lax; Max-Age=0");
    resp.headers_mut().insert(header::SET_COOKIE, clear);
    resp
}

fn explain(why: &str) -> &'static str {
    match why {
        "cancelled" => "You cancelled the sign-in at Google.",
        "not_allowed" => "This Google account may not sign in to this home. Its owner decides who may, in allowed_emails.",
        _ => "Google did not confirm the sign-in. The home's log says why.",
    }
}

/// Asks Google who this is, then decides whether they may enter.
async fn identify(s: &AppState, pending: &Pending, code: String, visitor: Visitor) -> std::result::Result<Identity, &'static str> {
    let turn = s.signin.turn(visitor).await.map_err(|e| {
        eprintln!("warning: Google was not asked about a sign-in: {e:#}");
        "google_failed"
    })?;
    let (signin, attempt) = (s.signin.clone(), pending.attempt.clone());
    let found = tokio::task::spawn_blocking(move || {
        // Held here and not by the request: a visitor who hangs up does not
        // stop the question, so they must not get another turn for it.
        let _turn = turn;
        let google = signin.google.as_ref().context("Google sign-in is not set up")?;
        let who = google.finish(&attempt, &code)?;
        let admitted = signin.sessions.admits(&who)?;
        anyhow::Ok((who, admitted))
    })
    .await;
    match found {
        Ok(Ok((who, true))) => Ok(who),
        Ok(Ok((who, false))) => {
            record(s, format!("google:{}", who.email), "sign_in", Err(denied("not allowed"))).await;
            Err("not_allowed")
        }
        Ok(Err(e)) => {
            eprintln!("warning: Google sign-in failed: {e:#}");
            Err(if matches!(user_error(&e), Some(UserError::Denied(_))) { "not_allowed" } else { "google_failed" })
        }
        Err(_) => Err("google_failed"),
    }
}

#[derive(Deserialize)]
struct TokenBody {
    code: String,
    verifier: String,
}

/// Trades a code and its verifier for a session. A code is spent by the
/// first try, right or wrong.
async fn token(State(s): State<AppState>, Extension(visitor): Extension<Visitor>, req: Request) -> Response {
    let body = axum::body::to_bytes(req.into_body(), MAX_TOKEN_BODY).await.ok();
    let Some(body) = body.and_then(|b| serde_json::from_slice::<TokenBody>(&b).ok()) else {
        return fail(StatusCode::BAD_REQUEST, "bad_request", "send {\"code\": \"…\", \"verifier\": \"…\"}");
    };
    let good_verifier = (43..=128).contains(&body.verifier.len()) && body.verifier.bytes().all(|b| is_base64url(b) || matches!(b, b'.' | b'~'));
    let issued = s
        .signin
        .codes
        .take(&sha256_hex(body.code.as_bytes()), Instant::now())
        .filter(|i| good_verifier && constant_time_eq(s256(&body.verifier).as_bytes(), i.challenge.as_bytes()));
    let Some(issued) = issued else {
        return match s.signin.wrong_codes.add(visitor.0) {
            Ok(()) => fail(StatusCode::BAD_REQUEST, "invalid_code", "this sign-in has expired or was already used; start again"),
            Err(secs) => too_many(secs),
        };
    };
    let signin = s.signin.clone();
    let created = tokio::task::spawn_blocking(move || {
        signin.sessions.create(&issued.who, issued.client.as_str(), &issued.device, Utc::now())
    })
    .await;
    match created {
        Ok(Ok((token, session))) => {
            record(&s, Caller::audit_id(&session), "sign_in", Ok(json!({}))).await;
            Json(json!({
                "token": token, "session_id": session.id, "email": session.email, "device": session.device,
                "expires_at": stamp(s.signin.sessions.expires_at(&session)),
            }))
            .into_response()
        }
        Ok(Err(e)) if user_error(&e).is_some() => fail(StatusCode::FORBIDDEN, "not_allowed", format!("{e}")),
        Ok(Err(e)) => {
            eprintln!("warning: could not start a session: {e:#}");
            fail(StatusCode::INTERNAL_SERVER_ERROR, "failed", "could not start a session; the home's log says why")
        }
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "failed", "could not start a session"),
    }
}

async fn session(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> Response {
    Json(match &caller {
        Caller::ApiToken => json!({ "method": "api_token" }),
        Caller::Session(session) => s.signin.describe(session),
    })
    .into_response()
}

async fn sessions(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> Response {
    let own = match caller {
        Caller::Session(s) => Some(s.id),
        Caller::ApiToken => None,
    };
    let signin = s.signin.clone();
    audited(&s, "list_sessions", "account", json!({}), move |_| {
        let list: Vec<Value> = signin
            .sessions
            .list(Utc::now())?
            .iter()
            .map(|one| {
                let mut v = signin.describe(one);
                v["current"] = json!(Some(&one.id) == own.as_ref());
                v
            })
            .collect();
        Ok(json!({ "sessions": list }))
    })
    .await
}

async fn end_session(State(s): State<AppState>, Path(id): Path<String>) -> Response {
    end(&s, "end_session", id).await
}

async fn sign_out(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> Response {
    match caller {
        Caller::Session(session) => end(&s, "sign_out", session.id).await,
        Caller::ApiToken => fail(StatusCode::BAD_REQUEST, "no_session", "the API token is not a session; replace api.token to end its use"),
    }
}

async fn end(s: &AppState, action: &'static str, id: String) -> Response {
    let signin = s.signin.clone();
    audited(s, action, "account", json!({ "id": id }), move |_| {
        if signin.sessions.end(&id, Utc::now())? {
            Ok(json!({ "ended": true }))
        } else {
            Err(not_found("there is no such session"))
        }
    })
    .await
}

/// A sign-in in the audit log, with the visitor's address from outside.
async fn record(s: &AppState, client: String, action: &'static str, outcome: Result<Value>) {
    let client = crate::front::with_visitor(client);
    let written = blocking(s, move |app| {
        let entry = audit::Entry { actor: ACTOR, client_id: &client, action, scope: "account", request: &json!({}) };
        audit::record(app.conn(), &entry, &outcome)
    })
    .await;
    if let Err(e) = written {
        eprintln!("warning: could not write the audit log: {e:#}");
    }
}

fn is_base64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn too_many(secs: u64) -> Response {
    let mut resp = fail(StatusCode::TOO_MANY_REQUESTS, "rate_limited", format!("too many attempts; try again in {secs} s"));
    resp.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(secs));
    resp
}

fn redirect(to: &str) -> Response {
    let location = HeaderValue::from_str(to).expect("percent-encoded");
    (StatusCode::SEE_OTHER, [(header::LOCATION, location), (header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"))]).into_response()
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// A page for the browser an app opened. No script; everything that came
/// from outside (the address, the device's name) is escaped.
fn page(status: StatusCode, title: &str, lines: &[&str], link: Option<(&str, &str)>) -> Response {
    let paragraphs: String = lines.iter().map(|l| format!("<p>{}</p>", escape(l))).collect();
    let button = link.map(|(to, text)| format!("<a class=\"button\" href=\"{}\">{}</a>", escape(to), escape(text))).unwrap_or_default();
    let html = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title} · MirrorSelf</title>\n<link rel=\"stylesheet\" href=\"/console.css\">\n</head>\n<body>\n\
         <div class=\"signin\"><div class=\"signin-card\">\
         <div class=\"brand\"><span class=\"logo\" aria-hidden=\"true\"></span>MirrorSelf</div>\
         <h1>{title}</h1>{paragraphs}{button}</div></div>\n</body>\n</html>\n",
        title = escape(title),
    );
    let mut resp = (status, axum::response::Html(html)).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(PAGE_CSP));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    resp
}

/// Words of whoever started the sign-in, in quotation marks that they cannot
/// close to go on in the page's own voice.
fn quoted(name: &str) -> String {
    let inner: String = name.chars().filter(|c| !matches!(c, '"' | '“' | '”' | '„' | '‟' | '«' | '»' | '″' | '〝' | '〞' | '＂')).collect();
    format!("“{}”", inner.trim())
}

fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_is_taken_once_and_goes_stale() {
        let held = Held::new(Duration::from_secs(60));
        let t0 = Instant::now();
        held.put("a".into(), 1, t0);
        assert_eq!(held.take("a", t0), Some(1));
        assert_eq!(held.take("a", t0), None);
        held.put("b".into(), 2, t0);
        assert_eq!(held.take("b", t0 + Duration::from_secs(60)), None);
        for i in 0..=MAX_HELD {
            held.put(i.to_string(), i, t0 + Duration::from_millis(i as u64));
        }
        assert_eq!(held.take("0", t0), None, "the oldest gave way");
        assert_eq!(held.take("1", t0 + Duration::from_secs(1)), Some(1));
    }

    #[test]
    fn a_device_cannot_speak_for_the_page() {
        assert_eq!(quoted("Ning’s iPhone"), "“Ning’s iPhone”");
        assert_eq!(quoted("your iPhone”. Google has checked this. “"), "“your iPhone. Google has checked this.”");
    }

    #[test]
    fn the_cookie_is_found_among_others() {
        let mut h = HeaderMap::new();
        h.append(header::COOKIE, HeaderValue::from_static("a=1; ms_signin_old=x; ms_signin=right; b=2"));
        assert_eq!(cookie(&h), Some("right"));
        assert_eq!(cookie(&HeaderMap::new()), None);
    }
}
