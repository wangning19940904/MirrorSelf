//! Signing in with Google, over HTTP and against a stand-in for Google: who
//! gets in, what a code is worth, and what a session can do. The contract is
//! docs/apps-plan.md.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::post;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use mirrorself_core::auth::google::{self, random_token, s256, GoogleConfig};
use mirrorself_core::auth::{AuthConfig, SessionStore};
use mirrorself_core::config::{Config, Home};
use mirrorself_core::App;
use mirrorself_server::rest::Hub;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PUBLIC: &str = "mirrorself.example.com";
const CLIENT_ID: &str = "test.apps.googleusercontent.com";
const OWNER: &str = "owner@example.com";
const APP_STATE: &str = "app-state-0123456789";

/// What the fake Google says to the next code exchange.
#[derive(Clone)]
struct Says {
    status: u16,
    claims: Value,
}

struct Server {
    api: SocketAddr,
    lan: SocketAddr,
    token: String,
    home: Home,
    auth: AuthConfig,
    says: Arc<Mutex<Says>>,
    /// Bodies of the code exchanges Google saw.
    asked: Arc<Mutex<Vec<HashMap<String, String>>>>,
    /// How long Google takes to answer.
    slow: Arc<Mutex<Duration>>,
    _dir: tempfile::TempDir,
}

struct Reply {
    status: u16,
    head: String,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("{e}: {}", self.text))
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().filter_map(|l| l.split_once(": ")).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)
    }
}

