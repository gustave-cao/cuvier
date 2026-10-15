//! Server-configurable QC policy.

use cuvpkg::Limits;
use cuvpkg::manifest::Tier;
use serde::{Deserialize, Serialize};

/// Policy applied by the pipeline and by [`decide`](crate::decide).
///
/// Every field has a default, so a TOML file may set only what it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// SPDX ids accepted by the server (an `OR` expression needs one, `AND` needs all).
    pub accepted_licences: Vec<String>,
    /// Minimum tier for automatic publication by a trusted author.
    pub min_tier_auto_publish: Tier,
    /// Minimum score for automatic publication by a trusted author.
    pub min_score_auto_publish: u32,
    /// Whether a valid signature is mandatory (blocking).
    pub require_signature: bool,
    /// Archive safety limits.
    pub limits: Limits,
    /// Maximum size of one STEP file, in bytes.
    pub max_step_size: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            accepted_licences: cuvpkg::license::DEFAULT_ACCEPTED
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            min_tier_auto_publish: Tier::Silver,
            min_score_auto_publish: 80,
            require_signature: false,
            limits: Limits::default(),
            max_step_size: 200 * 1024 * 1024,
        }
    }
}

/// Error raised when a policy file cannot be parsed.
#[derive(Debug, thiserror::Error)]
#[error("invalid policy: {0}")]
pub struct PolicyError(pub String);

impl Policy {
    /// Parses a policy from TOML (missing fields take their default).
    pub fn from_toml(text: &str) -> Result<Self, PolicyError> {
        let p: Self = toml::from_str(text).map_err(|e| PolicyError(e.to_string()))?;
        for id in &p.accepted_licences {
            cuvpkg::license::LicenseExpr::parse(id).map_err(|e| PolicyError(e.to_string()))?;
        }
        Ok(p)
    }

    /// Serializes to TOML.
    pub fn to_toml(&self) -> Result<String, PolicyError> {
        toml::to_string(self).map_err(|e| PolicyError(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_policy_uses_defaults() {
        let p = Policy::from_toml("require_signature = true\nmin_tier_auto_publish = \"bronze\"")
            .expect("parse");
        assert!(p.require_signature);
        assert_eq!(p.min_tier_auto_publish, Tier::Bronze);
        assert_eq!(p.min_score_auto_publish, 80);
        let text = p.to_toml().expect("ser");
        assert_eq!(Policy::from_toml(&text).expect("reparse"), p);
        assert!(Policy::from_toml("accepted_licences = [\"Bogus\"]").is_err());
        assert!(
            Policy::from_toml("unknown_tier = 1\nmin_tier_auto_publish = \"platinum\"").is_err()
        );
    }
}
