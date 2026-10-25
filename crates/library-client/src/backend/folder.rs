//! Static folder layout (`file://` servers) — reader and reference writer.
//!
//! ```text
//! <root>/
//! ├── .well-known/cuvier.json          Discovery
//! └── v1/
//!     ├── index.json                   { "packages": [PackageSummary…] } (all versions)
//!     ├── packages/<id>/_index.json    PackageInfo
//!     ├── blobs/b3/<hex>               archives
//!     ├── changes.json                 full ChangeFeed
//!     └── keys.json                    KeyList
//! ```
//!
//! See `gustave-spec/library/protocol.md` §5. The same tree can be served by any static
//! HTTP server for blobs, packages and keys (search then needs a real server).

use std::path::{Path, PathBuf};

use cuvpkg::{FileHash, Package, PackageId, PackageRef, PublicKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{Backend, BackendResult, MAX_JSON_SIZE};
use crate::error::{BackendError, Error, Result};
use crate::fsutil::{read_limited, rfc3339, unix_now, write_atomic};
use crate::protocol::{
    Archive, Change, ChangeFeed, ChangeType, Discovery, KeyEntry, KeyList, PackageInfo,
    PackageSummary, Revocation, SearchQuery, SearchResponse,
};
use crate::search::search_local;

const DISCOVERY: &str = ".well-known/cuvier.json";
const INDEX: &str = "v1/index.json";
const CHANGES: &str = "v1/changes.json";
const KEYS: &str = "v1/keys.json";

/// Content of `v1/index.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderIndex {
    /// Every version of every package.
    #[serde(default)]
    pub packages: Vec<PackageSummary>,
}

fn package_index_path(root: &Path, id: &PackageId) -> PathBuf {
    let mut p = root.join("v1").join("packages").join(id.server());
    for ns in id.namespace() {
        p.push(ns);
    }
    p.join(id.name()).join("_index.json")
}

fn blob_path(root: &Path, hash: &FileHash) -> PathBuf {
    root.join("v1").join("blobs").join("b3").join(hash.to_hex())
}

/// Reader of a folder-layout server.
#[derive(Debug, Clone)]
pub struct FolderBackend {
    root: PathBuf,
    url: String,
}

impl FolderBackend {
    /// A backend reading `root`.
    pub fn new(root: PathBuf) -> Self {
        let url = crate::fsutil::path_to_file_url(&root);
        Self { root, url }
    }

    fn check_root(&self) -> BackendResult<()> {
        if self.root.is_dir() {
            Ok(())
        } else {
            Err(BackendError::Unreachable(format!(
                "folder {} does not exist",
                self.root.display()
            )))
        }
    }

    fn json<T: DeserializeOwned>(&self, rel: &Path) -> BackendResult<T> {
        self.check_root()?;
        let path = self.root.join(rel);
        let bytes = read_limited(&path, MAX_JSON_SIZE)?;
        serde_json::from_slice(&bytes)
            .map_err(|e| BackendError::Protocol(format!("{}: {e}", path.display())))
    }
}

impl Backend for FolderBackend {
    fn url(&self) -> &str {
        &self.url
    }

    fn discovery(&self) -> BackendResult<Discovery> {
        self.json(Path::new(DISCOVERY))
    }

    fn search(&self, query: &SearchQuery) -> BackendResult<SearchResponse> {
        let index: FolderIndex = self.json(Path::new(INDEX))?;
        let (total, results) = search_local(&index.packages, query);
        Ok(SearchResponse {
            total,
            page: query.page.max(1),
            per_page: query.per_page.clamp(1, 100),
            results,
        })
    }

    fn package(&self, id: &PackageId) -> BackendResult<PackageInfo> {
        self.check_root()?;
        let rel = package_index_path(Path::new(""), id);
        self.json(&rel)
    }

    fn blob(&self, hash: &FileHash, max_size: u64) -> BackendResult<Vec<u8>> {
        self.check_root()?;
        read_limited(&blob_path(&self.root, hash), max_size)
    }

    fn changes(&self, since: Option<&str>, limit: u32) -> BackendResult<ChangeFeed> {
        let feed: ChangeFeed = self.json(Path::new(CHANGES))?;
        let after: u64 = match since {
            None => 0,
            Some(s) => s
                .parse()
                .map_err(|_| BackendError::Protocol(format!("invalid cursor `{s}`")))?,
        };
        let limit = limit.clamp(1, 1000) as usize;
        let pending: Vec<Change> = feed.changes.into_iter().filter(|c| c.seq > after).collect();
        let more = pending.len() > limit;
        let changes: Vec<Change> = pending.into_iter().take(limit).collect();
        let next = changes.last().map_or(after, |c| c.seq).to_string();
        Ok(ChangeFeed {
            changes,
            next,
            more,
        })
    }

