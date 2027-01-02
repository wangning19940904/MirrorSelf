//! What every request passes before a route sees it.
//!
//! MirrorSelf listens on loopback and has no TLS of its own. To be reached
//! from outside, a tunnel or a reverse proxy on the same machine forwards to
//! it, and `server.public_url` names the address it is reached at
//! (docs/public-access.md). Then:
//!
//! - only that host name and loopback names are answered, so another name
//!   pointed at the proxy reaches nothing;
//! - browsers are told to use HTTPS for it from then on;
//! - the audit log names the visitor's address, taken from the header the
//!   proxy sets (`server.client_ip_header`), and not the proxy's.
//!
//! Refused tokens are written to the audit log and limited, on every address.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use mirrorself_core::config::ServerConfig;
use mirrorself_core::error::invalid;
use serde_json::json;

const HSTS: &str = "max-age=31536000";

/// How the home is reached from outside, from `[server]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    /// Host name of `server.public_url`.
    public_host: Option<String>,
    client_ip_header: Option<HeaderName>,
}

impl Front {
    pub fn from_config(cfg: &ServerConfig) -> Result<Self> {
        let public_host = cfg.public_url.as_deref().map(public_host).transpose()?;
        let client_ip_header = match cfg.client_ip_header.as_deref() {
            None => None,
            Some(_) if public_host.is_none() => {
                return Err(invalid("server.client_ip_header needs server.public_url: without a proxy, anyone could send that header"))
            }
            Some(name) => Some(
                HeaderName::try_from(name).map_err(|_| invalid(format!("server.client_ip_header '{name}' is not a header name")))?,
            ),
        };
        Ok(Self { public_host, client_ip_header })
    }

    pub fn is_public(&self) -> bool {
        self.public_host.is_some()
    }

    /// The address this request was sent to, when it is one of the home's own:
    /// the public one, or this computer. Nothing else in the request counts.
    pub(crate) fn origin(&self, headers: &HeaderMap) -> Option<String> {
        let host = headers.get(header::HOST)?.to_str().ok()?.to_ascii_lowercase();
        let name = without_port(&host);
        if self.public_host.as_deref() == Some(name) {
            return Some(format!("https://{name}"));
        }
        let port = &host[name.len()..];
        let good_port = port.is_empty() || port[1..].parse::<u16>().is_ok();
        (is_loopback_name(name) && good_port).then(|| format!("http://{host}"))
    }

    fn answers(&self, headers: &HeaderMap) -> bool {
        let Some(public) = &self.public_host else { return true };
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
        let host = without_port(host).to_ascii_lowercase();
        host == *public || is_loopback_name(&host)
    }

    /// The visitor's address: what the proxy says, or the other end of the
    /// connection. The header counts only on a connection from this machine.
    fn visitor(&self, req: &Request) -> Option<IpAddr> {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let forwarded = self
            .client_ip_header
            .as_ref()
            .filter(|_| peer.is_some_and(|ip| ip.is_loopback()))
            .and_then(|name| req.headers().get(name))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        forwarded.or(peer)
    }
}

/// `https://host` with nothing after it: the routes are absolute paths, so a
/// prefix would not work, and plain HTTP would send the token in the clear.
fn public_host(url: &str) -> Result<String> {
    let bad = || invalid(format!("server.public_url '{url}' must be https:// and a host name, such as https://mirrorself.example.com"));
    let host = url.trim().strip_prefix("https://").ok_or_else(bad)?;
    let host = host.strip_suffix('/').unwrap_or(host).to_ascii_lowercase();
    let label = |l: &str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if host.contains('.') && host.split('.').all(label) {
        Ok(host)
    } else {
        Err(bad())
    }
}

fn is_loopback_name(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn without_port(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) && (!name.contains(':') || name.ends_with(']')) => name,
        _ => host,
    }
}

/// The address a request came from, for the audit log and the limits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Visitor(pub Option<IpAddr>);

tokio::task_local! {
    /// Set while a request that came through the public address is handled.
    static REMOTE: Option<IpAddr>;
    /// Set while a request with a session is handled: what the audit log
    /// calls it.
    static SESSION: String;
}

