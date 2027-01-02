//! The MirrorSelf home directory and its `mirrorself.toml`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::auth::AuthConfig;
use crate::enrich::ModelConfig;
use crate::sync::{recipe, Recipe};

/// Public HTTP origin of MirrorSelf's reserved port block (12500–12599 in
/// the host's service registry). Loopback only; see AGENTS.md.
pub const DEFAULT_ADDR: &str = "127.0.0.1:12500";

#[derive(Debug, Clone)]
pub struct Home {
    root: PathBuf,
}

impl Home {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `--home`, then `MIRRORSELF_HOME`, then `~/.mirrorself`.
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        if let Some(p) = explicit {
            return Ok(Self::new(p));
        }
        if let Some(p) = std::env::var_os("MIRRORSELF_HOME") {
            return Ok(Self::new(p));
        }
        let home = std::env::var_os("HOME").context("HOME is not set; pass --home")?;
        Ok(Self::new(PathBuf::from(home).join(".mirrorself")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("mirrorself.toml")
    }

    pub fn key_path(&self) -> PathBuf {
        self.root.join("vault.key")
    }

    pub fn token_path(&self) -> PathBuf {
        self.root.join("api.token")
    }

    pub fn index_path(&self) -> PathBuf {
        self.root.join("index.db")
    }

    pub fn default_vault_dir(&self) -> PathBuf {
        self.root.join("vault")
    }

    /// Where schema packs live: `*.toml` files that add lab analytes to the
    /// built-in dictionary (`labs::packs`). Optional; read on every open.
    pub fn schema_dir(&self) -> PathBuf {
        self.root.join("schema")
    }

    /// Where sync recipes live that are not in `mirrorself.toml`: `*.toml`
    /// files of `[[sync]]` tables, among them the sources the user approved
    /// (`proposals`). Optional; read with the config.
    pub fn recipes_dir(&self) -> PathBuf {
        self.root.join("recipes")
    }

    pub fn is_initialized(&self) -> bool {
        self.config_path().exists() && self.key_path().exists()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// `server` (personal server, mode B). Device and cloud modes come later.
    pub mode: String,
    /// Storage adapter URI, e.g. `local:/data/mirrorself`.
    pub storage: String,
    #[serde(default)]
    pub pipeline: PipelineConfig,
    #[serde(default)]
    pub server: ServerConfig,
    /// Who may sign in, and how (`[auth]`, docs/google-sign-in.md).
    #[serde(default, skip_serializing_if = "AuthConfig::is_unset")]
    pub auth: AuthConfig,
    /// Optional model for files that rules cannot read (`[model]`).
    #[serde(default, skip_serializing_if = "ModelConfig::is_unset")]
    pub model: ModelConfig,
    /// Scheduled sync recipes: the `[[sync]]` tables here, then those in
    /// `<home>/recipes/` (`Recipe::file` tells them apart).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sync: Vec<Recipe>,
    /// OCR and extraction for checkup reports (`[ocr]`).
    #[serde(default, skip_serializing_if = "OcrConfig::is_unset")]
    pub ocr: OcrConfig,
    /// Identifies this host in the user op log's hybrid logical clock.
    #[serde(default)]
    pub node_id: Option<String>,
}

/// OCR and extraction for checkup reports (`[ocr]`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OcrConfig {
    /// `apple-vision` (default on macOS), `recorded:<dir>` or `none`.
    #[serde(default)]
    pub provider: Option<String>,
    /// A prebuilt OCR helper binary instead of compiling it on first use.
    #[serde(default)]
    pub helper: Option<PathBuf>,
    /// Whether uploaded PDFs and images are read to see if they are checkup
    /// reports (default: yes). `false` leaves that to `import report`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognise_uploads: Option<bool>,
}

impl OcrConfig {
    pub fn is_unset(&self) -> bool {
        self.provider.is_none() && self.helper.is_none() && self.recognise_uploads.is_none()
    }

