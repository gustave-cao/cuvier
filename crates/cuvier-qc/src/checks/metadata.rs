use cuvpkg::manifest::{Kind, Severity};

use crate::check::{Category, Check, CheckResult, QcContext};

/// `metadata.manifest`: the manifest has no structural error (identity, classification
/// syntax, `[files]` paths…). Licence and parameter errors are reported by their own
/// checks.
#[derive(Debug, Clone, Copy, Default)]
pub struct ManifestStructure;

impl Check for ManifestStructure {
    fn id(&self) -> &'static str {
        "metadata.manifest"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "manifest is structurally valid"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let failures = p
            .manifest()
            .validate()
            .into_iter()
            .filter(|pb| {
                pb.severity == Severity::Error
                    && !pb.field.starts_with("license")
                    && !pb.field.starts_with("parameters")
            })
            .map(|pb| pb.to_string())
            .collect();
        CheckResult::from_findings(failures, Vec::new())
    }
}

/// `metadata.names`: French and English names are present.
#[derive(Debug, Clone, Copy, Default)]
pub struct Names;

/// Languages every package should be named in.
pub const REQUIRED_LANGUAGES: [&str; 2] = ["fr", "en"];

impl Check for Names {
    fn id(&self) -> &'static str {
        "metadata.names"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "name given in French and English"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let names = &p.manifest().package.name;
        let warnings = REQUIRED_LANGUAGES
            .iter()
            .filter(|l| names.get(**l).is_none_or(|n| n.trim().is_empty()))
            .map(|l| format!("missing name in `{l}`"))
            .collect();
        CheckResult::from_findings(Vec::new(), warnings)
    }
}

/// `metadata.classification`: at least one taxonomy path is given.
#[derive(Debug, Clone, Copy, Default)]
pub struct Classification;

impl Check for Classification {
    fn id(&self) -> &'static str {
        "metadata.classification"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "package is classified in the taxonomy"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.manifest().package.classification.is_empty() {
            CheckResult::warn("no classification path")
        } else {
            CheckResult::pass()
        }
    }
}

/// `metadata.manufacturer`: manufacturer information is complete when present, and the
/// `verified` flag is not self-asserted.
#[derive(Debug, Clone, Copy, Default)]
pub struct ManufacturerInfo;

impl Check for ManufacturerInfo {
    fn id(&self) -> &'static str {
        "metadata.manufacturer"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "manufacturer name and part number when [manufacturer] is present"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let Some(mf) = &p.manifest().manufacturer else {
            return CheckResult::skipped("no [manufacturer] section");
        };
        let all_empty = mf.name.trim().is_empty() && mf.part_number.trim().is_empty();
        if all_empty && !mf.verified {
            return CheckResult::skipped("empty [manufacturer] section");
        }
        let mut warnings = Vec::new();
        if mf.name.trim().is_empty() {
            warnings.push("manufacturer name missing".to_owned());
        }
        if mf.part_number.trim().is_empty() {
            warnings.push("manufacturer part number missing".to_owned());
        }
        if mf.verified {
            warnings.push(
                "`verified = true` can only be set by a server after domain verification; it will be ignored"
                    .to_owned(),
            );
        }
        CheckResult::from_findings(Vec::new(), warnings)
    }
}

/// `metadata.maintenance`: the maintenance role is consistent with its fields and with
/// the package kind (doc 15 §2).
#[derive(Debug, Clone, Copy, Default)]
pub struct MaintenanceConsistency;

impl Check for MaintenanceConsistency {
    fn id(&self) -> &'static str {
        "metadata.maintenance"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "maintenance role consistent with its data"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let m = p.manifest();
        let Some(maint) = &m.maintenance else {
            return CheckResult::skipped("no [maintenance] section");
        };
        let mut warnings = maint.problems();
        if matches!(
            m.package.kind,
            Kind::Symbol | Kind::Material | Kind::HumanModel
        ) {
            warnings.push(format!(
                "a `{}` package cannot carry a maintenance role",
                m.package.kind
            ));
        }
        CheckResult::from_findings(Vec::new(), warnings)
    }
}