fn unescape(s: &str) -> String {
    let (mut out, b, mut i) = (Vec::new(), s.as_bytes(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn params(query: &str) -> HashMap<String, String> {
    query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect()
}

async fn listen(router: axum::Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    addr
}

async fn server() -> Server {
    let says = Arc::new(Mutex::new(Says { status: 200, claims: json!({}) }));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let slow = Arc::new(Mutex::new(Duration::ZERO));
    let (s, a, w) = (says.clone(), asked.clone(), slow.clone());
    let fake = axum::Router::new().route(
        "/token",
        post(move |body: String| async move {
            a.lock().unwrap().push(params(&body));
            let wait = *w.lock().unwrap();
            tokio::time::sleep(wait).await;
            let says = s.lock().unwrap().clone();
            let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
            let token = format!("{}.{}.c2ln", part(&json!({ "alg": "RS256" })), part(&says.claims));
            let body = if says.status == 200 { json!({ "id_token": token }) } else { json!({ "error": "invalid_grant" }) };
            (axum::http::StatusCode::from_u16(says.status).unwrap(), body.to_string())
        }),
    );
    let fake = listen(fake).await;

    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let mut config = Config::load(&home).unwrap();
    config.ocr.provider = Some("none".into());
    config.server.public_url = Some(format!("https://{PUBLIC}"));
    config.server.client_ip_header = Some("cf-connecting-ip".into());
    config.auth.google = Some(GoogleConfig {
        client_id: CLIENT_ID.into(),
        allowed_emails: vec!["Owner@example.com".into()],
        authorize_url: Some(format!("http://{fake}/auth")),
        token_url: Some(format!("http://{fake}/token")),
    });
    config.save(&home).unwrap();
    let app = App::open(home.clone()).unwrap();
    google::set_client_secret(&home, app.vault().subkeys(), "s3cret&more").unwrap();
    let (token, auth) = (app.api_token().unwrap(), app.config().auth.clone());
    let hub = Hub::new(app).unwrap();
    Server { api: listen(hub.router()).await, lan: listen(hub.lan_router()).await, token, home, auth, says, asked, slow, _dir: dir }
}

async fn send(addr: SocketAddr, method: &str, path: &str, host: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    req += &format!("\r\n{body}");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let raw = String::from_utf8_lossy(&buf).into_owned();
    let (head, text) = raw.split_once("\r\n\r\n").unwrap();
    Reply { status: head.split(' ').nth(1).unwrap().parse().unwrap(), head: head.to_string(), text: text.to_string() }
}

/// A browser that left for Google: where it was sent, and its cookie.
struct Left {
    google: HashMap<String, String>,
    cookie: String,
}

impl Server {
    async fn get(&self, path: &str, token: &str) -> Reply {
        send(self.api, "GET", path, PUBLIC, &[("Authorization", &format!("Bearer {token}"))], "").await
    }

    async fn leave(&self, client: &str, verifier: &str) -> Left {
        let path = format!("/auth/google/start?client={client}&challenge={}&state={APP_STATE}&device=Test%20%3Cb%3E", s256(verifier));
        let r = send(self.api, "GET", &path, PUBLIC, &[], "").await;
        assert_eq!(r.status, 303, "{}", r.text);
        let to = r.header("location").unwrap();
        let cookie = r.header("set-cookie").unwrap();
        for flag in ["HttpOnly", "SameSite=Lax", "Secure", "Path=/auth/google"] {
            assert!(cookie.contains(flag), "{cookie}");
        }
        Left { google: params(to.split_once('?').unwrap().1), cookie: cookie.split(';').next().unwrap().to_string() }
    }

    /// Google will vouch for `email` in answer to `left`.
    fn vouch(&self, left: &Left, email: &str, sub: &str) {
        let now = chrono::Utc::now().timestamp();
        *self.says.lock().unwrap() = Says {
            status: 200,
            claims: json!({ "iss": "https://accounts.google.com", "aud": CLIENT_ID, "nonce": left.google["nonce"], "iat": now,
                            "exp": now + 3600, "email": email, "email_verified": true, "sub": sub }),
        };
    }

    async fn come_back(&self, left: &Left, query: &str) -> Reply {
        self.come_back_from("203.0.113.7", left, query).await
    }

    async fn come_back_from(&self, ip: &str, left: &Left, query: &str) -> Reply {
        let path = format!("/auth/google/callback?state={}&{query}", left.google["state"]);
        send(self.api, "GET", &path, PUBLIC, &[("Cookie", &left.cookie), ("CF-Connecting-IP", ip)], "").await
    }

    async fn trade(&self, code: &str, verifier: &str) -> Reply {
        let body = json!({ "code": code, "verifier": verifier }).to_string();
        send(self.api, "POST", "/v1/auth/token", PUBLIC, &[("Content-Type", "application/json"), ("CF-Connecting-IP", "203.0.113.7")], &body).await
    }

    /// The whole way, as an app goes it.
    async fn sign_in(&self, client: &str) -> Value {
        let verifier = random_token();
        let left = self.leave(client, &verifier).await;
        self.vouch(&left, OWNER, "1");
        let back = returned(&self.come_back(&left, "code=from-google").await, client);
        let r = self.trade(&back["code"], &verifier).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.json()
    }
}

/// What the client gets back: from the redirect, or from the page's link.
fn returned(r: &Reply, client: &str) -> HashMap<String, String> {
    let link = if client == "web" {
        assert_eq!(r.status, 303, "{}", r.text);
        r.header("location").unwrap().strip_prefix("/#/signed-in?").unwrap().to_string()
    } else {
        assert_eq!(r.status, 200, "{}", r.text);
        let at = r.text.split("href=\"app.mirrorself:/signed-in?").nth(1).unwrap_or_else(|| panic!("{}", r.text));
        at.split('"').next().unwrap().replace("&amp;", "&")
    };
    let p = params(&link);
    assert_eq!(p["state"], APP_STATE);
    p
}

#[tokio::test]
async fn the_owner_signs_in_from_every_client() {
    let s = server().await;
    let config = send(s.api, "GET", "/v1/auth/config", PUBLIC, &[], "").await;
    assert_eq!(config.json(), json!({ "version": 1, "methods": ["google", "api_token"] }));

    for client in ["web", "ios", "macos", "android"] {
        let got = s.sign_in(client).await;
        let token = got["token"].as_str().unwrap();
        assert!(token.starts_with("mss_"));
        assert_eq!((got["email"].as_str(), got["device"].as_str()), (Some(OWNER), Some("Test <b>")));
        for path in ["/v1/overview", "/v1/metrics", "/v1/audit"] {
            assert_eq!(s.get(path, token).await.status, 200, "{client} {path}");
        }
        let me = s.get("/v1/auth/session", token).await.json();
        assert_eq!((me["method"].as_str(), me["client"].as_str()), (Some("google"), Some(client)));
        assert_eq!(me["session_id"], got["session_id"]);
        assert_eq!(me["expires_at"], got["expires_at"]);
    }
    assert_eq!(s.get("/v1/auth/session", &s.token).await.json(), json!({ "method": "api_token" }));
}

#[tokio::test]
async fn google_is_asked_as_it_should_be() {
    let s = server().await;
    let verifier = random_token();
    let left = s.leave("ios", &verifier).await;
    let g = &left.google;
    let callback = format!("https://{PUBLIC}/auth/google/callback");
    assert_eq!((g["client_id"].as_str(), g["redirect_uri"].as_str()), (CLIENT_ID, callback.as_str()));
    assert_eq!((g["response_type"].as_str(), g["scope"].as_str(), g["code_challenge_method"].as_str()), ("code", "openid email", "S256"));
    // Google never sees the app's own state or challenge.
    assert!(g["state"] != APP_STATE && g["code_challenge"] != s256(&verifier));
    s.vouch(&left, OWNER, "1");
    s.come_back(&left, "code=a%2Fb%26c").await;
    let asked = s.asked.lock().unwrap().pop().unwrap();
    assert_eq!((asked["code"].as_str(), asked["client_secret"].as_str()), ("a/b&c", "s3cret&more"));
    assert_eq!((asked["redirect_uri"].as_str(), asked["grant_type"].as_str()), (callback.as_str(), "authorization_code"));
    assert_eq!(s256(&asked["code_verifier"]), g["code_challenge"]);
}

#[tokio::test]
async fn nobody_else_gets_in() {
    let s = server().await;
    let attempt = |email: &'static str, sub: &'static str, change: fn(&mut Value)| {
        let s = &s;
        async move {
            let left = s.leave("ios", &random_token()).await;
            s.vouch(&left, email, sub);
            change(&mut s.says.lock().unwrap().claims);
            returned(&s.come_back(&left, "code=x").await, "ios").get("error").cloned().unwrap_or_default()
        }
    };
    assert_eq!(attempt("stranger@example.com", "9", |_| ()).await, "not_allowed");
    assert_eq!(attempt(OWNER, "1", |c| c["email_verified"] = json!(false)).await, "not_allowed");
    assert_eq!(attempt(OWNER, "1", |c| c["nonce"] = json!("from another sign-in")).await, "google_failed");
    assert_eq!(attempt(OWNER, "1", |c| c["aud"] = json!("other.apps.googleusercontent.com")).await, "google_failed");
    assert_eq!(attempt(OWNER, "1", |_| ()).await, "");

    // Once an address has been used by one account, another cannot use it.
    s.sign_in("web").await;
    assert_eq!(attempt(OWNER, "2", |_| ()).await, "not_allowed");

    // Google says no, or the user does.
    let left = s.leave("web", &random_token()).await;
    s.says.lock().unwrap().status = 400;
    assert_eq!(returned(&s.come_back(&left, "code=x").await, "web")["error"], "google_failed");
    let left = s.leave("web", &random_token()).await;
    assert_eq!(returned(&s.come_back(&left, "error=access_denied").await, "web")["error"], "cancelled");

    let audit = s.get("/v1/audit?limit=100", &s.token).await.json();
    let refused: Vec<&str> =
        audit["items"].as_array().unwrap().iter().filter(|e| e["action"] == "sign_in" && e["outcome"] == "denied").map(|e| e["client_id"].as_str().unwrap()).collect();
    assert!(refused.contains(&"google:stranger@example.com@203.0.113.7"), "{refused:?}");
}

#[tokio::test]
async fn a_sign_in_ends_in_the_browser_it_began_in() {
    let s = server().await;
    let left = s.leave("ios", &random_token()).await;
    s.vouch(&left, OWNER, "1");
    // No cookie, a made-up one, one of another sign-in, one that was changed,
    // and one of another home: none of them began this one.
    let other = s.leave("ios", &random_token()).await.cookie;
    let elsewhere = server().await.leave("ios", &random_token()).await.cookie;
    let mut changed = left.cookie.clone();
    changed.replace_range(40..41, if &changed[40..41] == "A" { "B" } else { "A" });
    for cookie in ["", "ms_signin=", "ms_signin=somebody-else", &other, &elsewhere, &changed] {
        let left = Left { google: left.google.clone(), cookie: cookie.into() };
        let r = s.come_back(&left, "code=x").await;
        assert_eq!(r.status, 400, "{cookie}");
        assert!(!r.text.contains("app.mirrorself:"), "{}", r.text);
    }
    let asked_before = s.asked.lock().unwrap().len();
    assert_eq!(asked_before, 0, "Google is not asked for them");
    assert!(!left.cookie.contains(&left.google["state"]) && left.cookie.len() < 3000, "sealed, and short enough for a cookie");
    assert_eq!(s.come_back(&left, "code=x").await.status, 200);
}

#[tokio::test]
async fn strangers_cannot_keep_the_owner_out() {
    let s = server().await;
    let verifier = random_token();
    let owner = s.leave("ios", &verifier).await;
    // Many start, from one address too, after the owner has left for Google.
    for _ in 0..1200 {
        s.leave("ios", &verifier).await;
    }
    // And one sends made-up codes: a few reach Google, the rest do not.
    s.says.lock().unwrap().status = 400;
    for _ in 0..15 {
        let junk = s.leave("web", &verifier).await;
        let r = s.come_back_from("198.51.100.9", &junk, "code=junk").await;
        assert_eq!(returned(&r, "web")["error"], "google_failed");
    }
    assert_eq!(s.asked.lock().unwrap().len(), 10);
    s.vouch(&owner, OWNER, "1");
    assert!(returned(&s.come_back(&owner, "code=x").await, "ios").contains_key("code"));
}

#[tokio::test]
async fn google_is_asked_a_few_questions_at_once() {
    let s = server().await;
    *s.slow.lock().unwrap() = Duration::from_millis(1500);
    s.says.lock().unwrap().status = 400;
    // Twelve visitors with made-up codes, who hang up without waiting.
    for i in 0..12 {
        let junk = s.leave("web", "v").await;
        let path = format!("/auth/google/callback?state={}&code=junk", junk.google["state"]);
        let req = format!("GET {path} HTTP/1.1\r\nHost: {PUBLIC}\r\nCookie: {}\r\nCF-Connecting-IP: 198.51.100.{i}\r\n\r\n", junk.cookie);
        let mut stream = tokio::net::TcpStream::connect(s.api).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let asked = s.asked.lock().unwrap().len();
    assert!((1..=4).contains(&asked), "{asked} at once");
}

#[tokio::test]
async fn an_address_taken_off_the_list_does_not_come_back_with_its_sessions() {
    let s = server().await;
    let token = s.sign_in("ios").await["token"].as_str().unwrap().to_string();
    let restart = |emails: Vec<String>| {
        let mut config = Config::load(&s.home).unwrap();
        config.auth.google.as_mut().unwrap().allowed_emails = emails;
        config.save(&s.home).unwrap();
        listen(Hub::new(App::open(s.home.clone()).unwrap()).unwrap().router())
    };
    let auth = format!("Bearer {token}");
    let status = |api: SocketAddr| {
        let auth = auth.clone();
        async move { send(api, "GET", "/v1/auth/session", PUBLIC, &[("Authorization", &auth)], "").await.status }
    };
    assert_eq!(status(restart(vec![OWNER.into()]).await).await, 200, "a restart alone ends nothing");
    assert_eq!(status(restart(vec!["partner@example.com".into()]).await).await, 401);
    assert_eq!(status(restart(vec![OWNER.into()]).await).await, 401, "allowed again, not signed in again");
}

#[tokio::test]
async fn pairing_can_be_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let mut config = Config::load(&home).unwrap();
    assert!(config.server.pairing);
    config.server.pairing = false;
    config.save(&home).unwrap();
    let hub = Hub::new(App::open(home).unwrap()).unwrap();
    let (api, lan) = (listen(hub.router()).await, listen(hub.lan_router()).await);
    let body = json!({ "code": hub.pairing_code() }).to_string();
    let r = send(api, "POST", "/v1/pair", "localhost", &[], &body).await;
    assert_eq!((r.status, r.json()["code"].as_str().unwrap().to_string()), (404, "pairing_off".into()));
    assert_eq!(send(lan, "POST", "/v1/pair", "192.168.1.2:12501", &[], &body).await.status, 200, "that is what the LAN address is for");
}

#[tokio::test]
async fn a_code_works_once_and_only_with_its_verifier() {
    let s = server().await;
    let code = |verifier: String| {
        let s = &s;
        async move {
            let left = s.leave("ios", &verifier).await;
            s.vouch(&left, OWNER, "1");
            returned(&s.come_back(&left, "code=x").await, "ios")["code"].clone()
        }
    };
    let verifier = random_token();
    let good = code(verifier.clone()).await;
    assert_eq!(s.trade(&good, &verifier).await.status, 200);
    let again = s.trade(&good, &verifier).await;
    assert_eq!((again.status, again.json()["code"].as_str().unwrap().to_string()), (400, "invalid_code".into()));

    // A wrong verifier spends the code, so it cannot be guessed at.
    let stolen = code(verifier.clone()).await;
    assert_eq!(s.trade(&stolen, &random_token()).await.status, 400);
    assert_eq!(s.trade(&stolen, &verifier).await.status, 400);
    assert_eq!(s.trade("", "").await.status, 400);

    // Wrong codes are limited; signing in from elsewhere still works.
    let mut last = 400;
    for _ in 0..12 {
        last = s.trade("wrong", &verifier).await.status;
    }
    assert_eq!(last, 429);
    assert_eq!(s.trade(&code(verifier.clone()).await, &verifier).await.status, 200);
}

#[tokio::test]
async fn requests_that_break_the_contract_are_refused() {
    let s = server().await;
    let challenge = s256("v");
    let start = |client: &str, challenge: &str, state: &str| format!("/auth/google/start?client={client}&challenge={challenge}&state={state}");
    for path in [
        "/auth/google/start".to_string(),
        start("windows", &challenge, APP_STATE),
        start("ios", "short", APP_STATE),
        start("ios", &challenge.replace(|c: char| c.is_ascii_digit(), "%2B"), APP_STATE),
        start("ios", &challenge, "short"),
        start("ios", &challenge, "has%22quotes%22and%3Cb%3E"),
        start("ios", &challenge, &"x".repeat(129)),
    ] {
        let r = send(s.api, "GET", &path, PUBLIC, &[], "").await;
        assert_eq!(r.status, 400, "{path}");
        assert!(r.header("location").is_none() && r.header("set-cookie").is_none(), "{path}");
    }
    // The way back is the address the browser used, and only one of ours.
    let r = send(s.api, "GET", &start("web", &challenge, APP_STATE), "127.0.0.1:12500", &[], "").await;
    let to = params(r.header("location").unwrap().split_once('?').unwrap().1);
    assert_eq!(to["redirect_uri"], "http://127.0.0.1:12500/auth/google/callback");
    assert!(!r.header("set-cookie").unwrap().contains("Secure"), "plain HTTP would drop it");
    assert_eq!(send(s.api, "GET", &start("web", &challenge, APP_STATE), "evil.test", &[], "").await.status, 421);
}

#[tokio::test]
async fn the_page_for_the_apps_runs_nothing_and_shows_names_as_text() {
    let s = server().await;
    let left = s.leave("android", &random_token()).await;
    s.vouch(&left, OWNER, "1");
    let r = s.come_back(&left, "code=x").await;
    assert!(r.text.contains("Test &lt;b&gt;") && !r.text.contains("<b>") && !r.text.contains("<script"), "{}", r.text);
    assert!(r.text.contains(OWNER));
    // The name comes from whoever began, so it is quoted and comes last.
    assert!(r.text.contains("<p>The app calls this device “Test &lt;b&gt;”.</p><a class=\"button\""), "{}", r.text);
    let csp = r.header("content-security-policy").unwrap();
    assert!(csp.starts_with("default-src 'none'; style-src 'self'") && !csp.contains("script-src"), "{csp}");
    assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(r.header("set-cookie").unwrap().contains("Max-Age=0"), "the cookie is spent");
}

#[tokio::test]
async fn a_session_is_named_in_the_audit_log_and_can_upload() {
    let s = server().await;
    let got = s.sign_in("ios").await;
    let (auth, name) = (format!("Bearer {}", got["token"].as_str().unwrap()), format!("google-session-{}", got["session_id"].as_str().unwrap()));
    let headers = [("Authorization", auth.as_str()), ("CF-Connecting-IP", "203.0.113.7"), ("X-File-Name", "note.md")];
    assert_eq!(send(s.api, "GET", "/v1/overview", PUBLIC, &headers[..2], "").await.status, 200);
    let up = send(s.api, "POST", "/v1/upload", PUBLIC, &headers, "# hello").await;
    assert_eq!(up.status, 201, "{}", up.text);
    let audit = s.get("/v1/audit?limit=100", &s.token).await.json();
    for action in ["sign_in", "get_overview", "upload"] {
        let who: Vec<&Value> = audit["items"].as_array().unwrap().iter().filter(|e| e["action"] == action).map(|e| &e["client_id"]).collect();
        assert_eq!(who, [&json!(format!("{name}@203.0.113.7"))], "{action}");
    }
    // Not over the local network's plain HTTP.
    let r = send(s.lan, "POST", "/v1/upload", "192.168.1.2:12501", &headers, "x").await;
    assert_eq!((r.status, r.json()["code"].as_str().unwrap().to_string()), (403, "token_not_allowed".into()));
    for path in ["/v1/auth/config", "/auth/google/start", "/auth/google/callback", "/v1/auth/session"] {
        assert_eq!(send(s.lan, "GET", path, "192.168.1.2:12501", &headers, "").await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn sessions_are_listed_and_ended() {
    let s = server().await;
    let (a, b, c) = (s.sign_in("ios").await, s.sign_in("web").await, s.sign_in("android").await);
    let text = |v: &Value, k: &str| v[k].as_str().unwrap().to_string();
    let (ta, tb, tc) = (text(&a, "token"), text(&b, "token"), text(&c, "token"));
    let call = |method: &'static str, path: String, token: String| {
        let api = s.api;
        async move { send(api, method, &path, PUBLIC, &[("Authorization", &format!("Bearer {token}"))], "").await }
    };

    let list = s.get("/v1/auth/sessions", &ta).await;
    assert!(!list.text.contains("mss_") && !list.text.contains("sha256"), "{}", list.text);
    let list = list.json();
    let current: Vec<&Value> = list["sessions"].as_array().unwrap().iter().filter(|x| x["current"] == true).collect();
    assert_eq!((list["sessions"].as_array().unwrap().len(), current.len()), (3, 1));
    assert_eq!(current[0]["session_id"], a["session_id"]);

    // One device ends another.
    assert_eq!(call("DELETE", format!("/v1/auth/sessions/{}", text(&b, "session_id")), ta.clone()).await.json(), json!({ "ended": true }));
    assert_eq!(call("DELETE", format!("/v1/auth/sessions/{}", text(&b, "session_id")), ta.clone()).await.status, 404);
    let r = s.get("/v1/overview", &tb).await;
    assert_eq!((r.status, r.json()["code"].as_str().unwrap().to_string()), (401, "sign_in_required".into()));
    let up = call("POST", "/v1/upload?name=x.md".into(), tb).await;
    assert_eq!((up.status, up.json()["code"].as_str().unwrap().to_string()), (401, "sign_in_required".into()));

    // The command line ends another, without a restart.
    SessionStore::new(&s.home, s.auth.clone()).end(&text(&c, "session_id"), chrono::Utc::now()).unwrap();
    assert_eq!(s.get("/v1/overview", &tc).await.status, 401);

    // And a device ends its own.
    assert_eq!(call("POST", "/v1/auth/sign-out".into(), ta.clone()).await.json(), json!({ "ended": true }));
    assert_eq!(s.get("/v1/overview", &ta).await.status, 401);
    assert_eq!(call("POST", "/v1/auth/sign-out".into(), s.token.clone()).await.status, 400, "the API token is not a session");
    assert_eq!(s.get("/v1/overview", &s.token).await.status, 200);
    assert_eq!(s.get("/v1/auth/sessions", "").await.status, 401);
}

#[tokio::test]
async fn a_home_without_it_offers_the_api_token_only() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let api = listen(Hub::new(App::open(home.clone()).unwrap()).unwrap().router()).await;
    let r = send(api, "GET", "/v1/auth/config", "localhost", &[], "").await;
    assert_eq!(r.json(), json!({ "version": 1, "methods": ["api_token"] }));
    let path = format!("/auth/google/start?client=web&challenge={}&state={APP_STATE}", s256("v"));
    assert_eq!(send(api, "GET", &path, "localhost", &[], "").await.status, 404);

    // A client id without its secret does not turn it on; a bad one stops the server.
    let mut config = Config::load(&home).unwrap();
    let google = GoogleConfig { client_id: CLIENT_ID.into(), allowed_emails: vec![OWNER.into()], authorize_url: None, token_url: None };
    config.auth.google = Some(google.clone());
    config.save(&home).unwrap();
    let api = listen(Hub::new(App::open(home.clone()).unwrap()).unwrap().router()).await;
    assert_eq!(send(api, "GET", "/v1/auth/config", "localhost", &[], "").await.json()["methods"], json!(["api_token"]));
    config.auth.google = Some(GoogleConfig { token_url: Some("https://evil.test/token".into()), ..google });
    config.save(&home).unwrap();
    assert!(Hub::new(App::open(home).unwrap()).is_err());
}
