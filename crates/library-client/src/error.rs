//! Error types of the library client.

use std::path::PathBuf;

/// Result alias using [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Failure of one backend (server) call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    /// The resource does not exist on this server (HTTP 404 / missing file).
    #[error("not found: {0}")]
    NotFound(String),
    /// The server did not answer in time.
    #[error("timed out")]
    Timeout,
    /// The server could not be reached (connection refused, DNS, TLS, missing folder…).
    #[error("unreachable: {0}")]
    Unreachable(String),
    /// The server answered with an unexpected HTTP status.
    #[error("HTTP status {status}: {detail}")]
    Status {
        /// HTTP status code.
        status: u16,
        /// Problem detail or body excerpt.
        detail: String,
    },
    /// The answer is too large.
    #[error("response larger than {0} bytes")]
    TooLarge(u64),
    /// The answer does not follow the protocol.
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Errors raised by the library client.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Underlying I/O failure.
    #[error("I/O error on {path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Source error.
        #[source]
        source: std::io::Error,
    },
    /// Invalid configuration file or value.
    #[error("configuration error: {0}")]
    Config(String),
    /// A server call failed.
    #[error("server `{server}`: {source}")]
    Backend {
        /// Server name.
        server: String,
        /// Failure.
        #[source]
        source: BackendError,
    },
    /// No configured server (or the cache, offline) knows this package version.
    #[error("package `{0}` not found")]
    NotFound(String),
    /// Offline mode and the package is not in the local cache.
    #[error("offline: `{0}` is not in the local cache")]
    NotCached(String),
    /// Downloaded or cached bytes do not match the expected hash.
    #[error("hash mismatch for {what}: expected {expected}, got {actual}")]
    HashMismatch {
        /// What was checked.
        what: String,
        /// Expected hash.
        expected: String,
        /// Actual hash.
        actual: String,
    },
    /// The package was refused (integrity, identity, signature, revocation…).
    #[error("package `{package}` refused: {reason}")]
    Refused {
        /// Package reference.
        package: String,
        /// Why.
        reason: String,
    },
    /// The package format layer failed.
    #[error(transparent)]
    Package(#[from] cuvpkg::Error),
    /// Cache inconsistency or limit.
    #[error("cache error: {0}")]
    Cache(String),
    /// Some packages may not be redistributed (`redistributable = false` or connector
    /// provenance): the export (repository, project pack, shared document) is refused as a
    /// whole. Code [`crate::redistribution::NOT_REDISTRIBUTABLE`].
    #[error("{} not redistributable: {}; remove them before exporting (download them with your own account instead)", if blocked.len() == 1 { "package is" } else { "packages are" }, blocked.iter().map(|b| format!("`{}` ({}, {})", b.package, b.source, b.license)).collect::<Vec<_>>().join(", "))]
    NotRedistributable {
        /// Offending packages, in input order.
        blocked: Vec<crate::redistribution::Blocked>,
    },
}

impl Error {
    /// Builds an [`Error::Io`].
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Stable code (ADR-0021): `library.not_redistributable` for
    /// [`Error::NotRedistributable`], `generic` otherwise (no decision on those).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotRedistributable { .. } => crate::redistribution::NOT_REDISTRIBUTABLE,
            _ => "generic",
        }
    }

    /// Named parameters of the code (ADR-0021), sorted: for
    /// [`Error::NotRedistributable`], `packages` and `sources` (same order).
    pub fn params(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut p = serde_json::Map::new();
        if let Self::NotRedistributable { blocked } = self {
            let list = |f: fn(&crate::redistribution::Blocked) -> &str| {
                serde_json::Value::from(blocked.iter().map(|b| f(b).to_owned()).collect::<Vec<_>>())
            };
            p.insert("packages".into(), list(|b| &b.package));
            p.insert("sources".into(), list(|b| &b.source));
        }
        p
    }

    /// Whether this error means "the content was refused for security reasons" (bad hash,
    /// bad signature, revoked key, identity mismatch) rather than an operational failure.
    pub fn is_refusal(&self) -> bool {
        matches!(self, Self::HashMismatch { .. } | Self::Refused { .. })
    }
}