    fn keys(&self) -> BackendResult<KeyList> {
        match self.json(Path::new(KEYS)) {
            Err(BackendError::NotFound(_)) => Ok(KeyList::default()),
            other => other,
        }
    }
}

/// What [`FolderRepository::add_package`] did (or would do).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AddStatus {
    /// New version published.
    Added,
    /// The same archive was already published (idempotent).
    AlreadyPresent,
}

/// Reference writer of the folder layout (used by `cuvier repo` and by tests).
///
/// It is single-writer: concurrent writers on the same folder are not supported.
#[derive(Debug, Clone)]
pub struct FolderRepository {
    root: PathBuf,
}

impl FolderRepository {
    /// Opens `root`, creating the layout (with server name `name`) if it does not exist.
    /// With `dry_run`, nothing is written.
    pub fn create(root: impl Into<PathBuf>, name: &str, dry_run: bool) -> Result<Self> {
        let repo = Self { root: root.into() };
        if !dry_run && !repo.root.join(DISCOVERY).exists() {
            repo.write_json(DISCOVERY, &Discovery::new(name))?;
            repo.write_json(INDEX, &FolderIndex::default())?;
            repo.write_json(
                CHANGES,
                &ChangeFeed {
                    changes: vec![],
                    next: "0".into(),
                    more: false,
                },
            )?;
            repo.write_json(KEYS, &KeyList::default())?;
        }
        Ok(repo)
    }

