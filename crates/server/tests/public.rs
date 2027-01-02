//! A home reached from outside through a tunnel or reverse proxy on the same
//! machine: which names it answers, whom the audit log names, and what a
//! wrong token costs.

use std::net::SocketAddr;

use mirrorself_core::config::{Config, Home};
use mirrorself_core::App;
use mirrorself_server::rest::{self, Hub};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PUBLIC: &str = "mirrorself.example.com";

struct Server {
    addr: SocketAddr,
    token: String,
    _dir: tempfile::TempDir,
}

struct Reply {
    status: u16,
    head: String,
    body: Value,
}

fn home(public: bool) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let mut config = Config::load(&home).unwrap();
    config.ocr.provider = Some("none".into());
    if public {
        config.server.public_url = Some(format!("https://{PUBLIC}"));
        config.server.client_ip_header = Some("cf-connecting-ip".into());
    }
    config.save(&home).unwrap();
    (dir, App::open(home).unwrap())
}

async fn server(public: bool) -> Server {
    let (dir, app) = home(public);
    let token = app.api_token().unwrap();
    let router = Hub::new(app).unwrap().router();
    // Ephemeral loopback port for the test only; the service uses 12500.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    Server { addr, token, _dir: dir }
}

impl Server {
    async fn send(&self, method: &str, path: &str, host: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (k, v) in headers {
            req += &format!("{k}: {v}\r\n");
        }
        req += &format!("\r\n{body}");
        let mut stream = tokio::net::TcpStream::connect(self.addr).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let raw = String::from_utf8_lossy(&buf).into_owned();
        let (head, text) = raw.split_once("\r\n\r\n").unwrap();
        Reply {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head: head.to_ascii_lowercase(),
            body: serde_json::from_str(text).unwrap_or(Value::Null),
        }
    }

    /// A GET as the proxy passes it on for a visitor at `ip`.
    async fn visit(&self, path: &str, token: Option<&str>, ip: &str) -> Reply {
        let auth = token.map(|t| format!("Bearer {t}"));
        let mut headers = vec![("CF-Connecting-IP", ip)];
        headers.extend(auth.as_deref().map(|a| ("Authorization", a)));
        self.send("GET", path, PUBLIC, &headers, "").await
    }

    async fn audit(&self) -> Vec<Value> {
        let auth = format!("Bearer {}", self.token);
        let r = self.send("GET", "/v1/audit?limit=500", "localhost", &[("Authorization", &auth)], "").await;
        r.body["entries"].as_array().or_else(|| r.body["items"].as_array()).unwrap_or_else(|| panic!("{}", r.body)).clone()
    }
}

#[tokio::test]
async fn only_the_public_name_and_loopback_are_answered() {
    let s = server(true).await;
    for host in [PUBLIC, "MirrorSelf.Example.com", "mirrorself.example.com:443", "localhost", "127.0.0.1:12500", "[::1]:12500"] {
        assert_eq!(s.send("GET", "/v1/health", host, &[], "").await.status, 200, "{host}");
    }
    for host in ["other.example.com", "example.com", "mirrorself.example.com.evil.test", "203.0.113.9", ""] {
        for path in ["/v1/health", "/", "/upload", "/console.js", "/nothing-here"] {
            assert_eq!(s.send("GET", path, host, &[], "").await.status, 421, "{host} {path}");
        }
    }
    // Without a public address, nothing changes.
    let local = server(false).await;
    assert_eq!(local.send("GET", "/v1/health", "hub.tailnet.test", &[], "").await.status, 200);
}

#[tokio::test]
async fn answers_are_never_cached_and_browsers_stay_on_https() {
    let s = server(true).await;
    for (path, token) in [("/v1/overview", Some(s.token.as_str())), ("/v1/overview", None), ("/", None), ("/upload", None), ("/nothing-here", None)] {
        let r = s.visit(path, token, "203.0.113.7").await;
        assert!(r.head.contains("cache-control: no-store"), "{path}: {}", r.head);
        assert!(r.head.contains("x-content-type-options: nosniff"), "{path}");
        assert!(r.head.contains("strict-transport-security: max-age="), "{path}");
    }
    let local = server(false).await;
    let r = local.send("GET", "/v1/health", "localhost", &[], "").await;
    assert!(r.head.contains("cache-control: no-store") && !r.head.contains("strict-transport-security"), "{}", r.head);
}

