//! Who may sign in to a home, and the sessions they hold
//! (docs/google-sign-in.md).
//!
//! The home is the Google client: it sends the browser to Google, exchanges
//! the code itself ([`google`]) and admits the addresses in
//! `[auth.google] allowed_emails`. What a console or an app gets is a session
//! token of this home, never anything of Google's.
//!
//! Sessions live in `<home>/sessions.json`, not in the index: the index may
//! be deleted and rebuilt at any time. The file holds no token, only its
//! SHA-256. `mirrorself auth revoke` and a running server both write it, so
//! every change is made under a lock, and every check reads the file anew.

pub mod google;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::config::Home;
use crate::crypto::{random_bytes, sha256_hex};
use crate::error::denied;
use crate::text::is_invisible;
use google::{GoogleConfig, Identity};

/// Session tokens start with this, so that one is never taken for an API
/// token, and a scanner that finds one in a file knows what it is.
pub const TOKEN_PREFIX: &str = "mss_";

const FILE_NAME: &str = "sessions.json";
const LOCK_NAME: &str = "sessions.lock";
/// The least used session gives way beyond this many.
const MAX_SESSIONS: usize = 50;
/// `last_used_at` is written at most this often.
const TOUCH_MINUTES: i64 = 60;
const MAX_DEVICE_CHARS: usize = 64;

/// Signing in (`[auth]`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// A session ends after this many days without use (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google: Option<GoogleConfig>,
}

impl AuthConfig {
    pub fn is_unset(&self) -> bool {
        self.session_days.is_none() && self.google.is_none()
    }

    fn idle_limit(&self) -> Duration {
        Duration::days(self.session_days.unwrap_or(30).clamp(1, 3650).into())
    }

    /// Whether this address may sign in now.
    fn admits(&self, email: &str) -> bool {
        self.google.as_ref().is_some_and(|g| g.admits(email))
    }
}

/// What a session belongs to. `client` is `web`, `ios`, `macos` or `android`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Short and not secret: it names the session in lists and the audit log.
    pub id: String,
    token_sha256: String,
    pub email: String,
    pub client: String,
    pub device: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

/// What the settings say of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Active,
    /// Not used for too long.
    Expired,
    /// Its address is not in `allowed_emails`, or sign-in is off.
    NotAllowed,
}

impl Standing {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Expired => "expired",
            Self::NotAllowed => "not_allowed",
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SessionFile {
    version: u32,
    /// Address → the `sub` Google first gave for it. Google identifies people
    /// by `sub`; an address can pass to somebody else.
    #[serde(default)]
    accounts: BTreeMap<String, String>,
    #[serde(default)]
    sessions: Vec<Session>,
}

pub struct SessionStore {
    dir: PathBuf,
    config: AuthConfig,
}

impl SessionStore {
    pub fn new(home: &Home, config: AuthConfig) -> Self {
        Self { dir: home.root().to_path_buf(), config }
    }

    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Starts a session for somebody Google vouched for. Returns the token,
    /// which is not kept.
    pub fn create(&self, who: &Identity, client: &str, device: &str, now: DateTime<Utc>) -> Result<(String, Session)> {
        let email = who.email.to_ascii_lowercase();
        if !self.config.admits(&email) {
            return Err(denied("this account is not allowed to sign in"));
        }
        let token = format!("{TOKEN_PREFIX}{}", hex::encode(random_bytes::<32>()));
        let token_sha256 = sha256_hex(token.as_bytes());
        let session = Session {
            id: token_sha256[..12].to_string(),
            token_sha256,
            email: email.clone(),
            client: client.to_string(),
            device: clean_device(device),
            created_at: now,
            last_used_at: now,
        };
        let added = session.clone();
        self.change(now, move |file| {
            file.sessions.retain(|s| self.is_live(s, now));
            let sub = file.accounts.entry(email).or_insert_with(|| who.sub.clone());
            if *sub != who.sub {
                return Err(denied("this address belongs to another Google account than before"));
            }
            while file.sessions.len() >= MAX_SESSIONS {
                let oldest = (0..file.sessions.len()).min_by_key(|&i| file.sessions[i].last_used_at).expect("not empty");
                file.sessions.remove(oldest);
            }
            file.sessions.push(added);
            Ok(())
        })?;
        Ok((token, session))
    }

