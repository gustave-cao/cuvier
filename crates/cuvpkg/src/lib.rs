//! # cuvpkg — the Cuvier package format
//!
//! A Cuvier package (`.cuvpkg`) bundles one library component (part, parametric family,
//! electrical device, tool, …) together with its manifest (`cuvpkg.toml`), its files
//! (geometry, electrical data, drawings, documents, thumbnails) and an optional ed25519
//! `SIGNATURE`.
//!
//! A package exists either as a **directory** or as a **deterministic zip archive**
//! (identical content always yields identical bytes).
//!
//! Main entry points:
//! - [`Manifest`]: the `cuvpkg.toml` data model (serde/TOML) and its structural validation;
//! - [`Package`]: an in-memory package, read/written as a directory or archive with safe
//!   extraction ([`Limits`], [`layout`] rules);
//! - [`integrity`]: BLAKE3 file hashes and their verification against `[files]`;
//! - [`signature`]: ed25519 signing keys, `SIGNATURE` files and [`signature::TrustStore`];
//! - [`id`]: package identifiers (`server/namespace/name@version`);
//! - [`license`]: built-in SPDX licence table and redistributability rules;
//! - [`units`]: a tiny quantity parser used to validate family parameters.

pub mod error;
pub mod id;
pub mod integrity;
pub mod layout;
pub mod license;
pub mod manifest;
pub mod package;
pub mod signature;
pub mod units;

pub use error::{Error, Result};
pub use id::{PackageId, PackageRef};
pub use integrity::{FileHash, IntegrityReport};
pub use manifest::{Kind, Manifest, ManifestProblem};
pub use package::{Limits, Package};
pub use signature::{PackageSignature, PublicKey, SigningKey, TrustStore};

/// File name of the manifest at the root of every package.
pub const MANIFEST_FILE: &str = "cuvpkg.toml";
/// File name of the detached signature at the root of a package.
pub const SIGNATURE_FILE: &str = "SIGNATURE";
/// Conventional file extension of packed archives.
pub const ARCHIVE_EXTENSION: &str = "cuvpkg";
