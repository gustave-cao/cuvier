//! # library-client — Cuvier library client
//!
//! Client side of the federated component library (doc 06 §5,
//! `gustave-spec/library/protocol.md`):
//!
//! - [`config`]: multi-server configuration (TOML), default paths;
//! - [`backend`]: HTTP(S) servers ([`backend::HttpBackend`], rustls, proxies from the
//!   standard environment variables) and the static folder layout
//!   ([`backend::FolderBackend`], `file://` URLs; [`backend::FolderRepository`] writes it);
//! - [`client::Client`]: federated search (all servers concurrently, per-server
//!   timeouts, merge by `id@version`, ranking), verified downloads (archive hash,
//!   identity, `[files]` integrity, ed25519 signature, revocations), offline mode;
//! - [`cache`]: content-addressed cache (BLAKE3, size limit with LRU eviction,
//!   integrity check on every read);
//! - [`trust`]: trusted keys, namespace restrictions and revocations;
//! - [`redistribution`]: guard refusing any export of a package that may not be
//!   redistributed (`redistributable = false`, connector provenance);
//! - [`protocol`]: wire types of the protocol v0.1 (draft, to be validated).
//!
//! Package metadata and files are untrusted data: nothing in them is ever executed.

pub mod backend;
pub mod cache;
pub mod client;
pub mod config;
pub mod error;
mod fsutil;
pub mod protocol;
pub mod proxy;
pub mod redistribution;
pub mod search;
pub mod trust;

pub use cache::Cache;
pub use client::{Client, ClientOptions, Fetched, OutcomeStatus, SearchResults, ServerOutcome};
pub use config::{ClientConfig, ServerConfig};
pub use error::{BackendError, Error, Result};
pub use protocol::SearchQuery;
pub use trust::{TrustPolicy, Verification};

/// Converts a local directory path into a `file://` server URL.
pub fn folder_url(path: &std::path::Path) -> String {
    fsutil::path_to_file_url(path)
}
