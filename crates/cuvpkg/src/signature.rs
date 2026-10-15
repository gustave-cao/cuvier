//! ed25519 signatures of packages.
//!
//! The signed message is a BLAKE3 digest (see [`signing_digest`]) over the **canonical**
//! TOML serialization of the manifest (so formatting changes do not matter, but any
//! semantic change does) and the BLAKE3 hash of every actual file, sorted by path.
//!
//! The `SIGNATURE` file is a small TOML document:
//!
//! ```toml
//! format = "cuvpkg-signature-v1"
//! algorithm = "ed25519"
//! key_id = "3f2a…"          # 16 hex digits, see PublicKey::key_id
//! signature = "base64…"
//! ```
//!
//! Key files are single lines: `cuvier-ed25519-secret-v1:<base64>` and
//! `cuvier-ed25519-public-v1:<base64>` (optionally followed by a space and a comment).

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signer as _, Verifier as _};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::integrity::{FileHash, to_hex};
use crate::manifest::Manifest;
use crate::package::Package;

/// Format tag of `SIGNATURE` files.
pub const SIGNATURE_FORMAT: &str = "cuvpkg-signature-v1";
const SECRET_PREFIX: &str = "cuvier-ed25519-secret-v1:";
const PUBLIC_PREFIX: &str = "cuvier-ed25519-public-v1:";

/// Computes the digest that gets signed.
pub fn signing_digest(manifest: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> Result<[u8; 32]> {
    let canonical = manifest.to_toml()?;
    let mut h = blake3::Hasher::new();
    h.update(b"cuvpkg/signature/v1\0");
    h.update(&(canonical.len() as u64).to_le_bytes());
    h.update(canonical.as_bytes());
    h.update(&(files.len() as u64).to_le_bytes());
    for (path, bytes) in files {
        h.update(&(path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update(FileHash::of(bytes).as_bytes());
    }
    Ok(*h.finalize().as_bytes())
}

/// An ed25519 public key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(ed25519_dalek::VerifyingKey);

impl PublicKey {
    /// Builds a key from its 32 raw bytes.
    pub fn from_bytes(bytes: &[u8; 32]) -> Result<Self> {
        ed25519_dalek::VerifyingKey::from_bytes(bytes)
            .map(Self)
            .map_err(|e| Error::Signature(format!("invalid public key: {e}")))
    }

    /// Raw key bytes.
    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// Short key identifier: first 8 bytes of BLAKE3(key), as 16 hex digits.
    pub fn key_id(&self) -> String {
        to_hex(&blake3::hash(self.0.as_bytes()).as_bytes()[..8])
    }

    /// Text form `cuvier-ed25519-public-v1:<base64>`.
    pub fn to_text(&self) -> String {
        format!("{PUBLIC_PREFIX}{}", B64.encode(self.0.as_bytes()))
    }

    /// Parses the text form (a trailing comment after a space is ignored).
    pub fn from_text(text: &str) -> Result<Self> {
        let body = first_token(text)
            .strip_prefix(PUBLIC_PREFIX)
            .ok_or_else(|| Error::Signature("not a cuvier public key".to_owned()))?;
        Self::from_bytes(&decode_32(body)?)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.key_id())
    }
}

/// An ed25519 signing (secret) key. Its `Debug` output never shows the secret.
#[derive(Clone)]
pub struct SigningKey(ed25519_dalek::SigningKey);

impl SigningKey {
    /// Generates a new key from the operating system's random generator.
    pub fn generate() -> Result<Self> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| Error::Random(e.to_string()))?;
        let key = Self::from_seed(&seed);
        seed.fill(0);
        Ok(key)
    }

    /// Builds a key from a 32-byte seed (deterministic; for tests and key import).
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self(ed25519_dalek::SigningKey::from_bytes(seed))
    }

    /// Matching public key.
    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.verifying_key())
    }

    /// Text form `cuvier-ed25519-secret-v1:<base64>`. Keep it secret.
    pub fn to_text(&self) -> String {
        format!("{SECRET_PREFIX}{}", B64.encode(self.0.to_bytes()))
    }

    /// Parses the text form.
    pub fn from_text(text: &str) -> Result<Self> {
        let body = first_token(text)
            .strip_prefix(SECRET_PREFIX)
            .ok_or_else(|| Error::Signature("not a cuvier secret key".to_owned()))?;
        Ok(Self::from_seed(&decode_32(body)?))
    }

    /// Signs a package's manifest and files.
    pub fn sign_package(&self, package: &Package) -> Result<PackageSignature> {
        let digest = signing_digest(package.manifest(), package.files())?;
        let sig = self.0.sign(&digest);
        Ok(PackageSignature {
            key_id: self.public_key().key_id(),
            signature: sig.to_bytes(),
        })
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SigningKey({}, <secret>)", self.public_key().key_id())
    }
}

fn first_token(text: &str) -> &str {
    text.split_whitespace().next().unwrap_or("")
}

fn decode_32(body: &str) -> Result<[u8; 32]> {
    let raw = B64
        .decode(body)
        .map_err(|e| Error::Signature(format!("invalid base64: {e}")))?;
    raw.try_into()
        .map_err(|_| Error::Signature("expected 32 key bytes".to_owned()))
}

