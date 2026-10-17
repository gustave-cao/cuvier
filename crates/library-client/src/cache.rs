//! Content-addressed local cache.
//!
//! ```text
//! <dir>/
//! ├── index.json            entries (id@version → archive, summary, last access)
//! ├── blobs/<aa>/<hex>      archives, named by the BLAKE3 hash of their bytes
//! └── keys/<server>.json    last key list received from each server (offline revocations)
//! ```
//!
//! Every read re-hashes the archive: a corrupted blob is deleted and reported. When the
//! total size exceeds the limit, least recently used entries are evicted. The index is
//! written atomically; the cache is meant for one process at a time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cuvpkg::{FileHash, PackageRef};
use serde::{Deserialize, Serialize};

use crate::error::{BackendError, Error, Result};
use crate::fsutil::{read_limited, rfc3339, unix_now, write_atomic};
use crate::protocol::{Archive, KeyList, PackageSummary, SearchQuery};
use crate::search::search_local;

const INDEX_FILE: &str = "index.json";
const INDEX_VERSION: u32 = 1;

/// One cached package version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheEntry {
    /// Summary (as announced by the source, archive hash verified).
    pub summary: PackageSummary,
    /// Archive location in the cache.
    pub archive: Archive,
    /// Server it was downloaded from.
    pub server: String,
    /// Download time (RFC 3339).
    pub fetched: String,
    /// LRU counter: higher = used more recently.
    pub last_access: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheIndex {
    version: u32,
    seq: u64,
    #[serde(default)]
    entries: BTreeMap<String, CacheEntry>,
}

/// The local cache.
#[derive(Debug)]
pub struct Cache {
    dir: PathBuf,
    max_size: u64,
    index: CacheIndex,
}

impl Cache {
    /// Opens (without creating anything) the cache in `dir`.
    pub fn open(dir: impl Into<PathBuf>, max_size: u64) -> Result<Self> {
        let dir = dir.into();
        let path = dir.join(INDEX_FILE);
        let index = match read_limited(&path, 64 * 1024 * 1024) {
            Ok(bytes) => {
                let idx: CacheIndex = serde_json::from_slice(&bytes)
                    .map_err(|e| Error::Cache(format!("{}: {e}", path.display())))?;
                if idx.version != INDEX_VERSION {
                    return Err(Error::Cache(format!(
                        "{}: unsupported index version {}",
                        path.display(),
                        idx.version
                    )));
                }
                idx
            }
            Err(BackendError::NotFound(_)) => CacheIndex {
                version: INDEX_VERSION,
                ..CacheIndex::default()
            },
            Err(e) => return Err(Error::Cache(e.to_string())),
        };
        Ok(Self {
            dir,
            max_size,
            index,
        })
    }

    /// Cache directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Size limit in bytes.
    pub fn max_size(&self) -> u64 {
        self.max_size
    }

    /// Path of the archive with this hash.
    pub fn blob_path(&self, hash: &FileHash) -> PathBuf {
        let hex = hash.to_hex();
        self.dir.join("blobs").join(&hex[..2]).join(hex)
    }

    /// All entries, ordered by reference.
    pub fn entries(&self) -> impl Iterator<Item = &CacheEntry> {
        self.index.entries.values()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.index.entries.len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.index.entries.is_empty()
    }

    /// Total size of cached archives.
    pub fn total_size(&self) -> u64 {
        self.index.entries.values().map(|e| e.archive.size).sum()
    }

    /// Entry of a reference.
    pub fn entry(&self, r: &PackageRef) -> Option<&CacheEntry> {
        self.index.entries.get(&r.to_string())
    }

    /// Newest cached version of a package id.
    pub fn latest(&self, id: &cuvpkg::PackageId) -> Option<&CacheEntry> {
        self.index
            .entries
            .values()
            .filter(|e| e.summary.id == *id)
            .max_by(|a, b| a.summary.version.cmp(&b.summary.version))
    }

    /// Searches cached summaries (same rules as the folder backend).
    pub fn search(&self, query: &SearchQuery) -> Vec<PackageSummary> {
        let all: Vec<PackageSummary> = self
            .index
            .entries
            .values()
            .map(|e| e.summary.clone())
            .collect();
        let mut q = query.clone();
        q.page = 1;
        q.per_page = 100;
        search_local(&all, &q).1
    }

