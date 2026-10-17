//! Wire types of the Cuvier library protocol v0.1 (draft).
//!
//! They mirror `gustave-spec/library/protocol-v0.1.openapi.yaml`. Unknown fields are
//! ignored so that servers can extend answers without breaking older clients.

use std::collections::BTreeMap;

use cuvpkg::manifest::Tier;
use cuvpkg::{FileHash, Kind, Package, PackageId, PackageRef};
use serde::{Deserialize, Serialize};

/// Protocol name announced by `/.well-known/cuvier`.
pub const PROTOCOL: &str = "cuvier";
/// Protocol version implemented by this crate.
pub const PROTOCOL_VERSION: &str = "0.1";

/// `GET /.well-known/cuvier`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    /// Always `cuvier`.
    pub protocol: String,
    /// Protocol version (`0.1`).
    pub protocol_version: String,
    /// Base path of the versioned API (`/v1`).
    pub api: String,
    /// Human name of the server.
    pub name: String,
    /// Free description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// `public` or `authenticated`.
    #[serde(default = "default_read_access")]
    pub read_access: String,
    /// Supported optional features.
    #[serde(default)]
    pub features: Vec<String>,
}

fn default_read_access() -> String {
    "public".to_owned()
}

impl Discovery {
    /// A discovery document for a server named `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            protocol: PROTOCOL.to_owned(),
            protocol_version: PROTOCOL_VERSION.to_owned(),
            api: "/v1".to_owned(),
            name: name.into(),
            description: String::new(),
            read_access: default_read_access(),
            features: vec!["search".into(), "changes".into(), "keys".into()],
        }
    }
}

/// Location of a package archive: BLAKE3 hash of its bytes and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Archive {
    /// Hash of the archive bytes.
    pub hash: FileHash,
    /// Size in bytes.
    pub size: u64,
}

/// Manufacturer information of a summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManufacturerInfo {
    /// Manufacturer name.
    #[serde(default)]
    pub name: String,
    /// Part number.
    #[serde(default)]
    pub part_number: String,
    /// Verified by the server.
    #[serde(default)]
    pub verified: bool,
}

/// One version of a package, as listed by search and package routes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageSummary {
    /// Package id.
    pub id: PackageId,
    /// Version.
    pub version: semver::Version,
    /// Kind.
    pub kind: Kind,
    /// Localised names.
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    /// Classification paths.
    #[serde(default)]
    pub classification: Vec<String>,
    /// Tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// SPDX expression.
    pub license: String,
    /// Redistributable.
    pub redistributable: bool,
    /// Quality tier.
    #[serde(default)]
    pub tier: Tier,
    /// Quality score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<u32>,
    /// Manufacturer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<ManufacturerInfo>,
    /// Archive location.
    pub archive: Archive,
    /// Content hash (stable across servers).
    pub content_hash: FileHash,
    /// Signing key id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_by: Option<String>,
    /// Publication time (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    /// Retired version.
    #[serde(default)]
    pub yanked: bool,
    /// Server-side relevance (informational).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

impl PackageSummary {
    /// Builds the summary of a package whose archive bytes are `archive`.
    pub fn from_package(package: &Package, archive: &[u8]) -> cuvpkg::Result<Self> {
        let m = package.manifest();
        let signed_by = package.signature().and_then(|s| s.ok()).map(|s| s.key_id);
        let manufacturer = m.manufacturer.as_ref().map(|mf| ManufacturerInfo {
            name: mf.name.clone(),
            part_number: mf.part_number.clone(),
            verified: mf.verified,
        });
        Ok(Self {
            id: m.package.id.clone(),
            version: m.package.version.clone(),
            kind: m.package.kind,
            name: m.package.name.clone(),
            classification: m.package.classification.clone(),
            tags: m.package.tags.clone(),
            license: m.license.spdx.clone(),
            redistributable: m.license.redistributable,
            tier: m.quality.tier,
            quality_score: Some(m.quality.score),
            manufacturer,
            archive: Archive {
                hash: FileHash::of(archive),
                size: archive.len() as u64,
            },
            content_hash: package.content_hash()?,
            signed_by,
            published: None,
            yanked: false,
            score: None,
        })
    }

