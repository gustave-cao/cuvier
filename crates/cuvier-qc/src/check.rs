//! The [`Check`] trait and its result types.

use std::collections::BTreeSet;
use std::fmt;

use cuvpkg::{FileHash, Package, TrustStore};
use serde::{Deserialize, Serialize};

use crate::policy::Policy;

/// Category of a check (doc 06 §6 table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// Archive safety, integrity, signatures.
    Security,
    /// Licence validity, redistributability, provenance.
    Licence,
    /// Geometry files.
    Geometry,
    /// Electrical data.
    Electrical,
    /// Manifest completeness.
    Metadata,
    /// Plausibility of declared values.
    Plausibility,
    /// Duplicate detection.
    Duplicates,
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Category::Security => "security",
            Category::Licence => "licence",
            Category::Geometry => "geometry",
            Category::Electrical => "electrical",
            Category::Metadata => "metadata",
            Category::Plausibility => "plausibility",
            Category::Duplicates => "duplicates",
        })
    }
}

/// Outcome of a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Passed.
    Pass,
    /// Not applicable, or could not run (e.g. the package failed to load).
    Skipped,
    /// Passed with remarks (lowers the score).
    Warn,
    /// Failed (blocks publication if the check is blocking).
    Fail,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Pass => "pass",
            Status::Skipped => "skip",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
        })
    }
}

/// Result of running one check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// Outcome.
    pub status: Status,
    /// Explanations (one per finding).
    pub messages: Vec<String>,
    /// Explicit score change; when `None`, a default is applied by status.
    pub score_delta: Option<i32>,
    /// When set, a human review is mandatory before publication, for this reason.
    pub review_reason: Option<String>,
}

impl CheckResult {
    /// A passing result.
    pub fn pass() -> Self {
        Self {
            status: Status::Pass,
            messages: Vec::new(),
            score_delta: None,
            review_reason: None,
        }
    }

    /// A skipped result with a reason.
    pub fn skipped(reason: impl Into<String>) -> Self {
        Self {
            status: Status::Skipped,
            messages: vec![reason.into()],
            ..Self::pass()
        }
    }

    /// A warning.
    pub fn warn(message: impl Into<String>) -> Self {
        Self {
            status: Status::Warn,
            messages: vec![message.into()],
            ..Self::pass()
        }
    }

    /// A failure.
    pub fn fail(message: impl Into<String>) -> Self {
        Self {
            status: Status::Fail,
            messages: vec![message.into()],
            ..Self::pass()
        }
    }

    /// Builds a result from lists of failures and warnings (pass when both are empty).
    pub fn from_findings(failures: Vec<String>, warnings: Vec<String>) -> Self {
        let status = if !failures.is_empty() {
            Status::Fail
        } else if !warnings.is_empty() {
            Status::Warn
        } else {
            Status::Pass
        };
        let mut messages = failures;
        messages.extend(warnings);
        Self {
            status,
            messages,
            ..Self::pass()
        }
    }

    /// Sets an explicit score delta.
    pub fn with_score_delta(mut self, delta: i32) -> Self {
        self.score_delta = Some(delta);
        self
    }

    /// Requires a human review for the given reason.
    pub fn with_review(mut self, reason: impl Into<String>) -> Self {
        self.review_reason = Some(reason.into());
        self
    }

    /// Adds an informational message without changing the status.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.messages.push(message.into());
        self
    }
}

/// Everything a check may look at.
#[derive(Debug, Clone, Copy)]
pub struct QcContext<'a> {
    /// The package, if it could be loaded.
    pub package: Option<&'a Package>,
    /// Why the package could not be loaded (safety or parse error).
    pub load_error: Option<&'a str>,
    /// Server policy.
    pub policy: &'a Policy,
    /// Trusted keys used to verify signatures (`None`: signatures are not verified).
    pub trust: Option<&'a TrustStore>,
    /// Content hashes of packages already known (duplicate detection).
    pub known_content_hashes: &'a BTreeSet<FileHash>,
}

/// A quality-control check.
pub trait Check: Send + Sync {
    /// Stable identifier, `category.name` (e.g. `licence.spdx`).
    fn id(&self) -> &'static str;
    /// Category.
    fn category(&self) -> Category;
    /// Whether a failure blocks publication.
    fn blocking(&self) -> bool;
    /// One-line description.
    fn description(&self) -> &'static str;
    /// Whether the check needs a loaded package (otherwise it runs even after a load
    /// failure). Defaults to `true`.
    fn needs_package(&self) -> bool {
        true
    }
    /// Runs the check.
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult;
}
