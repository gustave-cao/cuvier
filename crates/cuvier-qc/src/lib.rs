//! # cuvier-qc — automatic quality control of Cuvier packages
//!
//! Shared by the client (the author sees the report *before* publishing) and the server
//! (doc 06 §6). The pipeline runs pluggable [`Check`]s over a package, computes a score
//! and a quality [`Tier`](cuvpkg::manifest::Tier), and produces a [`QcReport`] (JSON or
//! text). [`decide`] then applies the publication state machine given the report, the
//! author's trust level and the server [`Policy`].
//!
//! The checks implemented here do not need a CAD kernel: archive safety, licences,
//! provenance, manifest completeness, required files, integrity, signatures, a text-level
//! STEP sanity check, family parameter plausibility and content duplicates.

pub mod check;
pub mod checks;
pub mod decision;
pub mod pipeline;
pub mod policy;
pub mod report;

pub use check::{Category, Check, CheckResult, QcContext, Status};
pub use decision::{AuthorTrust, Decision, PublicationState, decide};
pub use pipeline::{Pipeline, QcInput};
pub use policy::Policy;
pub use report::{CheckReport, QcReport};