    /// `id@version` reference.
    pub fn package_ref(&self) -> PackageRef {
        PackageRef::new(self.id.clone(), self.version.clone())
    }

    /// Best display name: `fr`, then `en`, then any, then the id's name.
    pub fn display_name(&self, lang: &str) -> &str {
        self.name
            .get(lang)
            .or_else(|| self.name.get("en"))
            .or_else(|| self.name.values().next())
            .map_or(self.id.name(), String::as_str)
    }
}

/// `GET /v1/search` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResponse {
    /// Total number of matches.
    pub total: u64,
    /// Page number (1-based).
    pub page: u32,
    /// Page size.
    pub per_page: u32,
    /// Results of this page.
    pub results: Vec<PackageSummary>,
}

/// `GET /v1/package?id=` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageInfo {
    /// Package id.
    pub id: PackageId,
    /// Newest non-yanked version.
    #[serde(default)]
    pub latest: Option<semver::Version>,
    /// All versions, newest first.
    pub versions: Vec<PackageSummary>,
}

/// Type of a [`Change`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeType {
    /// A version was published.
    Published,
    /// A version was retired.
    Yanked,
    /// A retired version was restored.
    Unyanked,
    /// A signing key was added.
    KeyAdded,
    /// A signing key was revoked.
    KeyRevoked,
}

/// One entry of the change feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Strictly increasing sequence number.
    pub seq: u64,
    /// Time (RFC 3339).
    pub at: String,
    /// Change type.
    #[serde(rename = "type")]
    pub kind: ChangeType,
    /// Package id (package changes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<PackageId>,
    /// Version (package changes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<semver::Version>,
    /// Archive (published).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<Archive>,
    /// Key id (key changes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
}

/// `GET /v1/changes` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeFeed {
    /// Changes after the cursor, oldest first.
    pub changes: Vec<Change>,
    /// Cursor to pass as `since` next time.
    pub next: String,
    /// More changes are available right away.
    #[serde(default)]
    pub more: bool,
}

/// A signing key listed by a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEntry {
    /// Key id.
    pub key_id: String,
    /// Public key, text form `cuvier-ed25519-public-v1:…`.
    pub public_key: String,
    /// Label.
    #[serde(default)]
    pub label: String,
    /// Package id prefixes the key may sign (empty = any) — proposed v0.2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namespaces: Vec<String>,
    /// Time added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
}

/// A revoked key — proposed v0.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revocation {
    /// Key id.
    pub key_id: String,
    /// Revocation time (RFC 3339).
    #[serde(default)]
    pub revoked_at: String,
    /// `compromised`, `superseded`, `retired` or `other`.
    #[serde(default = "default_reason")]
    pub reason: String,
    /// Free comment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// Replacement key id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
}

fn default_reason() -> String {
    "other".to_owned()
}

/// `GET /v1/keys` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyList {
    /// Keys vouched for by the server.
    #[serde(default)]
    pub keys: Vec<KeyEntry>,
    /// Revoked keys — proposed v0.2.
    #[serde(default)]
    pub revoked: Vec<Revocation>,
    /// Last update (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
}

/// Search filters, shared by all backends.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Free text; every word must match.
    #[serde(default)]
    pub text: String,
    /// Kind filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    /// Classification prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Exact SPDX expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Minimum tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_tier: Option<Tier>,
    /// Family parameter filters (`d` → `M6`); ignored by the folder layout.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    /// Page (1-based).
    #[serde(default = "one")]
    pub page: u32,
    /// Page size (1..=100).
    #[serde(default = "twenty")]
    pub per_page: u32,
}

fn one() -> u32 {
    1
}
fn twenty() -> u32 {
    20
}

impl SearchQuery {
    /// A text query with default paging.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            page: 1,
            per_page: 20,
            ..Self::default()
        }
    }
}

/// Parses a tier name (`unrated`, `bronze`, `silver`, `gold`).
pub fn parse_tier(s: &str) -> Option<Tier> {
    match s {
        "unrated" => Some(Tier::Unrated),
        "bronze" => Some(Tier::Bronze),
        "silver" => Some(Tier::Silver),
        "gold" => Some(Tier::Gold),
        _ => None,
    }
}