    /// Root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn write_json<T: Serialize>(&self, rel: impl AsRef<Path>, value: &T) -> Result<()> {
        let text = serde_json::to_vec_pretty(value).map_err(|e| Error::Cache(e.to_string()))?;
        write_atomic(&self.root.join(rel), &text)
    }

    fn read_json<T: DeserializeOwned + Default>(&self, rel: impl AsRef<Path>) -> Result<T> {
        let path = self.root.join(rel);
        match read_limited(&path, MAX_JSON_SIZE) {
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|e| Error::Config(format!("{}: {e}", path.display()))),
            Err(BackendError::NotFound(_)) => Ok(T::default()),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    fn feed(&self) -> Result<ChangeFeed> {
        let path = self.root.join(CHANGES);
        match read_limited(&path, MAX_JSON_SIZE) {
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|e| Error::Config(format!("{}: {e}", path.display()))),
            Err(BackendError::NotFound(_)) => Ok(ChangeFeed {
                changes: vec![],
                next: "0".into(),
                more: false,
            }),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    fn push_change(&self, mut change: Change) -> Result<()> {
        let mut feed = self.feed()?;
        change.seq = feed.changes.last().map_or(0, |c| c.seq) + 1;
        feed.next = change.seq.to_string();
        feed.changes.push(change);
        self.write_json(CHANGES, &feed)
    }

    fn info(&self, id: &PackageId) -> Result<Option<PackageInfo>> {
        let path = package_index_path(&self.root, id);
        match read_limited(&path, MAX_JSON_SIZE) {
            Ok(b) => serde_json::from_slice(&b)
                .map(Some)
                .map_err(|e| Error::Config(format!("{}: {e}", path.display()))),
            Err(BackendError::NotFound(_)) => Ok(None),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    fn write_info(&self, info: &mut PackageInfo) -> Result<()> {
        info.versions.sort_by(|a, b| b.version.cmp(&a.version));
        info.latest = info
            .versions
            .iter()
            .find(|v| !v.yanked)
            .map(|v| v.version.clone());
        let path = package_index_path(&self.root, &info.id);
        let text = serde_json::to_vec_pretty(info).map_err(|e| Error::Cache(e.to_string()))?;
        write_atomic(&path, &text)
    }

    fn update_index(&self, summary: &PackageSummary) -> Result<()> {
        let mut index: FolderIndex = self.read_json(INDEX)?;
        index
            .packages
            .retain(|p| !(p.id == summary.id && p.version == summary.version));
        index.packages.push(summary.clone());
        index
            .packages
            .sort_by(|a, b| a.id.cmp(&b.id).then(b.version.cmp(&a.version)));
        self.write_json(INDEX, &index)
    }

    /// Publishes a package (its deterministic archive). Versions are immutable: adding a
    /// different archive for an existing `id@version` is refused. With `dry_run`, nothing
    /// is written and the outcome that would result is returned. A package that may not
    /// be redistributed is refused ([`Error::NotRedistributable`]), dry run included.
    pub fn add_package(
        &self,
        package: &Package,
        dry_run: bool,
    ) -> Result<(AddStatus, PackageSummary)> {
        // Publier dans un dépôt, c'est redistribuer : refusé avant toute écriture.
        crate::redistribution::check_redistributable([package.manifest()])?;
        let archive = package.to_zip_bytes()?;
        let mut summary = PackageSummary::from_package(package, &archive)?;
        let mut info = self.info(&summary.id)?.unwrap_or_else(|| PackageInfo {
            id: summary.id.clone(),
            latest: None,
            versions: vec![],
        });
        if let Some(existing) = info.versions.iter().find(|v| v.version == summary.version) {
            if existing.archive.hash == summary.archive.hash {
                return Ok((AddStatus::AlreadyPresent, existing.clone()));
            }
            return Err(Error::Refused {
                package: summary.package_ref().to_string(),
                reason:
                    "this version already exists with a different archive (versions are immutable)"
                        .into(),
            });
        }
        let now = rfc3339(unix_now());
        summary.published = Some(now.clone());
        if dry_run {
            return Ok((AddStatus::Added, summary));
        }
        write_atomic(&blob_path(&self.root, &summary.archive.hash), &archive)?;
        info.versions.push(summary.clone());
        self.write_info(&mut info)?;
        self.update_index(&summary)?;
        self.push_change(Change {
            seq: 0,
            at: now,
            kind: ChangeType::Published,
            id: Some(summary.id.clone()),
            version: Some(summary.version.clone()),
            archive: Some(summary.archive),
            key_id: None,
        })?;
        Ok((AddStatus::Added, summary))
    }

    /// Marks a version as retired (still downloadable, hidden from search).
    pub fn yank(&self, r: &PackageRef) -> Result<()> {
        let mut info = self
            .info(&r.id)?
            .ok_or_else(|| Error::NotFound(r.to_string()))?;
        let v = info
            .versions
            .iter_mut()
            .find(|v| v.version == r.version)
            .ok_or_else(|| Error::NotFound(r.to_string()))?;
        v.yanked = true;
        let summary = v.clone();
        self.write_info(&mut info)?;
        self.update_index(&summary)?;
        self.push_change(Change {
            seq: 0,
            at: rfc3339(unix_now()),
            kind: ChangeType::Yanked,
            id: Some(r.id.clone()),
            version: Some(r.version.clone()),
            archive: None,
            key_id: None,
        })
    }

    /// Lists a signing key in `keys.json` (proposed v0.2 `namespaces` restriction).
    pub fn add_key(&self, key: &PublicKey, label: &str, namespaces: Vec<String>) -> Result<()> {
        let mut list: KeyList = self.read_json(KEYS)?;
        let key_id = key.key_id();
        list.keys.retain(|k| k.key_id != key_id);
        let now = rfc3339(unix_now());
        list.keys.push(KeyEntry {
            key_id: key_id.clone(),
            public_key: key.to_text(),
            label: label.to_owned(),
            namespaces,
            added: Some(now.clone()),
        });
        list.updated = Some(now.clone());
        self.write_json(KEYS, &list)?;
        self.push_change(Change {
            seq: 0,
            at: now,
            kind: ChangeType::KeyAdded,
            id: None,
            version: None,
            archive: None,
            key_id: Some(key_id),
        })
    }

    /// Adds a key to the revocation list of `keys.json` (proposed v0.2).
    pub fn revoke_key(&self, key_id: &str, reason: &str, comment: &str) -> Result<()> {
        let mut list: KeyList = self.read_json(KEYS)?;
        let now = rfc3339(unix_now());
        list.revoked.retain(|r| r.key_id != key_id);
        list.revoked.push(Revocation {
            key_id: key_id.to_owned(),
            revoked_at: now.clone(),
            reason: reason.to_owned(),
            comment: comment.to_owned(),
            superseded_by: None,
        });
        list.updated = Some(now.clone());
        self.write_json(KEYS, &list)?;
        self.push_change(Change {
            seq: 0,
            at: now,
            kind: ChangeType::KeyRevoked,
            id: None,
            version: None,
            archive: None,
            key_id: Some(key_id.to_owned()),
        })
    }

    /// Overwrites the stored archive of `hash` (tests: simulating a corrupted server).
    #[doc(hidden)]
    pub fn corrupt_blob(&self, archive: &Archive, bytes: &[u8]) -> Result<()> {
        write_atomic(&blob_path(&self.root, &archive.hash), bytes)
    }
}
