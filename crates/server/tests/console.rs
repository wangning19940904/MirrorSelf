//! The web console: static, locked down, loopback only, and holding no data
//! until the script signs in with the API token.

use std::net::SocketAddr;

use mirrorself_core::config::Home;
use mirrorself_core::App;
use mirrorself_server::rest::Hub;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Reply {
    status: u16,
    head: String,
    text: String,
}

async fn serve(router: axum::Router) -> SocketAddr {
    // Ephemeral loopback port for the test only; the service uses 12500.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    addr
}

async fn get(addr: SocketAddr, path: &str, token: Option<&str>) -> Reply {
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let raw = String::from_utf8_lossy(&buf).into_owned();
    let (head, text) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Reply { status, head: head.to_ascii_lowercase(), text: text.to_string() }
}

#[tokio::test]
async fn the_console_is_static_locked_down_and_loopback_only() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path().join("home"));
    App::init(&home, "server", None).unwrap();
    let app = App::open(home).unwrap();
    let token = app.api_token().unwrap();
    let hub = Hub::new(app).unwrap();
    let api = serve(hub.router()).await;
    let lan = serve(hub.lan_router()).await;

    for (path, mime, marker) in [
        ("/", "text/html", "Sign in to this home"),
        ("/console.js", "text/javascript", "Bearer"),
        ("/console.css", "text/css", "--accent"),
    ] {
        let r = get(api, path, None).await;
        assert_eq!(r.status, 200, "{path}");
        assert!(r.head.contains(&format!("content-type: {mime}")), "{path}: {}", r.head);
        assert!(r.head.contains("content-security-policy: default-src 'none'; script-src 'self'; style-src 'self'"), "{path}");
        assert!(r.head.contains("cache-control: no-store"), "{path}");
        assert!(r.text.contains(marker), "{path}");
        assert!(!r.text.contains(&token), "{path} must not carry the token");
        // The SVG namespace is an identifier, not a request.
        let text = r.text.replace("'http://www.w3.org/2000/svg'", "");
        assert!(!text.contains("http://") && !text.contains("https://"), "{path} makes no external requests");
    }
    // No inline script: everything runs from /console.js under script-src 'self'.
    let page = get(api, "/", None).await.text;
    assert_eq!(page.matches("<script").count(), 1);
    assert!(page.contains(r#"<script src="/console.js" defer></script>"#));

    // The data behind it still needs the token.
    assert_eq!(get(api, "/v1/overview", None).await.status, 401);
    assert_eq!(get(api, "/v1/overview", Some(&token)).await.status, 200);

    // The LAN listener serves the upload page only.
    for path in ["/console.js", "/console.css"] {
        assert_eq!(get(lan, path, None).await.status, 404, "{path}");
    }
    let r = get(lan, "/", None).await;
    assert_eq!(r.status, 303);
    assert!(r.head.contains("location: /upload"));
}
