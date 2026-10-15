use crate::check::{Category, Check, CheckResult, QcContext};

/// Schemas recognised in `FILE_SCHEMA` (upper-case prefixes).
pub const KNOWN_SCHEMAS: &[&str] = &[
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING",
    "AP203_CONFIGURATION_CONTROLLED_3D_DESIGN",
    "AUTOMOTIVE_DESIGN",
    "CONFIG_CONTROL_DESIGN",
];

/// Text-level sanity of an ISO 10303-21 (STEP) file. Returns `(failures, warnings)`.
///
/// This is deliberately light: it checks the exchange-structure envelope (magic line,
/// `HEADER`/`DATA` sections, `FILE_SCHEMA`, terminator), binary content and size. It does
/// not parse entities; geometric validity needs the CAD kernel.
pub fn step_problems(bytes: &[u8], max_size: u64) -> (Vec<String>, Vec<String>) {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    if bytes.len() as u64 > max_size {
        failures.push(format!("larger than {max_size} bytes"));
        return (failures, warnings);
    }
    if bytes.contains(&0) {
        failures.push("binary content (NUL byte) in a text exchange file".to_owned());
        return (failures, warnings);
    }
    let text = String::from_utf8_lossy(bytes);
    let body = text.trim_start_matches('\u{feff}').trim();
    if !body.starts_with("ISO-10303-21;") {
        failures.push("does not start with `ISO-10303-21;`".to_owned());
        return (failures, warnings);
    }
    if !body.ends_with("END-ISO-10303-21;") {
        failures.push("does not end with `END-ISO-10303-21;`".to_owned());
    }
    let header = body.find("HEADER;");
    let data = body.find("DATA;");
    match (header, data) {
        (None, _) => failures.push("missing `HEADER;` section".to_owned()),
        (_, None) => failures.push("missing `DATA;` section".to_owned()),
        (Some(h), Some(d)) if h > d => failures.push("`HEADER;` must precede `DATA;`".to_owned()),
        (Some(h), Some(d)) => {
            let head = &body[h..d];
            if !head.contains("ENDSEC;") {
                failures.push("HEADER section is not closed by `ENDSEC;`".to_owned());
            }
            match head.find("FILE_SCHEMA") {
                None => failures.push("missing `FILE_SCHEMA` in header".to_owned()),
                Some(s) => {
                    let schema = head[s..].to_ascii_uppercase();
                    if !KNOWN_SCHEMAS.iter().any(|k| schema.contains(k)) {
                        warnings.push(
                            "unrecognised FILE_SCHEMA (expected AP242, AP214 or AP203)".to_owned(),
                        );
                    }
                }
            }
            for required in ["FILE_DESCRIPTION", "FILE_NAME"] {
                if !head.contains(required) {
                    warnings.push(format!("missing `{required}` in header"));
                }
            }
            if !body[d..].contains("ENDSEC;") {
                failures.push("DATA section is not closed by `ENDSEC;`".to_owned());
            }
            if !body[d..].contains('#') {
                warnings.push("DATA section contains no entity".to_owned());
            }
        }
    }
    if !bytes.is_ascii() {
        warnings.push("non-ASCII characters (Part 21 strings must use escapes)".to_owned());
    }
    (failures, warnings)
}

/// `geometry.step-sanity`: every `.step`/`.stp` file passes [`step_problems`].
#[derive(Debug, Clone, Copy, Default)]
pub struct StepSanity;

impl Check for StepSanity {
    fn id(&self) -> &'static str {
        "geometry.step-sanity"
    }
    fn category(&self) -> Category {
        Category::Geometry
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "STEP files have a valid ISO 10303-21 envelope (text-level check)"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let mut failures = Vec::new();
        let mut warnings = Vec::new();
        let mut any = false;
        for (path, bytes) in p.files() {
            if !(path.ends_with(".step") || path.ends_with(".stp")) {
                continue;
            }
            any = true;
            let (f, w) = step_problems(bytes, ctx.policy.max_step_size);
            failures.extend(f.into_iter().map(|m| format!("`{path}`: {m}")));
            warnings.extend(w.into_iter().map(|m| format!("`{path}`: {m}")));
        }
        if !any {
            return CheckResult::skipped("no STEP file");
        }
        CheckResult::from_findings(failures, warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('a','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn valid_step() {
        let (f, w) = step_problems(OK.as_bytes(), 1 << 20);
        assert!(f.is_empty() && w.is_empty(), "{f:?} {w:?}");
    }

    #[test]
    fn invalid_steps() {
        let fails = |s: &str| !step_problems(s.as_bytes(), 1 << 20).0.is_empty();
        assert!(fails("solid cube"));
        assert!(fails(&OK.replace("HEADER;", "HEAD;")));
        assert!(fails(&OK.replace("DATA;", "DAT;")));
        assert!(fails(&OK.replace("FILE_SCHEMA", "FILE_SKEMA")));
        assert!(fails(&OK.replace("END-ISO-10303-21;", "")));
        assert!(fails(&OK.replace("ENDSEC;\nDATA", "DATA")));
        assert!(fails(&format!("{OK}\0")));
        assert!(!step_problems(OK.as_bytes(), 10).0.is_empty());
        let (f, w) = step_problems(
            OK.replace("AUTOMOTIVE_DESIGN", "MY_SCHEMA").as_bytes(),
            1 << 20,
        );
        assert!(f.is_empty() && !w.is_empty());
    }
}