    /// Whether this person may sign in: their address is allowed, and it
    /// still belongs to the account it first came with.
    pub fn admits(&self, who: &Identity) -> Result<bool> {
        Ok(self.config.admits(&who.email) && self.read()?.accounts.get(&who.email).is_none_or(|sub| *sub == who.sub))
    }

    /// The session this token opens, if it has not ended, and notes its use.
    pub fn check(&self, token: &str, now: DateTime<Utc>) -> Result<Option<Session>> {
        if !token.starts_with(TOKEN_PREFIX) {
            return Ok(None);
        }
        let key = sha256_hex(token.as_bytes());
        let Some(mut session) = self.read()?.sessions.into_iter().find(|s| s.token_sha256 == key && self.is_live(s, now)) else {
            return Ok(None);
        };
        if now - session.last_used_at >= Duration::minutes(TOUCH_MINUTES) {
            // Gone in the meantime means revoked, so it must not pass.
            let found = self.change(now, |file| {
                Ok(file.sessions.iter_mut().find(|s| s.token_sha256 == key).map(|s| s.last_used_at = now).is_some())
            })?;
            if !found {
                return Ok(None);
            }
            session.last_used_at = now;
        }
        Ok(Some(session))
    }

    /// Sessions that have not ended, the last used first.
    pub fn list(&self, now: DateTime<Utc>) -> Result<Vec<Session>> {
        let mut sessions = self.read()?.sessions;
        sessions.retain(|s| self.is_live(s, now));
        sessions.sort_by(|a, b| b.last_used_at.cmp(&a.last_used_at).then_with(|| a.id.cmp(&b.id)));
        Ok(sessions)
    }

    /// Every session on file, the last used first: also those that are over
    /// or whose address is no longer allowed. A server that was started
    /// before the settings changed may still accept them.
    pub fn on_file(&self, now: DateTime<Utc>) -> Result<Vec<(Session, Standing)>> {
        let mut sessions = self.read()?.sessions;
        sessions.sort_by(|a, b| b.last_used_at.cmp(&a.last_used_at).then_with(|| a.id.cmp(&b.id)));
        Ok(sessions
            .into_iter()
            .map(|s| {
                let standing = self.standing(&s, now);
                (s, standing)
            })
            .collect())
    }

    /// Removes the sessions that are over or whose address is not allowed any
    /// more, so that allowing it again later does not bring them back.
    pub fn forget_ended(&self, now: DateTime<Utc>) -> Result<()> {
        if self.read()?.sessions.iter().any(|s| !self.is_live(s, now)) {
            self.change(now, |_| Ok(()))?;
        }
        Ok(())
    }

    /// Ends one session; whether there was one.
    pub fn end(&self, id: &str, now: DateTime<Utc>) -> Result<bool> {
        self.change(now, |file| {
            let before = file.sessions.len();
            file.sessions.retain(|s| s.id != id);
            Ok(file.sessions.len() < before)
        })
    }

    /// Ends every session; how many there were.
    pub fn end_all(&self, now: DateTime<Utc>) -> Result<usize> {
        self.change(now, |file| Ok(std::mem::take(&mut file.sessions).len()))
    }

    pub fn expires_at(&self, s: &Session) -> DateTime<Utc> {
        s.last_used_at + self.config.idle_limit()
    }

    /// An address taken off the list loses its sessions, not only the right
    /// to start new ones.
    fn is_live(&self, s: &Session, now: DateTime<Utc>) -> bool {
        self.standing(s, now) == Standing::Active
    }

    fn standing(&self, s: &Session, now: DateTime<Utc>) -> Standing {
        if now >= self.expires_at(s) {
            Standing::Expired
        } else if !self.config.admits(&s.email) {
            Standing::NotAllowed
        } else {
            Standing::Active
        }
    }

    fn read(&self) -> Result<SessionFile> {
        let path = self.dir.join(FILE_NAME);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SessionFile::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Reads, changes and replaces the file while holding the lock. `f` sees
    /// every session on file; those that are over are dropped after it.
    /// Nothing is written when `f` fails.
    fn change<T>(&self, now: DateTime<Utc>, f: impl FnOnce(&mut SessionFile) -> Result<T>) -> Result<T> {
        let lock_path = self.dir.join(LOCK_NAME);
        let lock = private_file(&lock_path)?;
        lock.lock().with_context(|| format!("locking {}", lock_path.display()))?;
        let mut file = self.read()?;
        file.version = 1;
        let out = f(&mut file)?;
        file.sessions.retain(|s| self.is_live(s, now));
        let tmp = self.dir.join(format!("{FILE_NAME}.tmp"));
        let mut w = private_file(&tmp)?;
        w.set_len(0)?;
        w.write_all(&serde_json::to_vec_pretty(&file)?)?;
        w.sync_all()?;
        let path = self.dir.join(FILE_NAME);
        fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))?;
        Ok(out)
    }
}

