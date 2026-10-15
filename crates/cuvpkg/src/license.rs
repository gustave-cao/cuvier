//! Built-in SPDX licence table and redistributability rules.
//!
//! The table only lists licences commonly met in component libraries. Custom terms are
//! expressed with `LicenseRef-…` identifiers; two of them have a fixed meaning:
//! `LicenseRef-proprietary` and `LicenseRef-no-redistribution` (both forbid redistribution).
//!
//! Simple SPDX expressions are supported: `A OR B`, `A AND B` (not mixed), and
//! `A WITH exception` for a few known exceptions. Parentheses are not supported.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Whether a licence allows redistribution of the component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Redistribution {
    /// Redistribution is allowed (possibly with conditions such as attribution).
    Allowed,
    /// Redistribution is forbidden: the package must never be published.
    Forbidden,
    /// Unknown custom terms (`LicenseRef-…`): must be assessed by a human.
    Unknown,
}

/// Properties of a known licence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LicenseInfo {
    /// SPDX identifier.
    pub id: &'static str,
    /// Redistribution status.
    pub redistribution: Redistribution,
    /// Attribution must be kept.
    pub attribution: bool,
    /// Derived works must keep the same licence (copyleft / share-alike).
    pub share_alike: bool,
    /// Commercial use is forbidden.
    pub non_commercial: bool,
    /// Modifications may not be distributed.
    pub no_derivatives: bool,
}

const fn lic(
    id: &'static str,
    redistribution: Redistribution,
    attribution: bool,
    share_alike: bool,
    non_commercial: bool,
    no_derivatives: bool,
) -> LicenseInfo {
    LicenseInfo {
        id,
        redistribution,
        attribution,
        share_alike,
        non_commercial,
        no_derivatives,
    }
}

use Redistribution::{Allowed, Forbidden};

/// Licences known by this crate.
pub const KNOWN_LICENSES: &[LicenseInfo] = &[
    // Public domain / permissive.
    lic("CC0-1.0", Allowed, false, false, false, false),
    lic("PDDL-1.0", Allowed, false, false, false, false),
    lic("Unlicense", Allowed, false, false, false, false),
    lic("0BSD", Allowed, false, false, false, false),
    lic("MIT-0", Allowed, false, false, false, false),
    lic("MIT", Allowed, true, false, false, false),
    lic("ISC", Allowed, true, false, false, false),
    lic("Zlib", Allowed, true, false, false, false),
    lic("BSD-2-Clause", Allowed, true, false, false, false),
    lic("BSD-3-Clause", Allowed, true, false, false, false),
    lic("Apache-2.0", Allowed, true, false, false, false),
    lic("CC-BY-3.0", Allowed, true, false, false, false),
    lic("CC-BY-4.0", Allowed, true, false, false, false),
    lic("ODC-By-1.0", Allowed, true, false, false, false),
    lic("CERN-OHL-P-2.0", Allowed, true, false, false, false),
    // Share-alike / copyleft.
    lic("CC-BY-SA-3.0", Allowed, true, true, false, false),
    lic("CC-BY-SA-4.0", Allowed, true, true, false, false),
    lic("ODbL-1.0", Allowed, true, true, false, false),
    lic("CERN-OHL-1.2", Allowed, true, true, false, false),
    lic("CERN-OHL-W-2.0", Allowed, true, true, false, false),
    lic("CERN-OHL-S-2.0", Allowed, true, true, false, false),
    lic("TAPR-OHL-1.0", Allowed, true, true, false, false),
    lic("MPL-2.0", Allowed, true, true, false, false),
    lic("LGPL-2.1-or-later", Allowed, true, true, false, false),
    lic("LGPL-3.0-or-later", Allowed, true, true, false, false),
    lic("GPL-2.0-or-later", Allowed, true, true, false, false),
    lic("GPL-3.0-only", Allowed, true, true, false, false),
    lic("GPL-3.0-or-later", Allowed, true, true, false, false),
    // Restrictive Creative Commons variants (redistributable, but rarely acceptable).
    lic("CC-BY-NC-4.0", Allowed, true, false, true, false),
    lic("CC-BY-NC-SA-4.0", Allowed, true, true, true, false),
    lic("CC-BY-ND-4.0", Allowed, true, false, false, true),
    lic("CC-BY-NC-ND-4.0", Allowed, true, false, true, true),
    // Custom references with a fixed meaning in Cuvier.
    lic(
        "LicenseRef-proprietary",
        Forbidden,
        false,
        false,
        false,
        false,
    ),
    lic(
        "LicenseRef-no-redistribution",
        Forbidden,
        false,
        false,
        false,
        false,
    ),
];

