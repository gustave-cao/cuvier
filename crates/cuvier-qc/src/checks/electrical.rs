use std::collections::BTreeSet;

use cuvpkg::manifest::Kind;
use serde::Deserialize;

use super::files::has_any;
use crate::check::{Category, Check, CheckResult, QcContext};

const SYMBOLS: &[&str] = &[
    "electrical/symbol.ksym",
    "electrical/symbol.csym",
    "electrical/symbol.svg",
];

/// Terminal functions understood by Gustave.
pub const KNOWN_FUNCTIONS: &[&str] = &[
    "coil",
    "contact-no",
    "contact-nc",
    "contact-common",
    "power",
    "neutral",
    "protective-earth",
    "ground",
    "supply",
    "signal",
    "input",
    "output",
    "shield",
    "other",
];

/// `electrical.required-files`: `electrical-device` needs `electrical/terminals.toml` and
/// a symbol; `symbol` needs a symbol.
#[derive(Debug, Clone, Copy, Default)]
pub struct ElectricalRequiredFiles;

impl Check for ElectricalRequiredFiles {
    fn id(&self) -> &'static str {
        "electrical.required-files"
    }
    fn category(&self) -> Category {
        Category::Electrical
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "terminals and symbol files are present"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        let mut failures = Vec::new();
        match p.manifest().package.kind {
            Kind::ElectricalDevice => {
                if p.file("electrical/terminals.toml").is_none() {
                    failures.push("missing `electrical/terminals.toml`".to_owned());
                }
                if !has_any(p, SYMBOLS) {
                    failures.push("missing symbol `electrical/symbol.{ksym,csym,svg}`".to_owned());
                }
            }
            Kind::Symbol => {
                if !has_any(p, SYMBOLS) {
                    failures.push("missing symbol `electrical/symbol.{ksym,csym,svg}`".to_owned());
                }
            }
            _ => return CheckResult::skipped("not an electrical package"),
        }
        CheckResult::from_findings(failures, Vec::new())
    }
}

#[derive(Deserialize)]
struct TerminalsFile {
    #[serde(default)]
    terminal: Vec<Terminal>,
}

#[derive(Deserialize)]
struct Terminal {
    #[serde(default)]
    id: String,
    #[serde(default)]
    function: Option<String>,
}

/// `electrical.terminals`: `electrical/terminals.toml` lists uniquely named terminals
/// (`[[terminal]] id = "A1" function = "coil"`), each referenced in the symbol file.
#[derive(Debug, Clone, Copy, Default)]
pub struct Terminals;

fn mentions(text: &str, id: &str) -> bool {
    text.match_indices(id).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + id.len()..].chars().next();
        let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        boundary(before) && boundary(after)
    })
}

impl Check for Terminals {
    fn id(&self) -> &'static str {
        "electrical.terminals"
    }
    fn category(&self) -> Category {
        Category::Electrical
    }
    fn blocking(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "terminals are named, unique and present in the symbol"
    }
    fn run(&self, ctx: &QcContext<'_>) -> CheckResult {
        let Some(p) = super::pkg(ctx) else {
            return CheckResult::skipped("package not loaded");
        };
        if p.manifest().package.kind != Kind::ElectricalDevice {
            return CheckResult::skipped("not an electrical device");
        }
        let Some(bytes) = p.file("electrical/terminals.toml") else {
            return CheckResult::skipped("no terminals file (see electrical.required-files)");
        };
        let parsed = std::str::from_utf8(bytes)
            .map_err(|_| "not UTF-8".to_owned())
            .and_then(|t| toml::from_str::<TerminalsFile>(t).map_err(|e| e.to_string()));
        let file = match parsed {
            Ok(f) => f,
            Err(e) => {
                return CheckResult::fail(format!("invalid `electrical/terminals.toml`: {e}"));
            }
        };
        let mut failures = Vec::new();
        let mut warnings = Vec::new();
        if file.terminal.is_empty() {
            failures.push("no `[[terminal]]` defined".to_owned());
        }
        let symbol = SYMBOLS
            .iter()
            .find_map(|s| p.file(s))
            .map(String::from_utf8_lossy);
        let mut seen = BTreeSet::new();
        for t in &file.terminal {
            let id = t.id.trim();
            if id.is_empty() {
                failures.push("terminal without `id`".to_owned());
                continue;
            }
            if !seen.insert(id) {
                failures.push(format!("duplicate terminal `{id}`"));
            }
            match t.function.as_deref() {
                None => warnings.push(format!("terminal `{id}` has no function")),
                Some(f) if !KNOWN_FUNCTIONS.contains(&f) => {
                    warnings.push(format!("terminal `{id}`: unknown function `{f}`"));
                }
                Some(_) => {}
            }
            if let Some(sym) = &symbol {
                if !mentions(sym, id) {
                    failures.push(format!("terminal `{id}` is not present in the symbol"));
                }
            }
        }
        CheckResult::from_findings(failures, warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::mentions;

    #[test]
    fn token_matching() {
        assert!(mentions("pin A1 at (0,0)", "A1"));
        assert!(!mentions("pin A12", "A1"));
        assert!(!mentions("XA1", "A1"));
        assert!(mentions("A1", "A1"));
    }
}
