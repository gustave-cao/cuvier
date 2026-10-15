use cuvpkg::license::Redistribution;
use cuvpkg::manifest::{Severity, Source};

use crate::check::{Category, Check, CheckResult, QcContext};

/// `licence.spdx`: the licence is a valid SPDX expression.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpdxValid;

impl Check for SpdxValid {
    fn id(&self) -> &'static str {
        "licence.spdx"
    }
    fn category(&self) -> Category {
        Category::Licence
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "licence is a valid SPDX expression"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.manifest().license.spdx.trim().is_empty() {
            return CheckResult::fail("missing licence: [license] spdx is mandatory");
        }
        match p.manifest().license_expr() {
            Ok(_) => CheckResult::pass(),
            Err(e) => CheckResult::fail(e.to_string()),
        }
    }
}

/// `licence.redistributable`: `redistributable` is consistent with the licence and
/// provenance, and true (otherwise the package can never be published).
#[derive(Debug, Clone, Copy, Default)]
pub struct Redistributable;

impl Check for Redistributable {
    fn id(&self) -> &'static str {
        "licence.redistributable"
    }
    fn category(&self) -> Category {
        Category::Licence
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "redistributable flag is true and consistent with licence and provenance"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let m = p.manifest();
        let mut failures: Vec<String> = m
            .validate()
            .into_iter()
            .filter(|pb| pb.field == "license.redistributable" && pb.severity == Severity::Error)
            .map(|pb| pb.message)
            .collect();
        if !m.license.redistributable && failures.is_empty() {
            failures.push(
                "package is marked `redistributable = false`: it can never be published".to_owned(),
            );
        }
        let mut result = CheckResult::from_findings(failures, Vec::new());
        if result.status != crate::Status::Fail
            && m.derived_redistribution() == Redistribution::Unknown
        {
            result = CheckResult::warn(format!(
                "custom licence `{}`: redistribution rights must be confirmed",
                m.license.spdx
            ))
            .with_review("custom licence terms must be assessed by a moderator");
        }
        result
    }
}

/// `licence.policy`: the licence is accepted by the server policy.
#[derive(Debug, Clone, Copy, Default)]
pub struct LicencePolicy;

impl Check for LicencePolicy {
    fn id(&self) -> &'static str {
        "licence.policy"
    }
    fn category(&self) -> Category {
        Category::Licence
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "licence is accepted by the server policy"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let Ok(expr) = p.manifest().license_expr() else {
            return CheckResult::skipped("licence is invalid (see licence.spdx)");
        };
        if expr.is_accepted_by(&ctx.policy.accepted_licences) {
            CheckResult::pass()
        } else {
            CheckResult::fail(format!("licence `{expr}` is not accepted by this server"))
        }
    }
}

/// `licence.provenance`: provenance rules (connector packages are never publishable,
/// harvested packages keep their upstream and attribution).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProvenanceRules;

impl Check for ProvenanceRules {
    fn id(&self) -> &'static str {
        "licence.provenance"
    }
    fn category(&self) -> Category {
        Category::Licence
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "provenance is publishable and traceable"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let m = p.manifest();
        let mut failures = Vec::new();
        let mut warnings = Vec::new();
        match &m.provenance.source {
            Source::Connector(id) => failures.push(format!(
                "downloaded through client connector `{id}` with a personal account: never publishable"
            )),
            Source::Harvested(id) => {
                if m.provenance.upstream_url.trim().is_empty() {
                    warnings.push(format!("harvested by `{id}` without `upstream_url`"));
                }
            }
            Source::Manufacturer => {
                if m.manufacturer.is_none() {
                    warnings.push("source is `manufacturer` but [manufacturer] is missing".to_owned());
                }
            }
            Source::Generated | Source::Contributed => {}
        }
        if m.provenance.authors.is_empty() {
            warnings.push("no authors listed in [provenance]".to_owned());
        }
        if let Ok(expr) = m.license_expr() {
            if expr.requires_attribution()
                && m.license.attribution.trim().is_empty()
                && m.provenance.authors.is_empty()
            {
                warnings.push(format!(
                    "licence `{expr}` requires attribution but none is given"
                ));
            }
        }
        CheckResult::from_findings(failures, warnings)
    }
}

/// `licence.ai-assisted`: packages created with AI assistance always require a human
/// review before publication, whatever their score (doc 06 §6).
#[derive(Debug, Clone, Copy, Default)]
pub struct AiAssisted;

impl Check for AiAssisted {
    fn id(&self) -> &'static str {
        "licence.ai-assisted"
    }
    fn category(&self) -> Category {
        Category::Licence
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "AI-assisted packages require a human review"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.manifest().provenance.ai_assisted {
            CheckResult::pass()
                .with_message("created with AI assistance: human review required")
                .with_review("provenance.ai_assisted = true")
        } else {
            CheckResult::pass()
        }
    }
}