/// The content of a `SIGNATURE` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSignature {
    /// Identifier of the signing key ([`PublicKey::key_id`]).
    pub key_id: String,
    /// Raw ed25519 signature.
    pub signature: [u8; 64],
}

#[derive(Serialize, Deserialize)]
struct SignatureFile {
    format: String,
    algorithm: String,
    key_id: String,
    signature: String,
}

impl PackageSignature {
    /// Serializes to the `SIGNATURE` file format.
    pub fn to_text(&self) -> String {
        format!(
            "format = \"{SIGNATURE_FORMAT}\"\nalgorithm = \"ed25519\"\nkey_id = \"{}\"\nsignature = \"{}\"\n",
            self.key_id,
            B64.encode(self.signature)
        )
    }

    /// Parses a `SIGNATURE` file.
    pub fn from_text(text: &str) -> Result<Self> {
        if text.len() > 4096 {
            return Err(Error::Signature("SIGNATURE file too large".to_owned()));
        }
        let f: SignatureFile = toml::from_str(text)
            .map_err(|e| Error::Signature(format!("malformed SIGNATURE: {e}")))?;
        if f.format != SIGNATURE_FORMAT {
            return Err(Error::Signature(format!(
                "unsupported format `{}`",
                f.format
            )));
        }
        if f.algorithm != "ed25519" {
            return Err(Error::Signature(format!(
                "unsupported algorithm `{}`",
                f.algorithm
            )));
        }
        let raw = B64
            .decode(&f.signature)
            .map_err(|e| Error::Signature(format!("invalid base64: {e}")))?;
        let signature: [u8; 64] = raw
            .try_into()
            .map_err(|_| Error::Signature("expected 64 signature bytes".to_owned()))?;
        Ok(Self {
            key_id: f.key_id,
            signature,
        })
    }
}

/// A set of trusted public keys, each with a human label.
#[derive(Debug, Clone, Default)]
pub struct TrustStore {
    keys: BTreeMap<String, (PublicKey, String)>,
}

/// A successful verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// Key identifier.
    pub key_id: String,
    /// Label given to the key in the trust store.
    pub label: String,
}

impl TrustStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a key with a label (replacing a key with the same id).
    pub fn add(&mut self, key: PublicKey, label: impl Into<String>) {
        self.keys.insert(key.key_id(), (key, label.into()));
    }

    /// Number of keys.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Looks up a key by id.
    pub fn get(&self, key_id: &str) -> Option<&PublicKey> {
        self.keys.get(key_id).map(|(k, _)| k)
    }

    /// Verifies a package's `SIGNATURE` against this store.
    pub fn verify_package(&self, package: &Package) -> Result<Verified> {
        let text = package
            .signature_text()
            .ok_or_else(|| Error::Signature("package is not signed".to_owned()))?;
        let sig = PackageSignature::from_text(text)?;
        let (key, label) = self
            .keys
            .get(&sig.key_id)
            .ok_or_else(|| Error::Signature(format!("unknown signing key `{}`", sig.key_id)))?;
        let digest = signing_digest(package.manifest(), package.files())?;
        key.0
            .verify(
                &digest,
                &ed25519_dalek::Signature::from_bytes(&sig.signature),
            )
            .map_err(|_| Error::Signature("signature does not match package content".to_owned()))?;
        Ok(Verified {
            key_id: sig.key_id,
            label: label.clone(),
        })
    }
}

impl Package {
    /// Signs the package in place (sets its `SIGNATURE`).
    pub fn sign(&mut self, key: &SigningKey) -> Result<PackageSignature> {
        let sig = key.sign_package(self)?;
        self.set_signature_text(Some(sig.to_text()));
        Ok(sig)
    }

    /// Parses the package's `SIGNATURE`, if present.
    pub fn signature(&self) -> Option<Result<PackageSignature>> {
        self.signature_text().map(PackageSignature::from_text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_text_roundtrip() {
        let k = SigningKey::from_seed(&[7u8; 32]);
        let back = SigningKey::from_text(&k.to_text()).expect("parse");
        assert_eq!(back.public_key(), k.public_key());
        let p = PublicKey::from_text(&format!("{} alice@example", k.public_key().to_text()))
            .expect("parse");
        assert_eq!(p, k.public_key());
        assert_eq!(p.key_id().len(), 16);
        assert!(PublicKey::from_text(&k.to_text()).is_err());
        assert!(SigningKey::from_text("cuvier-ed25519-secret-v1:AAAA").is_err());
        assert!(!format!("{k:?}").contains(&k.to_text()));
    }

    #[test]
    fn generated_keys_differ() {
        let a = SigningKey::generate().expect("rng");
        let b = SigningKey::generate().expect("rng");
        assert_ne!(a.public_key(), b.public_key());
    }

    #[test]
    fn signature_file_roundtrip() {
        let s = PackageSignature {
            key_id: "0011223344556677".into(),
            signature: [9u8; 64],
        };
        assert_eq!(PackageSignature::from_text(&s.to_text()).expect("parse"), s);
        assert!(PackageSignature::from_text("garbage").is_err());
        assert!(PackageSignature::from_text(&s.to_text().replace("ed25519", "rsa")).is_err());
    }
}
