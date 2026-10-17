//! Trust policy: trusted keys (local and, when allowed, server-provided), namespace
//! restrictions and revocations.
//!
//! Rules (gustave-spec/library/protocol.md §4, proposed v0.2 — à valider):
//! - local keys are trusted for any package id;
//! - keys listed by a server are trusted only if the user enabled `trust_keys` for that
//!   server, and only within the key's `namespaces` (if any);
//! - revocations are honoured whatever their source (local or any configured server);
//! - a revoked key invalidates every package it signed.

use std::collections::BTreeMap;

use cuvpkg::{Package, PublicKey, TrustStore};
use serde::Serialize;

use crate::config::ClientConfig;
use crate::error::{Error, Result};
use crate::protocol::{KeyList, Revocation};

/// Outcome of a successful verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verification {
    /// The package carries a valid signature from a trusted key.
    pub signed: bool,
    /// Signing key id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Label of the key (and where it comes from).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The effective set of trusted and revoked keys.
#[derive(Debug, Clone)]
pub struct TrustPolicy {
    store: TrustStore,
    scopes: BTreeMap<String, Vec<String>>,
    revoked: BTreeMap<String, (Revocation, String)>,
    require_signature: bool,
}

impl TrustPolicy {
    /// An empty policy.
    pub fn new(require_signature: bool) -> Self {
        Self {
            store: TrustStore::new(),
            scopes: BTreeMap::new(),
            revoked: BTreeMap::new(),
            require_signature,
        }
    }

    /// Local keys and revocations of a configuration.
    pub fn from_config(config: &ClientConfig) -> Result<Self> {
        let mut p = Self::new(config.require_signature);
        for k in &config.trust.keys {
            let key = PublicKey::from_text(&k.key)
                .map_err(|e| Error::Config(format!("trusted key `{}`: {e}", k.label)))?;
            p.add_key(key, &k.label);
        }
        for r in &config.trust.revoked {
            p.revoke(r.clone(), "local configuration");
        }
        Ok(p)
    }

    /// Whether unsigned packages are refused.
    pub fn require_signature(&self) -> bool {
        self.require_signature
    }

    /// Sets whether unsigned packages are refused.
    pub fn set_require_signature(&mut self, yes: bool) {
        self.require_signature = yes;
    }

    /// Trusts a key for any package id (replacing any namespace restriction).
    pub fn add_key(&mut self, key: PublicKey, label: &str) {
        self.scopes.remove(&key.key_id());
        self.store.add(key, label);
    }

    /// Applies the key list of server `server`: revocations always, keys only when
    /// `trust_keys` is set (and only if not already trusted locally).
    pub fn apply_server_list(&mut self, server: &str, list: &KeyList, trust_keys: bool) {
        for r in &list.revoked {
            self.revoke(r.clone(), &format!("server `{server}`"));
        }
        if !trust_keys {
            return;
        }
        for k in &list.keys {
            let Ok(key) = PublicKey::from_text(&k.public_key) else {
                continue;
            };
            if key.key_id() != k.key_id || self.store.get(&k.key_id).is_some() {
                continue;
            }
            let label = if k.label.is_empty() {
                format!("server `{server}`")
            } else {
                format!("{} (server `{server}`)", k.label)
            };
            self.store.add(key, label);
            if !k.namespaces.is_empty() {
                self.scopes.insert(k.key_id.clone(), k.namespaces.clone());
            }
        }
    }

    /// Records a revocation.
    pub fn revoke(&mut self, revocation: Revocation, source: &str) {
        self.revoked
            .entry(revocation.key_id.clone())
            .or_insert((revocation, source.to_owned()));
    }

    /// Number of trusted keys.
    pub fn key_count(&self) -> usize {
        self.store.len()
    }

    /// Whether a key id is revoked.
    pub fn is_revoked(&self, key_id: &str) -> bool {
        self.revoked.contains_key(key_id)
    }

    /// Checks integrity (`[files]`) and signature of a package.
    pub fn verify(&self, package: &Package) -> Result<Verification> {
        let pref = package.manifest().package_ref().to_string();
        let refuse = |reason: String| Error::Refused {
            package: pref.clone(),
            reason,
        };
        let integrity = package.verify_integrity();
        if !integrity.is_ok() {
            return Err(refuse(format!(
                "integrity check failed: {}",
                integrity.problems().join("; ")
            )));
        }
        let Some(sig) = package.signature() else {
            if self.require_signature {
                return Err(refuse("package is not signed".into()));
            }
            return Ok(Verification {
                signed: false,
                key_id: None,
                label: None,
            });
        };
        let sig = sig.map_err(|e| refuse(e.to_string()))?;
        if let Some((r, source)) = self.revoked.get(&sig.key_id) {
            return Err(refuse(format!(
                "signing key {} was revoked ({}{}) by {source}",
                sig.key_id,
                r.reason,
                if r.revoked_at.is_empty() {
                    String::new()
                } else {
                    format!(", {}", r.revoked_at)
                }
            )));
        }
        let verified = self
            .store
            .verify_package(package)
            .map_err(|e| refuse(e.to_string()))?;
        if let Some(scopes) = self.scopes.get(&verified.key_id) {
            let id = package.manifest().package.id.to_string();
            let allowed = scopes.iter().any(|s| {
                let s = s.trim_end_matches('/');
                id == s || id.starts_with(&format!("{s}/"))
            });
            if !allowed {
                return Err(refuse(format!(
                    "key {} may only sign packages under {}",
                    verified.key_id,
                    scopes.join(", ")
                )));
            }
        }
        Ok(Verification {
            signed: true,
            key_id: Some(verified.key_id),
            label: Some(verified.label),
        })
    }
}
