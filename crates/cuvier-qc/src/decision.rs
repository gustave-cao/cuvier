//! Publication state machine (doc 06 §6).
//!
//! ```text
//! Private → Submitted → AutoQc ─┬→ Refused → Private
//!                               ├→ HumanReview ─┬→ Published → Deprecated
//!                               │               └→ ToRework → Submitted
//!                               └→ Published
//! ```

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::policy::Policy;
use crate::report::QcReport;

/// States of a package with respect to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublicationState {
    /// Created in an app, visible only to its author.
    Private,
    /// Submitted for publication.
    Submitted,
    /// Automatic QC running.
    AutoQc,
    /// A blocking check failed.
    Refused,
    /// Waiting for a moderator.
    HumanReview,
    /// Moderator asked for changes.
    ToRework,
    /// Publicly available.
    Published,
    /// Superseded by a new version or withdrawn after a confirmed report.
    Deprecated,
}

impl PublicationState {
    /// Whether `self → next` is an allowed transition.
    pub fn can_transition_to(self, next: Self) -> bool {
        use PublicationState::*;
        matches!(
            (self, next),
            (Private, Submitted)
                | (Submitted, AutoQc)
                | (AutoQc, Refused | HumanReview | Published)
                | (HumanReview, Published | ToRework)
                | (ToRework, Submitted)
                | (Refused, Private)
                | (Published, Deprecated)
        )
    }
}

impl fmt::Display for PublicationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PublicationState::Private => "private",
            PublicationState::Submitted => "submitted",
            PublicationState::AutoQc => "auto-qc",
            PublicationState::Refused => "refused",
            PublicationState::HumanReview => "human-review",
            PublicationState::ToRework => "to-rework",
            PublicationState::Published => "published",
            PublicationState::Deprecated => "deprecated",
        })
    }
}

/// Trust level of the submitting author on this server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthorTrust {
    /// First publication on this server.
    FirstPublication,
    /// Has published before but is not (yet) trusted.
    Known,
    /// Trusted author (reputation earned through accepted publications).
    Trusted,
}

/// Outcome of the automatic QC step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    /// Next state: `Refused`, `HumanReview` or `Published`.
    pub state: PublicationState,
    /// Why.
    pub reasons: Vec<String>,
}

/// Decides the state following `AutoQc`.
///
/// - any blocking failure → `Refused`;
/// - mandatory review (AI-assisted, custom licence…), first publication, untrusted
///   author, tier or score below the policy thresholds → `HumanReview`;
/// - otherwise → `Published`.
pub fn decide(report: &QcReport, author: AuthorTrust, policy: &Policy) -> Decision {
    if report.blocked {
        let reasons = report
            .blocking_failures()
            .map(|c| match c.messages.first() {
                Some(m) => format!("{}: {m}", c.id),
                None => c.id.clone(),
            })
            .collect();
        return Decision {
            state: PublicationState::Refused,
            reasons,
        };
    }
    let mut reasons = report.review_reasons.clone();
    match author {
        AuthorTrust::FirstPublication => reasons.push("first publication of the author".to_owned()),
        AuthorTrust::Known => reasons.push("author is not yet trusted".to_owned()),
        AuthorTrust::Trusted => {}
    }
    if report.tier < policy.min_tier_auto_publish {
        reasons.push(format!(
            "tier {} below the auto-publication threshold {}",
            report.tier, policy.min_tier_auto_publish
        ));
    }
    if report.score < policy.min_score_auto_publish {
        reasons.push(format!(
            "score {} below the auto-publication threshold {}",
            report.score, policy.min_score_auto_publish
        ));
    }
    let state = if reasons.is_empty() {
        PublicationState::Published
    } else {
        PublicationState::HumanReview
    };
    Decision { state, reasons }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PublicationState::*;

    #[test]
    fn transitions_follow_the_diagram() {
        assert!(Private.can_transition_to(Submitted));
        assert!(AutoQc.can_transition_to(Published));
        assert!(HumanReview.can_transition_to(ToRework));
        assert!(ToRework.can_transition_to(Submitted));
        assert!(Refused.can_transition_to(Private));
        assert!(Published.can_transition_to(Deprecated));
        assert!(!Private.can_transition_to(Published));
        assert!(!Refused.can_transition_to(Published));
        assert!(!Submitted.can_transition_to(Published));
        assert!(!Deprecated.can_transition_to(Published));
    }
}
