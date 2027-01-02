//! The web console at `/`: a read-mostly view of the home in the browser.
//!
//! The page, its script and its stylesheet are static and hold no data. The
//! script signs in with the API token and reads everything through the same
//! `/v1` routes (and so the same audited tools) as any other client. The
//! console is served on the loopback router only (which a tunnel or reverse
//! proxy may forward to, see [`crate::front`]), never on the LAN upload
//! listener.

use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

pub const PAGE: &str = include_str!("../assets/console/index.html");
pub const SCRIPT: &str = include_str!("../assets/console/console.js");
pub const STYLE: &str = include_str!("../assets/console/console.css");

/// Scripts and styles come only from this origin, so markup that slipped
/// into the page from data could not run. Everything the script renders from
/// the API goes in as text, never as HTML.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; \
                   connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/", get(|| async { asset(PAGE, "text/html; charset=utf-8") }))
        .route("/console.js", get(|| async { asset(SCRIPT, "text/javascript; charset=utf-8") }))
        .route("/console.css", get(|| async { asset(STYLE, "text/css; charset=utf-8") }))
}

fn asset(body: &'static str, content_type: &'static str) -> Response {
    let mut resp = body.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
