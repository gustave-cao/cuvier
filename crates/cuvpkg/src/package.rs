//! In-memory packages and their directory / archive representations.
//!
//! Reading is defensive: every path goes through [`crate::layout`] rules, symbolic
//! links are refused, and [`Limits`] bound the number of files, their sizes and the
//! compression ratio (zip bombs). Archives are written deterministically: entries are
//! sorted, timestamps fixed to 1980-01-01 and permissions fixed, so identical content
//! always produces identical bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::error::{Error, Result};
use crate::integrity::{self, FileHash, IntegrityReport};
use crate::layout;
use crate::manifest::Manifest;
use crate::{MANIFEST_FILE, SIGNATURE_FILE};

/// Safety limits applied when reading packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Maximum size of an archive file, in bytes.
    pub max_archive_size: u64,
    /// Maximum total uncompressed size of all files, in bytes.
    pub max_total_size: u64,
    /// Maximum size of one file, in bytes.
    pub max_file_size: u64,
    /// Maximum number of entries (files and directories).
    pub max_files: usize,
    /// Maximum compression ratio (uncompressed / compressed) of one entry…
    pub max_ratio: u64,
    /// …checked only for entries larger than this many bytes.
    pub ratio_threshold: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_archive_size: 256 * 1024 * 1024,
            max_total_size: 512 * 1024 * 1024,
            max_file_size: 256 * 1024 * 1024,
            max_files: 2_000,
            max_ratio: 100,
            ratio_threshold: 1024 * 1024,
        }
    }
}

/// An in-memory package: manifest, files and optional signature.
///
/// `files` never contains `cuvpkg.toml` nor `SIGNATURE`; their contents are held in
/// [`manifest_text`](Self::manifest_text) and [`signature_text`](Self::signature_text).
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    manifest: Manifest,
    manifest_text: String,
    files: BTreeMap<String, Vec<u8>>,
    signature_text: Option<String>,
}

impl Package {
    /// Creates a package from a manifest (serialized canonically) without files.
    pub fn new(manifest: Manifest) -> Result<Self> {
        let manifest_text = manifest.to_toml()?;
        Ok(Self {
            manifest,
            manifest_text,
            files: BTreeMap::new(),
            signature_text: None,
        })
    }

    /// Builds a package from the raw manifest text and files (paths are validated).
    pub fn from_parts(
        manifest_text: String,
        files: BTreeMap<String, Vec<u8>>,
        signature_text: Option<String>,
    ) -> Result<Self> {
        let manifest = Manifest::from_toml(&manifest_text)?;
        for path in files.keys() {
            if path == MANIFEST_FILE || path == SIGNATURE_FILE {
                return Err(Error::unsafe_path(path, "reserved file name"));
            }
            layout::check_file_path(path)?;
        }
        Ok(Self {
            manifest,
            manifest_text,
            files,
            signature_text,
        })
    }

    /// Parsed manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Raw manifest text, as stored in `cuvpkg.toml`.
    pub fn manifest_text(&self) -> &str {
        &self.manifest_text
    }

    /// Replaces the manifest (re-serialized canonically; comments are lost).
    pub fn set_manifest(&mut self, manifest: Manifest) -> Result<()> {
        self.manifest_text = manifest.to_toml()?;
        self.manifest = manifest;
        Ok(())
    }

