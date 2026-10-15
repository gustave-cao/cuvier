//! Error type of the `cuvpkg` crate.

use std::path::PathBuf;

/// Result alias using [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Errors raised while reading, writing, hashing or signing packages.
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
    /// The manifest could not be parsed.
    #[error("invalid manifest: {0}")]
    ManifestParse(String),
    /// The manifest could not be serialized.
    #[error("cannot serialize manifest: {0}")]
    ManifestSerialize(String),
    /// The package has no `cuvpkg.toml` at its root.
    #[error("missing manifest `cuvpkg.toml` at package root")]
    MissingManifest,
    /// An entry path is not allowed (absolute, `..`, bad folder, bad extension…).
    #[error("unsafe or disallowed path `{path}`: {reason}")]
    UnsafePath {
        /// Offending path (as found in the archive or directory).
        path: String,
        /// Why it was rejected.
        reason: String,
    },
    /// The same path appears twice in an archive.
    #[error("duplicate entry `{0}` in archive")]
    DuplicateEntry(String),
    /// A symbolic link was found.
    #[error("symbolic links are not allowed: `{0}`")]
    Symlink(String),
    /// A safety limit (size, count, ratio) was exceeded.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// The zip container is malformed.
    #[error("invalid archive: {0}")]
    Archive(String),
    /// An identifier could not be parsed.
    #[error("invalid identifier `{input}`: {reason}")]
    InvalidId {
        /// Offending input.
        input: String,
        /// Why it is invalid.
        reason: String,
    },
    /// A key or signature could not be decoded or did not verify.
    #[error("signature error: {0}")]
    Signature(String),
    /// Random number generation failed.
    #[error("random generator failure: {0}")]
    Random(String),
}

impl Error {
    /// Builds an [`Error::Io`] from a path and an I/O error.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn unsafe_path(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::UnsafePath {
            path: path.into(),
            reason: reason.into(),
        }
    }
}