#[tokio::test]
async fn the_audit_log_names_the_visitor_and_not_the_proxy() {
    let s = server(true).await;
    assert_eq!(s.visit("/v1/overview", Some(&s.token), "203.0.113.7").await.status, 200);
    assert_eq!(s.visit("/v1/documents", Some(&s.token), "2001:db8::7").await.status, 200);
    assert_eq!(s.visit("/v1/overview", Some("wrong"), "203.0.113.8").await.status, 401);
    // No token is no sign-in attempt.
    assert_eq!(s.visit("/v1/overview", None, "203.0.113.9").await.status, 401);
    let auth = format!("Bearer {}", s.token);
    let headers = [("Authorization", auth.as_str()), ("CF-Connecting-IP", "203.0.113.7"), ("X-File-Name", "note.md")];
    let r = s.send("POST", "/v1/upload", PUBLIC, &headers, "# hello").await;
    assert_eq!(r.status, 201, "{}", r.body);
    let headers = [("CF-Connecting-IP", "203.0.113.10")];
    assert_eq!(s.send("POST", "/v1/pair", PUBLIC, &headers, r#"{"code":"abc"}"#).await.status, 401);

    let log = s.audit().await;
    let seen = |action: &str| -> Vec<(String, String)> {
        let of = |e: &Value, k: &str| e[k].as_str().unwrap().to_string();
        log.iter().filter(|e| e["action"] == action).map(|e| (of(e, "client_id"), of(e, "outcome"))).collect()
    };
    let one = |client: &str, outcome: &str| vec![(client.to_string(), outcome.to_string())];
    assert_eq!(seen("get_overview"), one("bearer-token@203.0.113.7", "ok"));
    assert_eq!(seen("list_documents"), one("bearer-token@2001:db8::7", "ok"));
    assert_eq!(seen("sign_in"), one("unknown-token@203.0.113.8", "denied"));
    assert_eq!(seen("upload"), one("bearer-token@203.0.113.7", "ok"));
    assert_eq!(seen("pair"), one("unpaired@203.0.113.10", "denied"));
}

#[tokio::test]
async fn a_forwarded_address_counts_only_where_it_is_configured() {
    let s = server(false).await;
    assert_eq!(s.visit("/v1/overview", Some(&s.token), "203.0.113.7").await.status, 200);
    assert_eq!(s.visit("/v1/overview", Some("wrong"), "203.0.113.8").await.status, 401);
    let clients: Vec<Value> = s.audit().await.iter().map(|e| e["client_id"].clone()).collect();
    assert!(clients.contains(&json!("bearer-token")) && clients.contains(&json!("unknown-token@127.0.0.1")), "{clients:?}");
    assert!(!clients.iter().any(|c| c.as_str().unwrap().contains("203.0.113")), "{clients:?}");
}

#[tokio::test]
async fn wrong_tokens_are_limited_and_never_lock_the_owner_out() {
    let s = server(true).await;
    for _ in 0..10 {
        assert_eq!(s.visit("/v1/overview", Some("wrong"), "203.0.113.8").await.status, 401);
    }
    let r = s.visit("/v1/overview", Some("wrong"), "203.0.113.8").await;
    assert_eq!(r.status, 429);
    assert!(r.head.contains("retry-after: "), "{}", r.head);
    // Another visitor is not affected, and neither is the right token.
    assert_eq!(s.visit("/v1/overview", Some("wrong"), "203.0.113.9").await.status, 401);
    assert_eq!(s.visit("/v1/overview", Some(&s.token), "203.0.113.8").await.status, 200);
    let refused = s.audit().await.iter().filter(|e| e["action"] == "sign_in").count();
    assert_eq!(refused, 11, "the attempt over the limit leaves no entry");
}

#[tokio::test]
async fn a_public_home_is_never_bound_to_an_open_address() {
    let (_dir, app) = home(true);
    let err = rest::serve(app, "0.0.0.0:0".parse().unwrap()).await.unwrap_err();
    assert!(err.to_string().contains("needs a loopback address"), "{err:#}");
}