/// Runs `f` as the session the audit log knows as `name`.
pub(crate) async fn as_session<F: std::future::Future>(name: String, f: F) -> F::Output {
    SESSION.scope(name, f).await
}

/// Who the audit log says made this request: its session, or `client`. From
/// outside, with the visitor's address.
pub(crate) fn client_id(client: &str) -> String {
    with_visitor(SESSION.try_with(String::clone).unwrap_or_else(|_| client.to_string()))
}

/// `client`, with the visitor's address when the request came from outside.
pub(crate) fn with_visitor(client: String) -> String {
    match REMOTE.try_with(|ip| *ip).ok().flatten() {
        Some(ip) => format!("{client}@{ip}"),
        None => client,
    }
}

/// The outermost layer on every router.
pub(crate) async fn guard(State(front): State<Arc<Front>>, mut req: Request, next: Next) -> Response {
    if !front.answers(req.headers()) {
        return (StatusCode::MISDIRECTED_REQUEST, Json(json!({ "error": "this server does not answer for that host name" }))).into_response();
    }
    let visitor = front.visitor(&req);
    req.extensions_mut().insert(Visitor(visitor));
    let remote = visitor.filter(|ip| front.is_public() && !ip.is_loopback());
    let mut resp = REMOTE.scope(remote, next.run(req)).await;
    let h = resp.headers_mut();
    // Answers hold personal data: no cache on the way, or in the browser, keeps them.
    h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    h.entry(header::X_CONTENT_TYPE_OPTIONS).or_insert(HeaderValue::from_static("nosniff"));
    if front.is_public() {
        h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static(HSTS));
    }
    resp
}

/// Refused tokens of the last minute. A token is 256 random bits, so this is
/// not what keeps a guesser out: it keeps one from filling the audit log and
/// from taking the index's lock over and over. The right token is accepted
/// whatever came before it, so nobody can lock the owner out.
pub(crate) struct Refusals {
    recent: Mutex<VecDeque<(Instant, Option<IpAddr>)>>,
    /// Whether too many from everybody together are refused as well.
    altogether: bool,
}

const WINDOW: Duration = Duration::from_secs(60);
const PER_VISITOR: usize = 10;
const ALTOGETHER: usize = 100;
/// Remembered when there is no limit for everybody together.
const MAX_REMEMBERED: usize = 5000;

impl Refusals {
    pub(crate) fn new() -> Self {
        Self { recent: Mutex::new(VecDeque::new()), altogether: true }
    }

    /// Limits each visitor and nobody else: for what the owner must still be
    /// able to do while many others try it too.
    pub(crate) fn per_visitor() -> Self {
        Self { altogether: false, ..Self::new() }
    }

    /// Counts a refusal. `Err` is how many seconds to wait, when there were
    /// too many already.
    pub(crate) fn add(&self, from: Option<IpAddr>) -> Result<(), u64> {
        self.add_at(from, Instant::now())
    }

    fn add_at(&self, from: Option<IpAddr>, now: Instant) -> Result<(), u64> {
        let from = from.map(network);
        let mut recent = self.recent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while recent.front().is_some_and(|(t, _)| now.duration_since(*t) >= WINDOW) {
            recent.pop_front();
        }
        let wait = |t: Instant| WINDOW.saturating_sub(now.duration_since(t)).as_secs().max(1);
        if self.altogether && recent.len() >= ALTOGETHER {
            return Err(wait(recent[0].0));
        }
        if recent.len() >= MAX_REMEMBERED {
            recent.pop_front();
        }
        let mut same = recent.iter().filter(|(_, ip)| *ip == from);
        if let Some((oldest, _)) = same.next() {
            if 1 + same.count() >= PER_VISITOR {
                return Err(wait(*oldest));
            }
        }
        recent.push_back((now, from));
        Ok(())
    }
}

