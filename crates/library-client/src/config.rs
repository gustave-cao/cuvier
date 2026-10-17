//! Client configuration (TOML).
//!
//! ```toml
//! offline = false
//! timeout_ms = 1500          # per-server timeout of searches and metadata calls
//! require_signature = true
//!
//! [cache]
//! dir = "/home/me/.cache/cuvier"   # optional
//! max_size = 2147483648            # bytes; least recently used archives are evicted
//!
//! [[server]]
//! name = "community"
//! url = "https://library.example.org"
//! priority = 50              # 0..=100, higher wins (company > manufacturer > community)
//! trust_keys = false         # also trust the signing keys this server lists
//! token_env = "CUVIER_TOKEN" # optional: bearer token read from this variable
//! # proxy = "none"           # optional: explicit proxy URL, or "none"
//!
//! [[trust.keys]]
//! key = "cuvier-ed25519-public-v1:…"
//! label = "me"
//!
//! [[trust.revoked]]
//! key_id = "0011223344556677"
//! reason = "compromised"
//! ```

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::protocol::Revocation;

/// Default per-server timeout (doc 06 §5).
pub const DEFAULT_TIMEOUT_MS: u64 = 1500;
/// Default cache size limit: 2 GiB.
pub const DEFAULT_CACHE_SIZE: u64 = 2 * 1024 * 1024 * 1024;
/// Default server priority.
pub const DEFAULT_PRIORITY: i32 = 50;
/// Name reserved for the local cache in search results.
pub const CACHE_SOURCE: &str = "cache";

/// Whole client configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConfig {
    /// Never contact servers; use the local cache only.
    #[serde(default)]
    pub offline: bool,
    /// Per-server timeout in milliseconds.
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    /// Refuse unsigned packages.
    #[serde(default = "yes")]
    pub require_signature: bool,
    /// Cache settings.
    #[serde(default)]
    pub cache: CacheConfig,
    /// Configured servers.
    #[serde(default, rename = "server", skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<ServerConfig>,
    /// Local trust store.
    #[serde(default)]
    pub trust: TrustConfig,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_MS
}
fn yes() -> bool {
    true
}
fn default_priority() -> i32 {
    DEFAULT_PRIORITY
}
fn default_cache_size() -> u64 {
    DEFAULT_CACHE_SIZE
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            offline: false,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            require_signature: true,
            cache: CacheConfig::default(),
            servers: Vec::new(),
            trust: TrustConfig::default(),
        }
    }
}

/// `[cache]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheConfig {
    /// Cache directory (default: [`default_cache_dir`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// Size limit in bytes.
    #[serde(default = "default_cache_size")]
    pub max_size: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            dir: None,
            max_size: DEFAULT_CACHE_SIZE,
        }
    }
}

/// One `[[server]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Short unique name (`[a-z0-9][a-z0-9_-]*`).
    pub name: String,
    /// Base URL: `https://…`, `http://…` or `file:///…` (folder layout).
    pub url: String,
    /// Priority 0..=100 (higher first).
    #[serde(default = "default_priority")]
    pub priority: i32,
    /// Disabled servers are kept in the file but never contacted.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Trust the signing keys listed by this server.
    #[serde(default)]
    pub trust_keys: bool,
    /// Environment variable holding a bearer token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
    /// Explicit proxy URL, or `none`; default: standard environment variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// Per-server timeout override (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl ServerConfig {
    /// A server with default settings.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            priority: DEFAULT_PRIORITY,
            enabled: true,
            trust_keys: false,
            token_env: None,
            proxy: None,
            timeout_ms: None,
        }
    }
}

/// `[trust]`: locally trusted keys and revocations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustConfig {
    /// Trusted public keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<TrustedKey>,
    /// Locally revoked keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked: Vec<Revocation>,
}

/// A locally trusted key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedKey {
    /// Text form `cuvier-ed25519-public-v1:…`.
    pub key: String,
    /// Label shown on verification.
    #[serde(default)]
    pub label: String,
}

impl ClientConfig {
    /// Parses and validates a TOML configuration.
    pub fn from_toml(text: &str) -> Result<Self> {
        let c: Self = toml::from_str(text).map_err(|e| Error::Config(e.to_string()))?;
        c.validate()?;
        Ok(c)
    }