/// A file only its owner can read, opened for writing and not truncated.
fn private_file(path: &Path) -> Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path).with_context(|| format!("opening {}", path.display()))
}

/// A device names itself. The name is shown in lists and on a page, so it is
/// one short line of characters that can be seen.
pub fn clean_device(name: &str) -> String {
    let one_line: String = name.chars().filter(|&c| !is_invisible(c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name: String = one_line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_DEVICE_CHARS).collect();
    if name.is_empty() {
        "Unnamed device".into()
    } else {
        name
    }
}

/// RFC 3339 in UTC, to the second.
pub fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "owner@example.com";

    fn store(dir: &Path, emails: &[&str]) -> SessionStore {
        let google = GoogleConfig {
            client_id: "x.apps.googleusercontent.com".into(),
            allowed_emails: emails.iter().map(|e| e.to_string()).collect(),
            authorize_url: None,
            token_url: None,
        };
        SessionStore::new(&Home::new(dir), AuthConfig { session_days: None, google: Some(google) })
    }

    fn who(email: &str, sub: &str) -> Identity {
        Identity { email: email.into(), sub: sub.into() }
    }

    fn t0() -> DateTime<Utc> {
        "2027-01-02T08:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_session_lasts_while_it_is_used_and_the_token_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &[OWNER]);
        let (token, session) = s.create(&who("Owner@Example.com", "1"), "ios", "  My\nphone ", t0()).unwrap();
        assert!(token.starts_with("mss_") && token.len() == 68);
        assert_eq!((session.email.as_str(), session.device.as_str()), (OWNER, "My phone"));
        let text = fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(!text.contains(&token[4..]), "{text}");

        // Used on day 29, so day 58 is fine; 30 days later it is not.
        let day = |n| t0() + Duration::days(n);
        assert!(s.check(&token, day(29)).unwrap().is_some());
        assert!(s.check(&token, day(58)).unwrap().is_some());
        assert!(s.check(&token, day(88)).unwrap().is_none());
        for wrong in ["", "mss_", "mss_00", &token[4..], &token.to_uppercase()] {
            assert!(s.check(wrong, t0()).unwrap().is_none(), "{wrong}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), &[OWNER]).create(&who(OWNER, "1"), "web", "", t0()).unwrap();
        for name in [FILE_NAME, LOCK_NAME] {
            assert_eq!(fs::metadata(dir.path().join(name)).unwrap().permissions().mode() & 0o777, 0o600, "{name}");
        }
    }

    #[test]
    fn ending_a_session_works_from_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let (server, cli) = (store(dir.path(), &[OWNER]), store(dir.path(), &[OWNER]));
        let (a, sa) = server.create(&who(OWNER, "1"), "ios", "phone", t0()).unwrap();
        let (b, _) = server.create(&who(OWNER, "1"), "web", "browser", t0()).unwrap();
        assert!(cli.end(&sa.id, t0()).unwrap());
        assert!(!cli.end(&sa.id, t0()).unwrap(), "already ended");
        assert!(server.check(&a, t0()).unwrap().is_none());
        assert!(server.check(&b, t0()).unwrap().is_some());
        assert_eq!(cli.end_all(t0()).unwrap(), 1);
        assert!(server.check(&b, t0()).unwrap().is_none());
    }

    #[test]
    fn only_allowed_addresses_hold_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let both = store(dir.path(), &[OWNER, "partner@example.com"]);
        assert!(both.create(&who("stranger@example.com", "9"), "web", "", t0()).is_err());
        let (token, _) = both.create(&who("partner@example.com", "2"), "web", "", t0()).unwrap();
        let one = store(dir.path(), &[OWNER]);
        assert!(one.check(&token, t0()).unwrap().is_none(), "taken off the list");
        assert!(one.list(t0()).unwrap().is_empty());
        let none = SessionStore::new(&Home::new(dir.path()), AuthConfig::default());
        assert!(none.check(&token, t0()).unwrap().is_none(), "sign-in turned off");
    }

    #[test]
    fn an_address_that_is_allowed_again_starts_afresh() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &[OWNER]);
        let (token, session) = s.create(&who(OWNER, "1"), "ios", "phone", t0()).unwrap();
        s.forget_ended(t0()).unwrap();
        assert!(s.check(&token, t0()).unwrap().is_some(), "nothing had ended");

        // Taken off the list, the server restarted, and put back.
        let without = store(dir.path(), &["partner@example.com"]);
        assert_eq!(without.on_file(t0()).unwrap(), [(session.clone(), Standing::NotAllowed)]);
        without.forget_ended(t0()).unwrap();
        assert!(s.check(&token, t0()).unwrap().is_none());
        assert!(s.on_file(t0()).unwrap().is_empty());

        // The same when sign-in is turned off and on.
        let (token, _) = s.create(&who(OWNER, "1"), "ios", "phone", t0()).unwrap();
        SessionStore::new(&Home::new(dir.path()), AuthConfig::default()).forget_ended(t0()).unwrap();
        assert!(s.check(&token, t0()).unwrap().is_none());
    }

    #[test]
    fn a_session_can_be_ended_whatever_the_settings_say() {
        let dir = tempfile::tempdir().unwrap();
        let (server, cli) = (store(dir.path(), &[OWNER, "partner@example.com"]), store(dir.path(), &[OWNER]));
        let (token, session) = server.create(&who("partner@example.com", "2"), "web", "", t0()).unwrap();
        assert!(cli.list(t0()).unwrap().is_empty());
        assert_eq!(cli.on_file(t0()).unwrap().len(), 1, "the server still accepts it");
        assert!(server.check(&token, t0()).unwrap().is_some());
        assert!(cli.end(&session.id, t0()).unwrap(), "and it can be ended");
        assert!(server.check(&token, t0()).unwrap().is_none());

        let (_, late) = server.create(&who(OWNER, "1"), "web", "", t0()).unwrap();
        assert_eq!(cli.on_file(t0() + Duration::days(30)).unwrap(), [(late, Standing::Expired)]);
        assert_eq!(cli.end_all(t0()).unwrap(), 1);
    }

    #[test]
    fn a_device_has_a_name_that_can_be_seen() {
        for (given, kept) in [
            ("  My\nphone ", "My phone"),
            ("Ning’s iPhone", "Ning’s iPhone"),
            ("手机 📱", "手机 📱"),
            ("\u{202e}enohp\u{200b}\u{feff}", "enohp"),
            ("\u{200b}\u{2800}", "Unnamed device"),
            ("", "Unnamed device"),
        ] {
            assert_eq!(clean_device(given), kept);
        }
        assert_eq!(clean_device(&"x".repeat(500)).len(), MAX_DEVICE_CHARS);
    }

    #[test]
    fn an_address_stays_with_the_account_that_first_used_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &[OWNER]);
        s.create(&who(OWNER, "1"), "web", "", t0()).unwrap();
        s.end_all(t0()).unwrap();
        assert!(s.create(&who(OWNER, "2"), "web", "", t0()).is_err());
        assert!(s.create(&who(OWNER, "1"), "web", "", t0()).is_ok());
    }

    #[test]
    fn the_least_used_session_gives_way() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &[OWNER]);
        let at = |n: usize| t0() + Duration::minutes(n as i64);
        let tokens: Vec<_> = (0..=MAX_SESSIONS).map(|n| s.create(&who(OWNER, "1"), "web", "", at(n)).unwrap().0).collect();
        assert_eq!(s.list(at(60)).unwrap().len(), MAX_SESSIONS);
        assert!(s.check(&tokens[0], at(60)).unwrap().is_none());
        assert!(s.check(&tokens[1], at(60)).unwrap().is_some());
    }

    #[test]
    fn sessions_started_at_once_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let s = store(dir.path(), &[OWNER]);
                    for _ in 0..4 {
                        s.create(&who(OWNER, "1"), "web", "", t0()).unwrap();
                    }
                });
            }
        });
        assert_eq!(store(dir.path(), &[OWNER]).list(t0()).unwrap().len(), 32);
    }
}