/// Licence exceptions accepted after `WITH`.
pub const KNOWN_EXCEPTIONS: &[&str] = &[
    "LLVM-exception",
    "Classpath-exception-2.0",
    "KiCad-libraries-exception",
    "Font-exception-2.0",
];

/// Licences considered "open" and accepted by default by a community server.
pub const DEFAULT_ACCEPTED: &[&str] = &[
    "CC0-1.0",
    "PDDL-1.0",
    "Unlicense",
    "0BSD",
    "MIT-0",
    "MIT",
    "ISC",
    "Zlib",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "Apache-2.0",
    "CC-BY-3.0",
    "CC-BY-4.0",
    "ODC-By-1.0",
    "CERN-OHL-P-2.0",
    "CC-BY-SA-3.0",
    "CC-BY-SA-4.0",
    "ODbL-1.0",
    "CERN-OHL-1.2",
    "CERN-OHL-W-2.0",
    "CERN-OHL-S-2.0",
    "TAPR-OHL-1.0",
    "MPL-2.0",
];

/// Looks up a single licence identifier (case-sensitive, as SPDX ids are).
pub fn lookup(id: &str) -> Option<&'static LicenseInfo> {
    KNOWN_LICENSES.iter().find(|l| l.id == id)
}

/// Error raised by [`LicenseExpr::parse`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid licence expression `{expr}`: {reason}")]
pub struct LicenseError {
    /// Offending expression.
    pub expr: String,
    /// Why it is invalid.
    pub reason: String,
}

/// How the terms of an expression combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// A single licence.
    Single,
    /// The licensee may pick any term.
    Or,
    /// All terms apply at the same time.
    And,
}

/// One term of an expression: a licence id with an optional exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseTerm {
    /// Licence identifier (known or `LicenseRef-…`).
    pub id: String,
    /// Exception after `WITH`, if any.
    pub exception: Option<String>,
}

impl LicenseTerm {
    /// Known properties of the licence, `None` for an unknown `LicenseRef-…`.
    pub fn info(&self) -> Option<&'static LicenseInfo> {
        lookup(&self.id)
    }

    /// Redistribution status of this term.
    pub fn redistribution(&self) -> Redistribution {
        self.info()
            .map_or(Redistribution::Unknown, |i| i.redistribution)
    }
}

/// A parsed (simple) SPDX licence expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseExpr {
    /// How terms combine.
    pub combinator: Combinator,
    /// The terms, in order.
    pub terms: Vec<LicenseTerm>,
}

impl LicenseExpr {
    /// Parses and validates an expression. Every id must be known or a syntactically valid
    /// `LicenseRef-…`.
    pub fn parse(expr: &str) -> Result<Self, LicenseError> {
        let err = |reason: String| LicenseError {
            expr: expr.to_owned(),
            reason,
        };
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return Err(err("empty licence".to_owned()));
        }
        if trimmed.contains(['(', ')']) {
            return Err(err("parentheses are not supported".to_owned()));
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        let has_or = words.contains(&"OR");
        let has_and = words.contains(&"AND");
        if has_or && has_and {
            return Err(err("mixing AND and OR requires parentheses".to_owned()));
        }
        let (combinator, sep) = if has_or {
            (Combinator::Or, "OR")
        } else if has_and {
            (Combinator::And, "AND")
        } else {
            (Combinator::Single, "")
        };
        let groups: Vec<&[&str]> = if sep.is_empty() {
            vec![&words[..]]
        } else {
            words.split(|w| *w == sep).collect()
        };
        let mut terms = Vec::new();
        for group in groups {
            let term = match group {
                [id] => LicenseTerm {
                    id: (*id).to_owned(),
                    exception: None,
                },
                [id, "WITH", exc] => {
                    if !KNOWN_EXCEPTIONS.contains(exc) {
                        return Err(err(format!("unknown licence exception `{exc}`")));
                    }
                    LicenseTerm {
                        id: (*id).to_owned(),
                        exception: Some((*exc).to_owned()),
                    }
                }
                [] => return Err(err("dangling operator".to_owned())),
                _ => return Err(err(format!("cannot parse `{}`", group.join(" ")))),
            };
            if lookup(&term.id).is_none() && !is_license_ref(&term.id) {
                return Err(err(format!("unknown SPDX identifier `{}`", term.id)));
            }
            terms.push(term);
        }
        Ok(Self { combinator, terms })
    }

    /// Redistribution status of the whole expression.
    ///
    /// For `OR`, the most favourable term wins; for `AND`, the most restrictive one.
    pub fn redistribution(&self) -> Redistribution {
        let statuses: Vec<Redistribution> = self.terms.iter().map(|t| t.redistribution()).collect();
        let any = |r| statuses.contains(&r);
        match self.combinator {
            Combinator::Or => {
                if any(Redistribution::Allowed) {
                    Redistribution::Allowed
                } else if any(Redistribution::Unknown) {
                    Redistribution::Unknown
                } else {
                    Redistribution::Forbidden
                }
            }
            Combinator::Single | Combinator::And => {
                if any(Redistribution::Forbidden) {
                    Redistribution::Forbidden
                } else if any(Redistribution::Unknown) {
                    Redistribution::Unknown
                } else {
                    Redistribution::Allowed
                }
            }
        }
    }

