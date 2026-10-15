//! The QC pipeline: runs checks over an input and builds a [`QcReport`].

use std::collections::BTreeSet;
use std::path::Path;

use cuvpkg::{FileHash, Limits, Package, TrustStore};

use crate::check::{Check, CheckResult, QcContext, Status};
use crate::checks::standard_checks;
use crate::policy::Policy;
use crate::report::{CheckReport, FAIL_DELTA, QcReport, WARN_DELTA};

/// What the pipeline checks, plus contextual information.
#[derive(Debug, Clone)]
pub struct QcInput {
    /// The package, or the reason it could not be loaded.
    pub package: Result<Package, String>,
    /// Trusted keys used to verify signatures.
    pub trust: Option<TrustStore>,
    /// Content hashes already known (duplicate detection).
    pub known_content_hashes: BTreeSet<FileHash>,
    /// Whether a moderator reviewed and approved the package (enables gold).
    pub human_reviewed: bool,
}

impl QcInput {
    /// Input from an already loaded package.
    pub fn from_package(package: Package) -> Self {
        Self {
            package: Ok(package),
            trust: None,
            known_content_hashes: BTreeSet::new(),
            human_reviewed: false,
        }
    }

    /// Loads a directory or an archive; a load failure is recorded, not returned.
    pub fn from_path(path: impl AsRef<Path>, limits: &Limits) -> Self {
        Self::from_package_result(Package::read_path(path, limits).map_err(|e| e.to_string()))
    }

    /// Loads archive bytes; a load failure is recorded, not returned.
    pub fn from_zip_bytes(bytes: &[u8], limits: &Limits) -> Self {
        Self::from_package_result(
            Package::from_zip_bytes_with_limits(bytes, limits).map_err(|e| e.to_string()),
        )
    }

    fn from_package_result(package: Result<Package, String>) -> Self {
        Self {
            package,
            trust: None,
            known_content_hashes: BTreeSet::new(),
            human_reviewed: false,
        }
    }

    /// Sets the trust store.
    pub fn with_trust(mut self, trust: TrustStore) -> Self {
        self.trust = Some(trust);
        self
    }

    /// Sets the known content hashes.
    pub fn with_known_hashes(mut self, hashes: BTreeSet<FileHash>) -> Self {
        self.known_content_hashes = hashes;
        self
    }

    /// Records a human review.
    pub fn with_human_review(mut self, reviewed: bool) -> Self {
        self.human_reviewed = reviewed;
        self
    }
}

/// A configured list of checks plus the policy they apply.
pub struct Pipeline {
    policy: Policy,
    checks: Vec<Box<dyn Check>>,
}

impl std::fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline")
            .field("policy", &self.policy)
            .field(
                "checks",
                &self.checks.iter().map(|c| c.id()).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Pipeline {
    /// The standard pipeline ([`standard_checks`]) for a policy.
    pub fn new(policy: Policy) -> Self {
        let checks = standard_checks(&policy);
        Self { policy, checks }
    }

    /// A pipeline without any check (add them with [`push`](Self::push)).
    pub fn empty(policy: Policy) -> Self {
        Self {
            policy,
            checks: Vec::new(),
        }
    }

    /// Adds a check.
    pub fn push(&mut self, check: Box<dyn Check>) -> &mut Self {
        self.checks.push(check);
        self
    }

    /// The checks, in order.
    pub fn checks(&self) -> &[Box<dyn Check>] {
        &self.checks
    }

    /// The policy.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Runs every check and builds the report.
    pub fn run(&self, input: &QcInput) -> QcReport {
        let package = input.package.as_ref().ok();
        let ctx = QcContext {
            package,
            load_error: input.package.as_ref().err().map(String::as_str),
            policy: &self.policy,
            trust: input.trust.as_ref(),
            known_content_hashes: &input.known_content_hashes,
        };
        let mut reports = Vec::with_capacity(self.checks.len());
        let mut review_reasons = Vec::new();
        for check in &self.checks {
            let result = if check.needs_package() && package.is_none() {
                CheckResult::skipped("package could not be loaded")
            } else {
                check.run(&ctx)
            };
            if let Some(r) = &result.review_reason {
                review_reasons.push(r.clone());
            }
            let score_delta = result.score_delta.unwrap_or(match result.status {
                Status::Warn => WARN_DELTA,
                Status::Fail if !check.blocking() => FAIL_DELTA,
                _ => 0,
            });
            reports.push(CheckReport {
                id: check.id().to_owned(),
                category: check.category(),
                blocking: check.blocking(),
                description: check.description().to_owned(),
                status: result.status,
                messages: result.messages,
                score_delta,
            });
        }
        QcReport::finalize(
            package.map(|p| p.manifest().package_ref().to_string()),
            package.map(|p| p.manifest().package.kind),
            package
                .and_then(|p| p.content_hash().ok())
                .map(|h| h.to_string()),
            reports,
            input.human_reviewed,
            review_reasons,
        )
    }
}
