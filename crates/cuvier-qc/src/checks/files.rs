use cuvpkg::Package;
use cuvpkg::manifest::Kind;

use crate::check::{Category, Check, CheckResult, QcContext};

/// Whether the package has at least one of the given files.
pub(crate) fn has_any(p: &Package, paths: &[&str]) -> bool {
    paths.iter().any(|f| p.file(f).is_some())
}

/// `geometry.required-files`: files required by the package kind (except electrical
/// data, see `electrical.required-files`).
///
/// | kind | required |
/// |---|---|
/// | `part`, `assembly` | `geometry/model.step` (or `.stp`) |
/// | `parametric-family` | `geometry/model.step`, `family/generator.wasm` or `family/table.{csv,toml,json}` |
/// | `profile` | `drawings/section.{dxf,svg}` or `geometry/model.step` |
/// | `tool` | `geometry/model.{step,stp,glb}` and an envelope: `tool/envelope.toml` or `geometry/envelope.{step,stp,glb,stl}` |
/// | `human-model` | `human/model.toml` |
/// | `material` | `material/properties.toml` |
/// | `electrical-device` | (warning only) a 3D model |
#[derive(Debug, Clone, Copy, Default)]
pub struct GeometryRequiredFiles;

const MODEL_STEP: &[&str] = &["geometry/model.step", "geometry/model.stp"];

impl Check for GeometryRequiredFiles {
    fn id(&self) -> &'static str {
        "geometry.required-files"
    }
    fn category(&self) -> Category {
        Category::Geometry
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "files required by the package kind are present"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let mut failures = Vec::new();
        let mut warnings = Vec::new();
        let mut require = |ok: bool, what: &str| {
            if !ok {
                failures.push(format!("missing {what}"));
            }
        };
        match p.manifest().package.kind {
            Kind::Part | Kind::Assembly => require(has_any(p, MODEL_STEP), "`geometry/model.step`"),
            Kind::ParametricFamily => require(
                has_any(p, MODEL_STEP)
                    || has_any(
                        p,
                        &[
                            "family/generator.wasm",
                            "family/table.csv",
                            "family/table.toml",
                            "family/table.json",
                        ],
                    ),
                "`geometry/model.step`, `family/generator.wasm` or `family/table.*`",
            ),
            Kind::Profile => require(
                has_any(p, MODEL_STEP)
                    || has_any(p, &["drawings/section.dxf", "drawings/section.svg"]),
                "`drawings/section.dxf` or `geometry/model.step`",
            ),
            Kind::Tool => {
                require(
                    has_any(
                        p,
                        &[
                            "geometry/model.step",
                            "geometry/model.stp",
                            "geometry/model.glb",
                        ],
                    ),
                    "tool geometry `geometry/model.step`",
                );
                let envelope_toml = p.file("tool/envelope.toml");
                require(
                    envelope_toml.is_some()
                        || has_any(
                            p,
                            &[
                                "geometry/envelope.step",
                                "geometry/envelope.stp",
                                "geometry/envelope.glb",
                                "geometry/envelope.stl",
                            ],
                        ),
                    "tool envelope description (`tool/envelope.toml` or `geometry/envelope.*`)",
                );
                if let Some(bytes) = envelope_toml {
                    let parsed = std::str::from_utf8(bytes)
                        .ok()
                        .and_then(|t| t.parse::<toml::Table>().ok());
                    match parsed {
                        None => failures.push("`tool/envelope.toml` is not valid TOML".to_owned()),
                        Some(t) if t.is_empty() => {
                            failures.push("`tool/envelope.toml` is empty".to_owned());
                        }
                        Some(_) => {}
                    }
                }
            }
            Kind::HumanModel => require(p.file("human/model.toml").is_some(), "`human/model.toml`"),
            Kind::Material => require(
                p.file("material/properties.toml").is_some(),
                "`material/properties.toml`",
            ),
            Kind::ElectricalDevice => {
                if !has_any(p, MODEL_STEP) {
                    warnings.push("no 3D model (`geometry/model.step`)".to_owned());
                }
            }
            Kind::Symbol => return CheckResult::skipped("symbols have no geometry"),
        }
        if !matches!(p.manifest().package.kind, Kind::Symbol | Kind::Material)
            && !p.files().keys().any(|k| k.starts_with("thumbnails/"))
        {
            warnings.push("no thumbnail (`thumbnails/*.webp|png`)".to_owned());
        }
        CheckResult::from_findings(failures, warnings).with_score_delta_for_warn(-2)
    }
}

trait WarnDelta {
    fn with_score_delta_for_warn(self, delta: i32) -> Self;
}

impl WarnDelta for CheckResult {
    fn with_score_delta_for_warn(self, delta: i32) -> Self {
        if self.status == crate::Status::Warn {
            self.with_score_delta(delta)
        } else {
            self
        }
    }
}