    /// Files other than the manifest and the signature, keyed by relative path.
    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }

    /// Content of one file.
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// Adds or replaces a file (path validated against layout rules). Does not update
    /// `[files]`; call [`update_file_hashes`](Self::update_file_hashes) afterwards.
    pub fn insert_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        if path == MANIFEST_FILE || path == SIGNATURE_FILE {
            return Err(Error::unsafe_path(path, "reserved file name"));
        }
        layout::check_file_path(path)?;
        self.files.insert(path.to_owned(), bytes);
        Ok(())
    }

    /// Removes a file, returning its content.
    pub fn remove_file(&mut self, path: &str) -> Option<Vec<u8>> {
        self.files.remove(path)
    }

    /// Raw `SIGNATURE` text, if any.
    pub fn signature_text(&self) -> Option<&str> {
        self.signature_text.as_deref()
    }

    /// Sets or clears the raw `SIGNATURE` text.
    pub fn set_signature_text(&mut self, text: Option<String>) {
        self.signature_text = text;
    }

    /// Recomputes `[files]` from the actual content and rewrites the manifest text,
    /// preserving its formatting and comments. Any existing signature is dropped, since it
    /// would no longer match. Returns the new hashes.
    pub fn update_file_hashes(&mut self) -> Result<BTreeMap<String, FileHash>> {
        let hashes = integrity::compute_hashes(&self.files);
        let mut doc: toml_edit::DocumentMut = self
            .manifest_text
            .parse()
            .map_err(|e: toml_edit::TomlError| Error::ManifestParse(e.to_string()))?;
        let mut table = toml_edit::Table::new();
        for (path, hash) in &hashes {
            table.insert(path, toml_edit::value(hash.to_string()));
        }
        doc.insert("files", toml_edit::Item::Table(table));
        let text = doc.to_string();
        self.manifest = Manifest::from_toml(&text)?;
        self.manifest_text = text;
        self.signature_text = None;
        Ok(hashes)
    }

    /// Compares `[files]` with the actual content.
    pub fn verify_integrity(&self) -> IntegrityReport {
        integrity::verify(&self.manifest.files, &self.files)
    }

    /// Content hash of the package, for deduplication across servers.
    ///
    /// It covers the canonical manifest **without** `[quality]` (which differs per server)
    /// and the BLAKE3 hash of every file; the signature is excluded.
    pub fn content_hash(&self) -> Result<FileHash> {
        let mut m = self.manifest.clone();
        m.quality = Default::default();
        let canonical = m.to_toml()?;
        let mut h = blake3::Hasher::new();
        h.update(b"cuvpkg/content/v1\0");
        h.update(&(canonical.len() as u64).to_le_bytes());
        h.update(canonical.as_bytes());
        for (path, bytes) in &self.files {
            h.update(&(path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            h.update(FileHash::of(bytes).as_bytes());
        }
        Ok(FileHash(*h.finalize().as_bytes()))
    }

    /// Total size of all files (manifest and signature included), in bytes.
    pub fn total_size(&self) -> u64 {
        let files: u64 = self.files.values().map(|b| b.len() as u64).sum();
        files
            + self.manifest_text.len() as u64
            + self.signature_text.as_ref().map_or(0, |s| s.len() as u64)
    }

    // ------------------------------------------------------------------ directories

    /// Reads a package from a directory with default [`Limits`].
    pub fn read_dir(dir: impl AsRef<Path>) -> Result<Self> {
        Self::read_dir_with_limits(dir, &Limits::default())
    }

    /// Reads a package from a directory. Symbolic links, unknown folders and disallowed
    /// extensions are rejected.
    pub fn read_dir_with_limits(dir: impl AsRef<Path>, limits: &Limits) -> Result<Self> {
        let dir = dir.as_ref();
        let meta = fs::symlink_metadata(dir).map_err(|e| Error::io(dir, e))?;
        if meta.file_type().is_symlink() {
            return Err(Error::Symlink(dir.display().to_string()));
        }
        if !meta.is_dir() {
            return Err(Error::io(
                dir,
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a directory"),
            ));
        }
        let mut entries = Vec::new();
        walk(dir, dir, &mut entries, limits)?;
        let mut total = 0u64;
        let mut manifest_text = None;
        let mut signature_text = None;
        let mut files = BTreeMap::new();
        for (rel, abs) in entries {
            layout::check_file_path(&rel)?;
            let size = fs::metadata(&abs).map_err(|e| Error::io(&abs, e))?.len();
            if size > limits.max_file_size {
                return Err(Error::LimitExceeded(format!("file `{rel}` is too large")));
            }
            total += size;
            if total > limits.max_total_size {
                return Err(Error::LimitExceeded("package too large".to_owned()));
            }
            let bytes = read_capped(&abs, limits.max_file_size)?;
            match rel.as_str() {
                MANIFEST_FILE => manifest_text = Some(utf8(&rel, bytes)?),
                SIGNATURE_FILE => signature_text = Some(utf8(&rel, bytes)?),
                _ => {
                    files.insert(rel, bytes);
                }
            }
        }
        let manifest_text = manifest_text.ok_or(Error::MissingManifest)?;
        Self::from_parts(manifest_text, files, signature_text)
    }

    /// Writes the package into `dir`, which must not exist or be empty.
    pub fn write_dir(&self, dir: impl AsRef<Path>) -> Result<()> {
        let dir = dir.as_ref();
        if dir.exists() {
            let mut it = fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
            if it.next().is_some() {
                return Err(Error::io(
                    dir,
                    std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "target directory is not empty",
                    ),
                ));
            }
        }
        fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        write_file(&dir.join(MANIFEST_FILE), self.manifest_text.as_bytes())?;
        if let Some(sig) = &self.signature_text {
            write_file(&dir.join(SIGNATURE_FILE), sig.as_bytes())?;
        }
        for (rel, bytes) in &self.files {
            // Paths were validated on insertion; re-check defensively before touching disk.
            layout::check_file_path(rel)?;
            let path = rel.split('/').fold(dir.to_path_buf(), |p, c| p.join(c));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
            }
            write_file(&path, bytes)?;
        }
        Ok(())
    }

    /// Rewrites only `cuvpkg.toml` and `SIGNATURE` in an existing package directory.
    pub fn write_metadata_to_dir(&self, dir: impl AsRef<Path>) -> Result<()> {
        let dir = dir.as_ref();
        write_file(&dir.join(MANIFEST_FILE), self.manifest_text.as_bytes())?;
        let sig = dir.join(SIGNATURE_FILE);
        match &self.signature_text {
            Some(s) => write_file(&sig, s.as_bytes())?,
            None => {
                if sig.exists() {
                    fs::remove_file(&sig).map_err(|e| Error::io(&sig, e))?;
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ archives

    /// Serializes the package as a deterministic zip archive.
    ///
    /// Order: `cuvpkg.toml`, then files sorted by path, then `SIGNATURE`. Every entry is
    /// deflated with a fixed level, dated 1980-01-01 00:00 and given mode `0644`.
    pub fn to_zip_bytes(&self) -> Result<Vec<u8>> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(6))
            .last_modified_time(DateTime::default())
            .unix_permissions(0o644);
        let mut add = |name: &str, bytes: &[u8]| -> Result<()> {
            writer
                .start_file(name, options)
                .map_err(|e| Error::Archive(e.to_string()))?;
            writer
                .write_all(bytes)
                .map_err(|e| Error::Archive(e.to_string()))
        };
        add(MANIFEST_FILE, self.manifest_text.as_bytes())?;
        for (path, bytes) in &self.files {
            add(path, bytes)?;
        }
        if let Some(sig) = &self.signature_text {
            add(SIGNATURE_FILE, sig.as_bytes())?;
        }
        let cursor = writer.finish().map_err(|e| Error::Archive(e.to_string()))?;
        Ok(cursor.into_inner())
    }

    /// Writes the deterministic archive to a file.
    pub fn write_zip(&self, path: impl AsRef<Path>) -> Result<()> {
        let bytes = self.to_zip_bytes()?;
        write_file(path.as_ref(), &bytes)
    }

    /// Reads an archive file with default [`Limits`].
    pub fn read_zip(path: impl AsRef<Path>) -> Result<Self> {
        Self::read_zip_with_limits(path, &Limits::default())
    }

    /// Reads an archive file.
    pub fn read_zip_with_limits(path: impl AsRef<Path>, limits: &Limits) -> Result<Self> {
        let path = path.as_ref();
        let meta = fs::symlink_metadata(path).map_err(|e| Error::io(path, e))?;
        if meta.file_type().is_symlink() {
            return Err(Error::Symlink(path.display().to_string()));
        }
        if meta.len() > limits.max_archive_size {
            return Err(Error::LimitExceeded("archive too large".to_owned()));
        }
        let bytes = read_capped(path, limits.max_archive_size)?;
        Self::from_zip_bytes_with_limits(&bytes, limits)
    }

    /// Parses archive bytes with default [`Limits`].
    pub fn from_zip_bytes(bytes: &[u8]) -> Result<Self> {
        Self::from_zip_bytes_with_limits(bytes, &Limits::default())
    }

    /// Parses archive bytes safely: never panics, never trusts declared sizes.
    pub fn from_zip_bytes_with_limits(bytes: &[u8], limits: &Limits) -> Result<Self> {
        if bytes.len() as u64 > limits.max_archive_size {
            return Err(Error::LimitExceeded("archive too large".to_owned()));
        }
        // Scan the central directory ourselves: the zip crate silently collapses duplicate
        // names, which we must reject.
        let names = central_directory_names(bytes, limits)?;
        let mut seen = BTreeSet::new();
        for name in &names {
            if !seen.insert(name.to_lowercase()) {
                return Err(Error::DuplicateEntry(name.clone()));
            }
        }
        let mut archive =
            ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Archive(e.to_string()))?;
        if archive.len() != names.len() {
            return Err(Error::Archive("inconsistent central directory".to_owned()));
        }
        let mut total = 0u64;
        let mut manifest_text = None;
        let mut signature_text = None;
        let mut files = BTreeMap::new();
        for i in 0..archive.len() {
            let (name, size) = {
                let entry = archive
                    .by_index_raw(i)
                    .map_err(|e| Error::Archive(e.to_string()))?;
                let name = std::str::from_utf8(entry.name_raw())
                    .map_err(|_| Error::unsafe_path("<non UTF-8>", "entry name is not UTF-8"))?
                    .to_owned();
                if entry.is_symlink() || entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
                {
                    return Err(Error::Symlink(name));
                }
                if entry.encrypted() {
                    return Err(Error::unsafe_path(
                        name,
                        "encrypted entries are not allowed",
                    ));
                }
                if !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                ) {
                    return Err(Error::unsafe_path(name, "unsupported compression method"));
                }
                if entry.is_dir() || name.ends_with('/') {
                    layout::check_dir_path(&name)?;
                    continue;
                }
                layout::check_file_path(&name)?;
                let size = entry.size();
                let compressed = entry.compressed_size().max(1);
                if size > limits.max_file_size {
                    return Err(Error::LimitExceeded(format!("entry `{name}` is too large")));
                }
                if size > limits.ratio_threshold && size / compressed > limits.max_ratio {
                    return Err(Error::LimitExceeded(format!(
                        "entry `{name}` has a suspicious compression ratio ({}:1)",
                        size / compressed
                    )));
                }
                (name, size)
            };
            total = total.saturating_add(size);
            if total > limits.max_total_size {
                return Err(Error::LimitExceeded(
                    "total uncompressed size too large".to_owned(),
                ));
            }
            let entry = archive
                .by_index(i)
                .map_err(|e| Error::Archive(e.to_string()))?;
            // Never trust the declared size: read at most declared + 1 bytes.
            let mut data = Vec::new();
            entry
                .take(size.saturating_add(1))
                .read_to_end(&mut data)
                .map_err(|e| Error::Archive(format!("entry `{name}`: {e}")))?;
            if data.len() as u64 != size {
                return Err(Error::Archive(format!(
                    "entry `{name}`: actual size differs from declared size"
                )));
            }
            match name.as_str() {
                MANIFEST_FILE => manifest_text = Some(utf8(&name, data)?),
                SIGNATURE_FILE => signature_text = Some(utf8(&name, data)?),
                _ => {
                    files.insert(name, data);
                }
            }
        }
        let manifest_text = manifest_text.ok_or(Error::MissingManifest)?;
        Self::from_parts(manifest_text, files, signature_text)
    }

    /// Reads a package from a directory or an archive file, depending on what `path` is.
    pub fn read_path(path: impl AsRef<Path>, limits: &Limits) -> Result<Self> {
        let path = path.as_ref();
        let meta = fs::symlink_metadata(path).map_err(|e| Error::io(path, e))?;
        if meta.is_dir() {
            Self::read_dir_with_limits(path, limits)
        } else {
            Self::read_zip_with_limits(path, limits)
        }
    }
}