    pub fn recognises_uploads(&self) -> bool {
        self.recognise_uploads.unwrap_or(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineConfig {
    /// Sleep that starts at or after this local hour counts toward the next
    /// day's night (18 → a 23:30 bedtime belongs to the following date).
    #[serde(default = "default_sleep_boundary")]
    pub sleep_day_boundary_hour: u32,
    /// |z| at or above this marks a daily value as notable on the timeline.
    #[serde(default = "default_notable_z")]
    pub notable_z: f64,
    /// Extracted lab values below this confidence go to the review queue.
    #[serde(default = "default_review_confidence")]
    pub review_confidence: f64,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            sleep_day_boundary_hour: default_sleep_boundary(),
            notable_z: default_notable_z(),
            review_confidence: default_review_confidence(),
        }
    }
}

fn default_sleep_boundary() -> u32 {
    18
}

fn default_notable_z() -> f64 {
    2.0
}

fn default_review_confidence() -> f64 {
    0.9
}

/// Suggested `server.lan_addr` for the phone upload page: all interfaces,
/// the next port in MirrorSelf's block. Never used unless configured.
pub const SUGGESTED_LAN_ADDR: &str = "0.0.0.0:12501";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    /// The REST API, loopback only (`127.0.0.1:12500`).
    #[serde(default = "default_addr")]
    pub addr: String,
    /// Opt-in address on the local network for the phone upload page
    /// (`/upload`, pairing and `POST /v1/upload` only; the read API stays on
    /// `addr`). Absent by default, which keeps the hub loopback-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_addr: Option<String>,
    /// The `https://` address this home is reached at from outside, when a
    /// tunnel or reverse proxy on this machine forwards to `addr`
    /// (docs/public-access.md). Absent by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// The request header in which that proxy names the visitor's address
    /// (`cf-connecting-ip` for Cloudflare), for the audit log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_ip_header: Option<String>,
    /// Whether a phone can pair at `addr` with the code `serve` prints
    /// (default). Off, phones sign in instead; `lan_addr` always pairs.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub pairing: bool,
    /// Largest file `POST /v1/upload` accepts, in bytes.
    #[serde(default = "default_upload_max_bytes")]
    pub upload_max_bytes: u64,
    /// How long a paired upload session lasts, in minutes.
    #[serde(default = "default_upload_session_minutes")]
    pub upload_session_minutes: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: default_addr(),
            lan_addr: None,
            public_url: None,
            client_ip_header: None,
            pairing: true,
            upload_max_bytes: default_upload_max_bytes(),
            upload_session_minutes: default_upload_session_minutes(),
        }
    }
}

fn default_addr() -> String {
    DEFAULT_ADDR.to_string()
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn default_upload_max_bytes() -> u64 {
    256 * 1024 * 1024
}

fn default_upload_session_minutes() -> u64 {
    12 * 60
}

impl Config {
    pub fn new(mode: impl Into<String>, storage: impl Into<String>) -> Self {
        Self {
            mode: mode.into(),
            storage: storage.into(),
            pipeline: PipelineConfig::default(),
            server: ServerConfig::default(),
            auth: AuthConfig::default(),
            model: ModelConfig::default(),
            sync: Vec::new(),
            ocr: OcrConfig::default(),
            node_id: Some(hex::encode(crate::crypto::random_bytes::<4>())),
        }
    }

    pub fn load(home: &Home) -> Result<Self> {
        let path = home.config_path();
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let mut config: Self = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        config.sync.extend(recipe::read_dir(&home.recipes_dir())?);
        Ok(config)
    }

    /// Writes `mirrorself.toml`. Recipes from `<home>/recipes/` stay in
    /// their own files.
    pub fn save(&self, home: &Home) -> Result<()> {
        let mut own = self.clone();
        own.sync.retain(|r| r.file.is_none());
        let text = toml::to_string_pretty(&own)?;
        std::fs::write(home.config_path(), text)?;
        Ok(())
    }
}
