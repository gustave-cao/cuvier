//! BLAKE3 file hashes and integrity verification against the manifest's `[files]` table.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::Error;

/// Prefix of hash strings in manifests.
pub const HASH_PREFIX: &str = "b3:";

/// A BLAKE3 hash, written `b3:<64 hex digits>`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHash(pub [u8; 32]);

impl FileHash {
    /// Hashes a byte slice.
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Raw hash bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Lowercase hex digest without prefix.
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }

    /// Parses `b3:<hex>`.
    pub fn parse(s: &str) -> Result<Self, Error> {
        let err = |reason: &str| Error::InvalidId {
            input: s.to_owned(),
            reason: reason.to_owned(),
        };
        let hex = s
            .strip_prefix(HASH_PREFIX)
            .ok_or_else(|| err("hash must start with `b3:`"))?;
        if hex.len() != 64 {
            return Err(err("expected 64 hexadecimal digits"));
        }
        let mut out = [0u8; 32];
        for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
            let hi = hex_val(chunk[0]).ok_or_else(|| err("invalid hexadecimal digit"))?;
            let lo = hex_val(chunk[1]).ok_or_else(|| err("invalid hexadecimal digit"))?;
            out[i] = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 0xf)] as char);
    }
    s
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

impl fmt::Display for FileHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{HASH_PREFIX}{}", self.to_hex())
    }
}

impl fmt::Debug for FileHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for FileHash {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for FileHash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for FileHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Computes the hash of every file.
pub fn compute_hashes(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, FileHash> {
    files
        .iter()
        .map(|(p, b)| (p.clone(), FileHash::of(b)))
        .collect()
}

/// Result of comparing declared hashes with actual files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrityReport {
    /// Declared in `[files]` but absent from the package.
    pub missing: Vec<String>,
    /// Present in the package but not declared in `[files]`.
    pub extra: Vec<String>,
    /// Present and declared, but with a different hash.
    pub mismatched: Vec<String>,
}

impl IntegrityReport {
    /// Whether everything matches.
    pub fn is_ok(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.mismatched.is_empty()
    }

    /// Human-readable list of problems (empty when [`is_ok`](Self::is_ok)).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.missing.iter().map(|p| format!("missing file `{p}`")));
        out.extend(self.extra.iter().map(|p| format!("undeclared file `{p}`")));
        out.extend(
            self.mismatched
                .iter()
                .map(|p| format!("hash mismatch for `{p}`")),
        );
        out
    }
}

/// Compares declared hashes with actual file contents.
pub fn verify(
    declared: &BTreeMap<String, FileHash>,
    files: &BTreeMap<String, Vec<u8>>,
) -> IntegrityReport {
    let mut report = IntegrityReport::default();
    for (path, hash) in declared {
        match files.get(path) {
            None => report.missing.push(path.clone()),
            Some(bytes) if FileHash::of(bytes) != *hash => report.mismatched.push(path.clone()),
            Some(_) => {}
        }
    }
    report.extra = files
        .keys()
        .filter(|p| !declared.contains_key(*p))
        .cloned()
        .collect();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_roundtrip() {
        let h = FileHash::of(b"hello");
        let s = h.to_string();
        assert!(s.starts_with("b3:"));
        assert_eq!(s.len(), 67);
        assert_eq!(FileHash::parse(&s).expect("parse"), h);
        assert!(FileHash::parse("b3:zz").is_err());
        assert!(FileHash::parse(&s.replace("b3:", "sha:")).is_err());
        assert!(FileHash::parse(&s.to_uppercase().replace("B3:", "b3:")).is_err());
    }

    #[test]
    fn verify_detects_all_problems() {
        let mut files = BTreeMap::new();
        files.insert("a".to_owned(), b"A".to_vec());
        files.insert("b".to_owned(), b"B".to_vec());
        let mut declared = compute_hashes(&files);
        assert!(verify(&declared, &files).is_ok());
        declared.insert("c".to_owned(), FileHash::of(b"C"));
        declared.insert("b".to_owned(), FileHash::of(b"X"));
        files.insert("d".to_owned(), b"D".to_vec());
        let r = verify(&declared, &files);
        assert_eq!(r.missing, ["c"]);
        assert_eq!(r.mismatched, ["b"]);
        assert_eq!(r.extra, ["d"]);
        assert_eq!(r.problems().len(), 3);
    }
}
