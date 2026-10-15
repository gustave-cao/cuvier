use crate::check::{Category, Check, CheckResult, QcContext};

/// `security.archive`: the package loaded without violating safety rules (paths,
/// extensions, symlinks, duplicates, size/count/ratio limits).
#[derive(Debug, Clone, Copy, Default)]
pub struct ArchiveSafety;

impl Check for ArchiveSafety {
    fn id(&self) -> &'static str {
        "security.archive"
    }
    fn category(&self) -> Category {
        Category::Security
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "archive layout, file types and size limits"
    }
    fn needs_package(&self) -> bool {
        false
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        if let Some(err) = ctx.load_error {
            return CheckResult::fail(format!("package rejected: {err}"));
        }
        let Some(p) = ctx.package else {
            return CheckResult::fail("no package");
        };
        let limits = &ctx.policy.limits;
        let mut failures = Vec::new();
        if p.total_size() > limits.max_total_size {
            failures.push(format!(
                "package size {} bytes exceeds the limit of {} bytes",
                p.total_size(),
                limits.max_total_size
            ));
        }
        if p.files().len() + 2 > limits.max_files {
            failures.push(format!("too many files (limit {})", limits.max_files));
        }
        for (path, bytes) in p.files() {
            if bytes.len() as u64 > limits.max_file_size {
                failures.push(format!("file `{path}` exceeds the per-file size limit"));
            }
            if let Err(e) = cuvpkg::layout::check_file_path(path) {
                failures.push(e.to_string());
            }
        }
        CheckResult::from_findings(failures, Vec::new())
    }
}

/// `security.integrity`: every file is declared in `[files]` with a matching BLAKE3 hash.
#[derive(Debug, Clone, Copy, Default)]
pub struct Integrity;

impl Check for Integrity {
    fn id(&self) -> &'static str {
        "security.integrity"
    }
    fn category(&self) -> Category {
        Category::Security
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "BLAKE3 hashes in [files] match the content"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.manifest().files.is_empty() && !p.files().is_empty() {
            return CheckResult::fail("[files] is empty: run `cuvier hash` to declare file hashes");
        }
        CheckResult::from_findings(p.verify_integrity().problems(), Vec::new())
    }
}

/// `security.signature-valid`: a present `SIGNATURE` parses and, when trusted keys are
/// given, verifies against them.
#[derive(Debug, Clone, Copy, Default)]
pub struct SignatureValid;

impl Check for SignatureValid {
    fn id(&self) -> &'static str {
        "security.signature-valid"
    }
    fn category(&self) -> Category {
        Category::Security
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "SIGNATURE is well formed and verifies against trusted keys"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let Some(sig) = p.signature() else {
            return CheckResult::skipped("package is not signed");
        };
        if let Err(e) = sig {
            return CheckResult::fail(e.to_string());
        }
        match ctx.trust {
            Some(store) if !store.is_empty() => match store.verify_package(p) {
                Ok(v) => CheckResult::pass()
                    .with_message(format!("signed by `{}` ({})", v.label, v.key_id)),
                Err(e) => CheckResult::fail(e.to_string()),
            },
            _ => CheckResult::warn("signature present but not verified: no trusted keys given")
                .with_score_delta(0),
        }
    }
}

/// `security.signature-required`: a signature is present (blocking only when the policy
/// requires signatures).
#[derive(Debug, Clone, Copy, Default)]
pub struct SignatureRequired {
    /// Whether the policy requires a signature.
    pub required: bool,
}

impl Check for SignatureRequired {
    fn id(&self) -> &'static str {
        "security.signature-required"
    }
    fn category(&self) -> Category {
        Category::Security
    }
    fn blocking(&self) -> bool {
        self.required
    }
    fn description(&self) -> &'static str {
        "package carries a SIGNATURE"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.signature_text().is_some() {
            CheckResult::pass()
        } else if self.required {
            CheckResult::fail("this server requires signed packages (`cuvier sign`)")
        } else {
            CheckResult::warn("package is not signed").with_score_delta(-2)
        }
    }
}
