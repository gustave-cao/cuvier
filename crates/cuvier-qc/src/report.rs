//! QC reports: scoring, tiers, JSON and human-readable output.

use std::fmt::Write as _;

use cuvpkg::Manifest;
use cuvpkg::manifest::{Kind, Tier};
use serde::{Deserialize, Serialize};

use crate::check::{Category, Status};

/// Default score change of a warning.
pub const WARN_DELTA: i32 = -5;
/// Default score change of a non-blocking failure.
pub const FAIL_DELTA: i32 = -10;

/// Result of one check inside a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    /// Check id.
    pub id: String,
    /// Category.
    pub category: Category,
    /// Whether a failure blocks publication.
    pub blocking: bool,
    /// Description of the check.
    pub description: String,
    /// Outcome.
    pub status: Status,
    /// Messages.
    pub messages: Vec<String>,
    /// Score change applied.
    pub score_delta: i32,
}

impl CheckReport {
    /// Whether this result blocks publication.
    pub fn is_blocking_failure(&self) -> bool {
        self.blocking && self.status == Status::Fail
    }
}

/// A full QC report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QcReport {
    /// `id@version` of the package, when it could be loaded.
    pub package: Option<String>,
    /// Package kind, when known.
    pub kind: Option<Kind>,
    /// Content hash (`b3:…`), when known.
    pub content_hash: Option<String>,
    /// Per-check results, in pipeline order.
    pub checks: Vec<CheckReport>,
    /// Score in `0..=100` (0 when blocked).
    pub score: u32,
    /// Quality tier.
    pub tier: Tier,
    /// Whether at least one blocking check failed.
    pub blocked: bool,
    /// Whether a human review was recorded as input (needed for gold).
    pub human_reviewed: bool,
    /// Reasons why a human review is mandatory before publication.
    pub review_reasons: Vec<String>,
}

impl QcReport {
    /// Computes score, tier and blocked flag from check results.
    ///
    /// - score: 100 plus the sum of deltas (warning −5, non-blocking failure −10 unless a
    ///   check gives its own delta), clamped to `0..=100`; 0 when blocked;
    /// - tier: `unrated` when blocked; `bronze` when all blocking checks pass; `silver`
    ///   when, in addition, no metadata check warns or fails; `gold` when silver **and**
    ///   reviewed by a human.
    pub fn finalize(
        package: Option<String>,
        kind: Option<Kind>,
        content_hash: Option<String>,
        checks: Vec<CheckReport>,
        human_reviewed: bool,
        review_reasons: Vec<String>,
    ) -> Self {
        let blocked = checks.iter().any(CheckReport::is_blocking_failure);
        let total: i32 = 100 + checks.iter().map(|c| c.score_delta).sum::<i32>();
        let score = if blocked {
            0
        } else {
            u32::try_from(total.clamp(0, 100)).unwrap_or(0)
        };
        let metadata_clean = checks
            .iter()
            .filter(|c| c.category == Category::Metadata)
            .all(|c| matches!(c.status, Status::Pass | Status::Skipped));
        let tier = if blocked {
            Tier::Unrated
        } else if !metadata_clean {
            Tier::Bronze
        } else if human_reviewed {
            Tier::Gold
        } else {
            Tier::Silver
        };
        Self {
            package,
            kind,
            content_hash,
            checks,
            score,
            tier,
            blocked,
            human_reviewed,
            review_reasons,
        }
    }

    /// Blocking failures.
    pub fn blocking_failures(&self) -> impl Iterator<Item = &CheckReport> {
        self.checks.iter().filter(|c| c.is_blocking_failure())
    }

    /// Looks up a check result by id.
    pub fn check(&self, id: &str) -> Option<&CheckReport> {
        self.checks.iter().find(|c| c.id == id)
    }

    /// Ids of passed checks.
    pub fn passed_check_ids(&self) -> Vec<String> {
        self.checks
            .iter()
            .filter(|c| c.status == Status::Pass)
            .map(|c| c.id.clone())
            .collect()
    }

    /// Writes score, tier and passed checks into a manifest's `[quality]`.
    pub fn apply_to_manifest(&self, manifest: &mut Manifest) {
        manifest.quality.score = self.score;
        manifest.quality.tier = self.tier;
        manifest.quality.checks = self.passed_check_ids();
    }

    /// Pretty JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }

    /// Parses a JSON report.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Human-readable report.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let name = self.package.as_deref().unwrap_or("<unreadable package>");
        let _ = writeln!(s, "QC report for {name}");
        if let Some(h) = &self.content_hash {
            let _ = writeln!(s, "content hash: {h}");
        }
        for c in &self.checks {
            let flag = if c.blocking { "*" } else { " " };
            let delta = if c.score_delta != 0 {
                format!(" ({:+})", c.score_delta)
            } else {
                String::new()
            };
            let _ = writeln!(
                s,
                "[{:>4}]{flag} {:<28} {}{delta}",
                c.status, c.id, c.description
            );
            for m in &c.messages {
                let _ = writeln!(s, "         - {m}");
            }
        }
        let _ = writeln!(s, "(* = blocking)");
        let _ = writeln!(
            s,
            "score: {}/100   tier: {}   {}",
            self.score,
            self.tier,
            if self.blocked { "BLOCKED" } else { "ok" }
        );
        for r in &self.review_reasons {
            let _ = writeln!(s, "human review required: {r}");
        }
        s
    }
}