fn utf8(name: &str, bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::unsafe_path(name, "file must be valid UTF-8"))
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|e| Error::io(path, e))
}

fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>> {
    let f = fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let mut data = Vec::new();
    f.take(max.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|e| Error::io(path, e))?;
    if data.len() as u64 > max {
        return Err(Error::LimitExceeded(format!(
            "`{}` is too large",
            path.display()
        )));
    }
    Ok(data)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>, limits: &Limits) -> Result<()> {
    let mut children: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| Error::io(dir, e))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()
        .map_err(|e| Error::io(dir, e))?;
    children.sort();
    for path in children {
        let rel_path = path.strip_prefix(root).unwrap_or(&path);
        let rel = rel_path
            .components()
            .map(|c| c.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Error::unsafe_path(path.display().to_string(), "non UTF-8 path"))?
            .join("/");
        let meta = fs::symlink_metadata(&path).map_err(|e| Error::io(&path, e))?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            return Err(Error::Symlink(rel));
        }
        if ft.is_dir() {
            layout::check_dir_path(&rel)?;
            walk(root, &path, out, limits)?;
        } else if ft.is_file() {
            out.push((rel, path));
        } else {
            return Err(Error::unsafe_path(rel, "special files are not allowed"));
        }
        if out.len() > limits.max_files {
            return Err(Error::LimitExceeded("too many files".to_owned()));
        }
    }
    Ok(())
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Lists entry names from the central directory without trusting the zip library.
fn central_directory_names(bytes: &[u8], limits: &Limits) -> Result<Vec<String>> {
    const EOCD_SIG: u32 = 0x0605_4b50;
    const CDH_SIG: u32 = 0x0201_4b50;
    let malformed = |what: &str| Error::Archive(format!("malformed archive: {what}"));
    if bytes.len() < 22 {
        return Err(malformed("too short"));
    }
    let search_start = bytes.len().saturating_sub(22 + 0xFFFF);
    let eocd = (search_start..=bytes.len() - 22)
        .rev()
        .find(|&i| u32_at(bytes, i) == Some(EOCD_SIG))
        .ok_or_else(|| malformed("end of central directory not found"))?;
    let count = u16_at(bytes, eocd + 10).ok_or_else(|| malformed("truncated EOCD"))?;
    let cd_offset = u32_at(bytes, eocd + 16).ok_or_else(|| malformed("truncated EOCD"))?;
    if count == 0xFFFF || cd_offset == 0xFFFF_FFFF {
        return Err(Error::Archive(
            "zip64 archives are not supported".to_owned(),
        ));
    }
    if usize::from(count) > limits.max_files {
        return Err(Error::LimitExceeded(format!("too many entries ({count})")));
    }
    let mut pos = cd_offset as usize;
    let mut names = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        if u32_at(bytes, pos) != Some(CDH_SIG) {
            return Err(malformed("bad central directory header"));
        }
        let name_len = usize::from(u16_at(bytes, pos + 28).ok_or_else(|| malformed("truncated"))?);
        let extra_len = usize::from(u16_at(bytes, pos + 30).ok_or_else(|| malformed("truncated"))?);
        let comment_len =
            usize::from(u16_at(bytes, pos + 32).ok_or_else(|| malformed("truncated"))?);
        let name = bytes
            .get(pos + 46..pos + 46 + name_len)
            .ok_or_else(|| malformed("truncated entry name"))?;
        names.push(String::from_utf8_lossy(name).into_owned());
        pos += 46 + name_len + extra_len + comment_len;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn central_directory_scanner_rejects_short_input() {
        assert!(central_directory_names(b"PK", &Limits::default()).is_err());
        assert!(central_directory_names(&[0u8; 100], &Limits::default()).is_err());
    }
}