/// One IPv6 customer has a whole /64 to send from.
fn network(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            IpAddr::from([s[0], s[1], s[2], s[3], 0, 0, 0, 0])
        }
        other => other.to_canonical(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(public_url: Option<&str>, header: Option<&str>) -> ServerConfig {
        ServerConfig { public_url: public_url.map(Into::into), client_ip_header: header.map(Into::into), ..Default::default() }
    }

    #[test]
    fn a_public_url_is_https_and_a_bare_host_name() {
        for ok in ["https://mirror.example.com", "https://Mirror.Example.com/"] {
            let front = Front::from_config(&config(Some(ok), None)).unwrap();
            assert_eq!(front.public_host.as_deref(), Some("mirror.example.com"));
        }
        for bad in [
            "http://mirror.example.com", "mirror.example.com", "https://", "https://localhost", "https://a.example.com/home",
            "https://user@a.example.com", "https://a.example.com:8443", "https://a..example.com", "https://a.example.com?x",
        ] {
            assert!(Front::from_config(&config(Some(bad), None)).is_err(), "{bad}");
        }
        assert!(Front::from_config(&config(None, Some("cf-connecting-ip"))).is_err(), "a header nobody vouches for");
        assert!(Front::from_config(&config(Some("https://a.example.com"), Some("not a header"))).is_err());
    }

    #[test]
    fn only_the_homes_own_addresses_are_an_origin() {
        let public = Front::from_config(&config(Some("https://a.example.com"), None)).unwrap();
        let local = Front::default();
        let origin = |front: &Front, host: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            front.origin(&h)
        };
        assert_eq!(origin(&public, "A.example.com:443").as_deref(), Some("https://a.example.com"));
        assert_eq!(origin(&public, "127.0.0.1:12500").as_deref(), Some("http://127.0.0.1:12500"));
        assert_eq!(origin(&local, "localhost").as_deref(), Some("http://localhost"));
        for other in ["evil.test", "127.0.0.1.evil.test", "127.0.0.1:99999", "127.0.0.1:1@evil.test", "localhost:80/x", ""] {
            assert_eq!(origin(&public, other), None, "{other}");
            assert_eq!(origin(&local, other), None, "{other}");
        }
        assert_eq!(origin(&local, "a.example.com"), None);
        assert_eq!(local.origin(&HeaderMap::new()), None);
    }

    #[test]
    fn ports_come_off_host_names() {
        for (host, name) in [("a.example.com:443", "a.example.com"), ("127.0.0.1:12500", "127.0.0.1"), ("[::1]:12500", "[::1]"), ("[::1]", "[::1]"), ("a", "a")] {
            assert_eq!(without_port(host), name);
        }
    }

    #[test]
    fn refusals_are_limited_per_visitor_and_altogether() {
        let r = Refusals::new();
        let t0 = Instant::now();
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        for _ in 0..PER_VISITOR {
            assert!(r.add_at(ip("2001:db8::1"), t0).is_ok());
        }
        assert_eq!(r.add_at(ip("2001:db8::ffff"), t0 + Duration::from_secs(20)), Err(40), "the same /64");
        assert!(r.add_at(ip("2001:db8:0:1::1"), t0).is_ok(), "someone else");
        assert!(r.add_at(ip("2001:db8::1"), t0 + WINDOW).is_ok(), "a minute later");

        let r = Refusals::new();
        for i in 0..ALTOGETHER {
            assert!(r.add_at(Some(IpAddr::from([10, 0, (i / 250) as u8, (i % 250) as u8])), t0).is_ok());
        }
        assert!(r.add_at(ip("192.0.2.1"), t0).is_err());

        let r = Refusals::per_visitor();
        for i in 0..MAX_REMEMBERED + 10 {
            assert!(r.add_at(Some(IpAddr::from([10, 0, (i / 250) as u8, (i % 250) as u8])), t0).is_ok());
        }
        assert_eq!(r.recent.lock().unwrap().len(), MAX_REMEMBERED);
        for n in 0..=PER_VISITOR {
            assert_eq!(r.add_at(ip("192.0.2.1"), t0).is_ok(), n < PER_VISITOR, "{n}");
        }
    }
}
