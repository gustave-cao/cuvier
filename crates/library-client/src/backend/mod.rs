//! Server backends: HTTP(S) and the static folder layout (`file://`).

mod folder;
mod http;

use std::time::Duration;

use cuvpkg::{FileHash, PackageId};

pub use folder::{AddStatus, FolderBackend, FolderIndex, FolderRepository};
pub use http::HttpBackend;

use crate::config::ServerConfig;
use crate::error::{BackendError, Error, Result};
use crate::protocol::{ChangeFeed, Discovery, KeyList, PackageInfo, SearchQuery, SearchResponse};

/// Maximum size of a JSON answer (metadata, search, feeds).
pub const MAX_JSON_SIZE: u64 = 16 * 1024 * 1024;

/// Result of a backend call.
pub type BackendResult<T> = std::result::Result<T, BackendError>;

/// One library server, whatever its transport.
///
/// Implementations must be cheap to call from several threads at once.
pub trait Backend: Send + Sync {
    /// Base URL, for messages.
    fn url(&self) -> &str;
    /// `GET /.well-known/cuvier`.
    fn discovery(&self) -> BackendResult<Discovery>;
    /// `GET /v1/search`.
    fn search(&self, query: &SearchQuery) -> BackendResult<SearchResponse>;
    /// `GET /v1/package?id=`.
    fn package(&self, id: &PackageId) -> BackendResult<PackageInfo>;
    /// `GET /v1/blobs/b3/<hex>`: raw bytes, at most `max_size` (the caller checks the hash).
    fn blob(&self, hash: &FileHash, max_size: u64) -> BackendResult<Vec<u8>>;
    /// `GET /v1/changes?since=&limit=`.
    fn changes(&self, since: Option<&str>, limit: u32) -> BackendResult<ChangeFeed>;
    /// `GET /v1/keys`.
    fn keys(&self) -> BackendResult<KeyList>;
}

/// Opens the backend of a configured server.
///
/// `timeout` bounds metadata calls (connection + full answer); archive downloads use it
/// for connecting and for the first byte, then `download_timeout` for the body.
pub fn open(
    server: &ServerConfig,
    timeout: Duration,
    download_timeout: Duration,
) -> Result<Box<dyn Backend>> {
    if server.url.starts_with("file://") {
        let root = crate::fsutil::file_url_to_path(&server.url).ok_or_else(|| {
            Error::Config(format!(
                "server `{}`: invalid file URL `{}`",
                server.name, server.url
            ))
        })?;
        return Ok(Box::new(FolderBackend::new(root)));
    }
    let token = match &server.token_env {
        Some(var) => Some(std::env::var(var).map_err(|_| {
            Error::Config(format!(
                "server `{}`: environment variable `{var}` (token_env) is not set",
                server.name
            ))
        })?),
        None => None,
    };
    let proxy = match server.proxy.as_deref() {
        Some("none") => None,
        Some(p) => Some(p.to_owned()),
        None => crate::proxy::proxy_from_env(&server.url),
    };
    Ok(Box::new(HttpBackend::new(
        &server.url,
        timeout,
        download_timeout,
        proxy.as_deref(),
        token,
    )?))
}