    /// Whether attribution must be kept (any term requiring it, for `AND`; all terms, for
    /// `OR`).
    pub fn requires_attribution(&self) -> bool {
        let mut it = self
            .terms
            .iter()
            .map(|t| t.info().is_none_or(|i| i.attribution));
        match self.combinator {
            Combinator::Or => it.all(|b| b),
            Combinator::Single | Combinator::And => it.any(|b| b),
        }
    }

    /// Whether the expression is acceptable under a list of accepted licence ids
    /// (an `OR` expression needs one accepted term, an `AND` expression needs all).
    pub fn is_accepted_by<S: AsRef<str>>(&self, accepted: &[S]) -> bool {
        let ok = |t: &LicenseTerm| accepted.iter().any(|a| a.as_ref() == t.id);
        match self.combinator {
            Combinator::Or => self.terms.iter().any(ok),
            Combinator::Single | Combinator::And => self.terms.iter().all(ok),
        }
    }
}

impl fmt::Display for LicenseExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sep = match self.combinator {
            Combinator::Or => " OR ",
            Combinator::And | Combinator::Single => " AND ",
        };
        for (i, t) in self.terms.iter().enumerate() {
            if i > 0 {
                f.write_str(sep)?;
            }
            f.write_str(&t.id)?;
            if let Some(e) = &t.exception {
                write!(f, " WITH {e}")?;
            }
        }
        Ok(())
    }
}

/// Whether `id` is a syntactically valid `LicenseRef-[A-Za-z0-9.-]+`.
pub fn is_license_ref(id: &str) -> bool {
    id.strip_prefix("LicenseRef-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_refs() {
        assert!(lookup("CC0-1.0").is_some());
        assert!(lookup("cc0-1.0").is_none());
        assert!(is_license_ref("LicenseRef-acme-terms.v2"));
        assert!(!is_license_ref("LicenseRef-"));
        assert!(!is_license_ref("LicenseRef-a b"));
        assert!(LicenseExpr::parse("Foo-1.0").is_err());
    }

    #[test]
    fn redistribution_rules() {
        let r = |s: &str| LicenseExpr::parse(s).expect("valid").redistribution();
        assert_eq!(r("CC-BY-4.0"), Redistribution::Allowed);
        assert_eq!(r("LicenseRef-proprietary"), Redistribution::Forbidden);
        assert_eq!(r("LicenseRef-acme"), Redistribution::Unknown);
        assert_eq!(r("MIT OR LicenseRef-proprietary"), Redistribution::Allowed);
        assert_eq!(
            r("MIT AND LicenseRef-proprietary"),
            Redistribution::Forbidden
        );
        assert_eq!(
            r("LicenseRef-acme OR LicenseRef-proprietary"),
            Redistribution::Unknown
        );
        assert_eq!(
            r("CC-BY-SA-4.0 WITH KiCad-libraries-exception"),
            Redistribution::Allowed
        );
    }

    #[test]
    fn expression_syntax() {
        assert!(LicenseExpr::parse("").is_err());
        assert!(LicenseExpr::parse("MIT OR").is_err());
        assert!(LicenseExpr::parse("MIT OR Apache-2.0 AND CC0-1.0").is_err());
        assert!(LicenseExpr::parse("(MIT)").is_err());
        assert!(LicenseExpr::parse("MIT WITH Nope").is_err());
        let e = LicenseExpr::parse("MIT OR Apache-2.0").expect("valid");
        assert_eq!(e.to_string(), "MIT OR Apache-2.0");
        assert!(e.is_accepted_by(&["Apache-2.0"]));
        assert!(
            !LicenseExpr::parse("MIT AND CC-BY-NC-4.0")
                .expect("valid")
                .is_accepted_by(DEFAULT_ACCEPTED)
        );
        assert!(
            !LicenseExpr::parse("CC0-1.0")
                .expect("v")
                .requires_attribution()
        );
        assert!(
            LicenseExpr::parse("CC-BY-4.0")
                .expect("v")
                .requires_attribution()
        );
    }

    #[test]
    fn default_accepted_are_known_and_redistributable() {
        for id in DEFAULT_ACCEPTED {
            let info = lookup(id).expect("known");
            assert_eq!(info.redistribution, Redistribution::Allowed);
            assert!(!info.non_commercial && !info.no_derivatives);
        }
    }
}
