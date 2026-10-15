//! Built-in checks that do not need a CAD kernel.
//!
//! | id | category | blocking |
//! |---|---|---|
//! | `security.archive` | security | yes |
//! | `security.integrity` | security | yes |
//! | `security.signature-valid` | security | yes |
//! | `security.signature-required` | security | if the policy requires signatures |
//! | `licence.spdx` | licence | yes |
//! | `licence.redistributable` | licence | yes |
//! | `licence.policy` | licence | yes |
//! | `licence.provenance` | licence | yes |
//! | `licence.ai-assisted` | licence | no (forces human review) |
//! | `metadata.manifest` | metadata | yes |
//! | `metadata.names` | metadata | no |
//! | `metadata.classification` | metadata | no |
//! | `metadata.manufacturer` | metadata | no |
//! | `metadata.maintenance` | metadata | no |
//! | `geometry.required-files` | geometry | yes |
//! | `geometry.step-sanity` | geometry | yes |
//! | `electrical.required-files` | electrical | yes |
//! | `electrical.terminals` | electrical | yes (for `electrical-device`) |
//! | `plausibility.parameters` | plausibility | no |
//! | `duplicates.content` | duplicates | no |

mod duplicates;
mod electrical;
mod files;
mod licence;
mod metadata;
mod plausibility;
mod security;
mod step;

pub use duplicates::DuplicateContent;
pub use electrical::{ElectricalRequiredFiles, Terminals};
pub use files::GeometryRequiredFiles;
pub use licence::{AiAssisted, LicencePolicy, ProvenanceRules, Redistributable, SpdxValid};
pub use metadata::{
    Classification, MaintenanceConsistency, ManifestStructure, ManufacturerInfo, Names,
};
pub use plausibility::ParameterPlausibility;
pub use security::{ArchiveSafety, Integrity, SignatureRequired, SignatureValid};
pub use step::{StepSanity, step_problems};

use crate::check::Check;
use crate::policy::Policy;

/// The standard list of checks, configured from a policy.
pub fn standard_checks(policy: &Policy) -> Vec<Box<dyn Check>> {
    vec![
        Box::new(ArchiveSafety),
        Box::new(Integrity),
        Box::new(SignatureValid),
        Box::new(SignatureRequired {
            required: policy.require_signature,
        }),
        Box::new(SpdxValid),
        Box::new(Redistributable),
        Box::new(LicencePolicy),
        Box::new(ProvenanceRules),
        Box::new(AiAssisted),
        Box::new(ManifestStructure),
        Box::new(Names),
        Box::new(Classification),
        Box::new(ManufacturerInfo),
        Box::new(MaintenanceConsistency),
        Box::new(GeometryRequiredFiles),
        Box::new(StepSanity),
        Box::new(ElectricalRequiredFiles),
        Box::new(Terminals),
        Box::new(ParameterPlausibility),
        Box::new(DuplicateContent),
    ]
}

/// Returns the package of a context; checks are only run when it is present.
pub(crate) fn pkg<'a>(ctx: &crate::check::QcContext<'a>) -> Option<&'a cuvpkg::Package> {
    ctx.package
}