    /// Serializes to TOML.
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))
    }

    /// Loads a file; a missing file yields the default configuration.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text).map_err(|e| match e {
                Error::Config(msg) => Error::Config(format!("{}: {msg}", path.display())),
                other => other,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::io(path, e)),
        }
    }

    /// Writes the configuration atomically (temporary file + rename).
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let text = format!(
            "# Cuvier library client configuration — see the library-client rustdoc.\n{}",
            self.to_toml()?
        );
        crate::fsutil::write_atomic(path, text.as_bytes())
    }

    /// Checks names, URLs and ranges.
    pub fn validate(&self) -> Result<()> {
        if self.timeout_ms == 0 {
            return Err(Error::Config("timeout_ms must be > 0".into()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for s in &self.servers {
            validate_server(s)?;
            if !seen.insert(s.name.as_str()) {
                return Err(Error::Config(format!("duplicate server name `{}`", s.name)));
            }
        }
        for k in &self.trust.keys {
            cuvpkg::PublicKey::from_text(&k.key)
                .map_err(|e| Error::Config(format!("trusted key `{}`: {e}", k.label)))?;
        }
        Ok(())
    }

    /// Looks up a server by name.
    pub fn server(&self, name: &str) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.name == name)
    }

    /// Adds a server; fails if the name exists or the entry is invalid.
    pub fn add_server(&mut self, server: ServerConfig) -> Result<()> {
        validate_server(&server)?;
        if self.server(&server.name).is_some() {
            return Err(Error::Config(format!(
                "server `{}` already exists",
                server.name
            )));
        }
        self.servers.push(server);
        Ok(())
    }

    /// Removes a server by name; returns it.
    pub fn remove_server(&mut self, name: &str) -> Result<ServerConfig> {
        let pos = self
            .servers
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| Error::Config(format!("no server named `{name}`")))?;
        Ok(self.servers.remove(pos))
    }

    /// Effective cache directory.
    pub fn cache_dir(&self) -> Result<PathBuf> {
        match &self.cache.dir {
            Some(d) => Ok(d.clone()),
            None => default_cache_dir()
                .ok_or_else(|| Error::Config("cannot determine a cache directory".into())),
        }
    }

    /// Effective timeout of a server.
    pub fn timeout_of(&self, server: &ServerConfig) -> Duration {
        Duration::from_millis(server.timeout_ms.unwrap_or(self.timeout_ms).max(1))
    }
}

fn validate_server(s: &ServerConfig) -> Result<()> {
    let name_ok = !s.name.is_empty()
        && s.name.len() <= 40
        && s.name.as_bytes()[0].is_ascii_alphanumeric()
        && s.name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !name_ok {
        return Err(Error::Config(format!(
            "invalid server name `{}` (expected [a-z0-9][a-z0-9_-]*, max 40)",
            s.name
        )));
    }
    if s.name == CACHE_SOURCE {
        return Err(Error::Config(format!(
            "`{CACHE_SOURCE}` is reserved for the local cache"
        )));
    }
    if !(s.url.starts_with("https://")
        || s.url.starts_with("http://")
        || s.url.starts_with("file://"))
    {
        return Err(Error::Config(format!(
            "server `{}`: URL must start with https://, http:// or file://",
            s.name
        )));
    }
    if !(0..=100).contains(&s.priority) {
        return Err(Error::Config(format!(
            "server `{}`: priority must be within 0..=100",
            s.name
        )));
    }
    Ok(())
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Default configuration file: `$CUVIER_CONFIG`, else `$XDG_CONFIG_HOME/cuvier/client.toml`,
/// `~/.config/cuvier/client.toml` or `%APPDATA%\cuvier\client.toml`.
pub fn default_config_path() -> Option<PathBuf> {
    if let Some(p) = env_path("CUVIER_CONFIG") {
        return Some(p);
    }
    let base = env_path("XDG_CONFIG_HOME")
        .or_else(|| env_path("APPDATA"))
        .or_else(|| env_path("HOME").map(|h| h.join(".config")))?;
    Some(base.join("cuvier").join("client.toml"))
}

/// Default cache directory: `$CUVIER_CACHE_DIR`, else `$XDG_CACHE_HOME/cuvier`,
/// `~/.cache/cuvier` or `%LOCALAPPDATA%\cuvier\cache`.
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(p) = env_path("CUVIER_CACHE_DIR") {
        return Some(p);
    }
    if let Some(p) = env_path("XDG_CACHE_HOME") {
        return Some(p.join("cuvier"));
    }
    if let Some(p) = env_path("LOCALAPPDATA") {
        return Some(p.join("cuvier").join("cache"));
    }
    env_path("HOME").map(|h| h.join(".cache").join("cuvier"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let text = r#"
            timeout_ms = 800
            [cache]
            max_size = 1000
            [[server]]
            name = "corp"
            url = "https://lib.corp.example"
            priority = 90
            trust_keys = true
            [[server]]
            name = "usb"
            url = "file:///media/usb/lib"
        "#;
        let c = ClientConfig::from_toml(text).expect("valid");
        assert!(c.require_signature);
        assert_eq!(c.servers.len(), 2);
        assert_eq!(c.servers[1].priority, DEFAULT_PRIORITY);
        assert_eq!(c.timeout_of(&c.servers[0]), Duration::from_millis(800));
        let back = ClientConfig::from_toml(&c.to_toml().expect("ser")).expect("parse");
        assert_eq!(back, c);
    }

    #[test]
    fn rejects_bad_entries() {
        for bad in [
            "[[server]]\nname = \"Bad\"\nurl = \"https://x\"",
            "[[server]]\nname = \"cache\"\nurl = \"https://x\"",
            "[[server]]\nname = \"a\"\nurl = \"ftp://x\"",
            "[[server]]\nname = \"a\"\nurl = \"https://x\"\npriority = 101",
            "[[server]]\nname = \"a\"\nurl = \"https://x\"\n[[server]]\nname = \"a\"\nurl = \"https://y\"",
            "unknown = 1",
            "timeout_ms = 0",
            "[[trust.keys]]\nkey = \"nope\"",
        ] {
            assert!(ClientConfig::from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn add_remove() {
        let mut c = ClientConfig::default();
        c.add_server(ServerConfig::new("a", "https://a"))
            .expect("add");
        assert!(c.add_server(ServerConfig::new("a", "https://b")).is_err());
        assert_eq!(c.remove_server("a").expect("rm").url, "https://a");
        assert!(c.remove_server("a").is_err());
    }
}
