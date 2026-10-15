use crate::check::{Category, Check, CheckResult, QcContext};

/// `duplicates.content`: the package content hash is not already known (a duplicate leads
/// to a merge proposal, not a refusal). Geometric (pose-invariant) hashes need the CAD
/// kernel and are not computed here.
#[derive(Debug, Clone, Copy, Default)]
pub struct DuplicateContent;

impl Check for DuplicateContent {
    fn id(&self) -> &'static str {
        "duplicates.content"
    }
    fn category(&self) -> Category {
        Category::Duplicates
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "package content is not a duplicate of a known package"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        match p.content_hash() {
            Err(e) => CheckResult::warn(format!("cannot compute content hash: {e}")),
            Ok(h) if ctx.known_content_hashes.contains(&h) => CheckResult::warn(format!(
                "identical content already known ({h}): propose a merge"
            )),
            Ok(h) => CheckResult::pass().with_message(format!("content hash {h}")),
        }
    }
}