    /// Reads and verifies a cached archive. A corrupted or missing blob is removed from
    /// the index (call [`save`](Self::save) to persist) and reported as an error.
    pub fn read(&mut self, r: &PackageRef) -> Result<Option<Vec<u8>>> {
        let key = r.to_string();
        let Some(entry) = self.index.entries.get(&key) else {
            return Ok(None);
        };
        let expected = entry.archive.hash;
        let path = self.blob_path(&expected);
        let bytes = match read_limited(&path, entry.archive.size.max(1)) {
            Ok(b) => b,
            Err(e) => {
                self.index.entries.remove(&key);
                let _ = std::fs::remove_file(&path);
                return Err(Error::Cache(format!(
                    "cached archive of {key} unreadable: {e}"
                )));
            }
        };
        let actual = FileHash::of(&bytes);
        if actual != expected {
            self.index.entries.remove(&key);
            let _ = std::fs::remove_file(&path);
            return Err(Error::HashMismatch {
                what: format!("cached archive of {key}"),
                expected: expected.to_string(),
                actual: actual.to_string(),
            });
        }
        self.index.seq += 1;
        let seq = self.index.seq;
        if let Some(e) = self.index.entries.get_mut(&key) {
            e.last_access = seq;
        }
        Ok(Some(bytes))
    }

    /// Stores a verified archive and evicts least recently used entries if needed.
    /// Returns the references evicted. The index is saved.
    pub fn insert(
        &mut self,
        summary: PackageSummary,
        server: &str,
        bytes: &[u8],
    ) -> Result<Vec<String>> {
        let size = bytes.len() as u64;
        if size > self.max_size {
            return Err(Error::Cache(format!(
                "archive of {} bytes exceeds the cache limit of {} bytes",
                size, self.max_size
            )));
        }
        let archive = Archive {
            hash: FileHash::of(bytes),
            size,
        };
        let path = self.blob_path(&archive.hash);
        write_atomic(&path, bytes)?;
        self.index.seq += 1;
        let key = summary.package_ref().to_string();
        self.index.entries.insert(
            key.clone(),
            CacheEntry {
                summary,
                archive,
                server: server.to_owned(),
                fetched: rfc3339(unix_now()),
                last_access: self.index.seq,
            },
        );
        let mut evicted = Vec::new();
        while self.total_size() > self.max_size {
            let victim = self
                .index
                .entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, e)| e.last_access)
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else { break };
            self.remove_entry(&victim);
            evicted.push(victim);
        }
        self.save()?;
        Ok(evicted)
    }

    fn remove_entry(&mut self, key: &str) {
        if let Some(e) = self.index.entries.remove(key) {
            let still_used = self
                .index
                .entries
                .values()
                .any(|o| o.archive.hash == e.archive.hash);
            if !still_used {
                let _ = std::fs::remove_file(self.blob_path(&e.archive.hash));
            }
        }
    }

    /// Removes every entry (and blob). With `dry_run`, only reports what would be
    /// removed. Returns the number of entries and bytes.
    pub fn clear(&mut self, dry_run: bool) -> Result<(usize, u64)> {
        let counts = (self.len(), self.total_size());
        if dry_run {
            return Ok(counts);
        }
        self.index.entries.clear();
        let blobs = self.dir.join("blobs");
        if blobs.exists() {
            std::fs::remove_dir_all(&blobs).map_err(|e| Error::io(&blobs, e))?;
        }
        if self.dir.join(INDEX_FILE).exists() {
            self.save()?;
        }
        Ok(counts)
    }

    /// Persists the index.
    pub fn save(&self) -> Result<()> {
        let text =
            serde_json::to_vec_pretty(&self.index).map_err(|e| Error::Cache(e.to_string()))?;
        write_atomic(&self.dir.join(INDEX_FILE), &text)
    }

    /// Last key list saved for `server`.
    pub fn key_list(&self, server: &str) -> Option<KeyList> {
        let bytes = read_limited(
            &self.dir.join("keys").join(format!("{server}.json")),
            16 << 20,
        )
        .ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Saves the key list of `server`.
    pub fn save_key_list(&self, server: &str, list: &KeyList) -> Result<()> {
        let text = serde_json::to_vec_pretty(list).map_err(|e| Error::Cache(e.to_string()))?;
        write_atomic(&self.dir.join("keys").join(format!("{server}.json")), &text)
    }
}
