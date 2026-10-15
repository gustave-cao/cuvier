use cuvpkg::manifest::Kind;

use crate::check::{Category, Check, CheckResult, QcContext};

/// `plausibility.parameters`: family parameter values, ranges and defaults parse as
/// quantities of the declared dimension (`"6 mm"`, `"M6"`, `"90 deg"`…), ranges are not
/// empty, and defaults fall inside the declared values or range.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParameterPlausibility;

impl Check for ParameterPlausibility {
    fn id(&self) -> &'static str {
        "plausibility.parameters"
    }
    fn category(&self) -> Category {
        Category::Plausibility
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "family parameters are consistent with their declared types"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let m = p.manifest();
        if m.parameters.is_empty() {
            if m.package.kind == Kind::ParametricFamily {
                return CheckResult::warn("parametric family without [parameters]")
                    .with_score_delta(-10);
            }
            return CheckResult::skipped("no parameters");
        }
        let mut warnings = Vec::new();
        for (name, param) in &m.parameters {
            warnings.extend(
                param
                    .problems()
                    .into_iter()
                    .map(|e| format!("`{name}`: {e}")),
            );
            if let Some(default) = &param.default {
                let Ok(Some(d)) = param.value_si(default) else {
                    continue;
                };
                let in_values = param.values.iter().any(|v| {
                    param
                        .value_si(v)
                        .ok()
                        .flatten()
                        .is_some_and(|x| (x - d).abs() <= 1e-9 * x.abs().max(1.0))
                });
                let in_range = param.range.as_ref().is_some_and(|r| {
                    r.len() == 2
                        && matches!(
                            (param.value_si(&r[0]), param.value_si(&r[1])),
                            (Ok(Some(a)), Ok(Some(b))) if a <= d && d <= b
                        )
                });
                if !in_values && !in_range {
                    warnings.push(format!(
                        "`{name}`: default `{default}` is outside the declared values/range"
                    ));
                }
            }
        }
        CheckResult::from_findings(Vec::new(), warnings)
    }
}
