//! The `cuvpkg.toml` manifest data model.
//!
//! See `docs/06-BIBLIOTHEQUE-COMPOSANTS.md` §3 for the reference layout. Parsing
//! ([`Manifest::from_toml`]) only checks types; [`Manifest::validate`] reports structural
//! problems (licence/redistributability consistency, parameter ranges, file paths…).

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::Error;
use crate::id::{PackageId, PackageRef};
use crate::integrity::FileHash;
use crate::layout;
use crate::license::{LicenseExpr, Redistribution};
use crate::units::{Dimension, parse_quantity};

/// The full manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// `[package]` section.
    pub package: PackageSection,
    /// `[license]` section.
    pub license: LicenseSection,
    /// `[provenance]` section.
    pub provenance: Provenance,
    /// Optional `[manufacturer]` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<Manufacturer>,
    /// `[parameters]` of a parametric family (name → definition).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Parameter>,
    /// Optional `[maintenance]` section (doc 15 §2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<Maintenance>,
    /// `[quality]`: set only by the QC pipeline.
    #[serde(default)]
    pub quality: Quality,
    /// `[files]`: BLAKE3 hash of every file (path → `b3:<hex>`).
    #[serde(default)]
    pub files: BTreeMap<String, FileHash>,
}

/// Kind of component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A single mechanical part.
    Part,
    /// A parametric family generating sizes on demand.
    ParametricFamily,
    /// An assembly of parts.
    Assembly,
    /// An electrical device (3D + symbol + terminals).
    ElectricalDevice,
    /// A schematic symbol only.
    Symbol,
    /// A material definition.
    Material,
    /// A section profile.
    Profile,
    /// A tool (geometry + work envelope), doc 15 §7.
    Tool,
    /// A human model (parametric envelopes, datasets), doc 15 §7.
    HumanModel,
}

impl Kind {
    /// All kinds, in declaration order.
    pub const ALL: [Kind; 9] = [
        Kind::Part,
        Kind::ParametricFamily,
        Kind::Assembly,
        Kind::ElectricalDevice,
        Kind::Symbol,
        Kind::Material,
        Kind::Profile,
        Kind::Tool,
        Kind::HumanModel,
    ];

    /// Manifest spelling of the kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Part => "part",
            Kind::ParametricFamily => "parametric-family",
            Kind::Assembly => "assembly",
            Kind::ElectricalDevice => "electrical-device",
            Kind::Symbol => "symbol",
            Kind::Material => "material",
            Kind::Profile => "profile",
            Kind::Tool => "tool",
            Kind::HumanModel => "human-model",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Kind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Kind::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| Error::InvalidId {
                input: s.to_owned(),
                reason: "unknown package kind".to_owned(),
            })
    }
}

/// `[package]` section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageSection {
    /// Identifier `server/namespace/name`.
    pub id: PackageId,
    /// Immutable semantic version.
    pub version: semver::Version,
    /// Kind of component.
    pub kind: Kind,
    /// Localised name (language code → text); `fr` and `en` are expected.
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    /// Optional localised description.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub description: BTreeMap<String, String>,
    /// Taxonomy paths such as `mechanical/fasteners/screws/socket-head`.
    #[serde(default)]
    pub classification: Vec<String>,
    /// Free tags.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// `[license]` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseSection {
    /// SPDX expression (mandatory).
    #[serde(default)]
    pub spdx: String,
    /// Whether the package may be redistributed (derived from the licence; `false` ⇒ never
    /// published).
    #[serde(default)]
    pub redistributable: bool,
    /// Attribution text to keep when redistributing.
    #[serde(default)]
    pub attribution: String,
}

/// Origin of a package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// Generated by Gustave (e.g. standard parts from our own tables).
    Generated,
    /// Contributed by a user.
    Contributed,
    /// Imported by a server harvester (`harvested:<harvester-id>`).
    Harvested(String),
    /// Pushed by the manufacturer.
    Manufacturer,
    /// Downloaded by a client connector with the user's own account
    /// (`connector:<connector-id>`): never redistributable.
    Connector(String),
}

impl Source {
    /// Whether packages of this origin may ever be published.
    pub fn is_publishable(&self) -> bool {
        !matches!(self, Source::Connector(_))
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Generated => f.write_str("generated"),
            Source::Contributed => f.write_str("contributed"),
            Source::Manufacturer => f.write_str("manufacturer"),
            Source::Harvested(id) => write!(f, "harvested:{id}"),
            Source::Connector(id) => write!(f, "connector:{id}"),
        }
    }
}

fn is_valid_source_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_' || b == b'.'
        })
}

impl FromStr for Source {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = |reason: &str| Error::InvalidId {
            input: s.to_owned(),
            reason: reason.to_owned(),
        };
        match s {
            "generated" => return Ok(Source::Generated),
            "contributed" => return Ok(Source::Contributed),
            "manufacturer" => return Ok(Source::Manufacturer),
            _ => {}
        }
        let (prefix, id) = s.split_once(':').ok_or_else(|| {
            err("expected generated | contributed | manufacturer | harvested:<id> | connector:<id>")
        })?;
        if !is_valid_source_id(id) {
            return Err(err("source id must match [a-z0-9._-]+"));
        }
        match prefix {
            "harvested" => Ok(Source::Harvested(id.to_owned())),
            "connector" => Ok(Source::Connector(id.to_owned())),
            _ => Err(err("unknown source prefix")),
        }
    }
}

impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// `[provenance]` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// Origin of the package.
    pub source: Source,
    /// Authors (handles or names).
    #[serde(default)]
    pub authors: Vec<String>,
    /// Creation date (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created: String,
    /// Upstream URL (for harvested or manufacturer data).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub upstream_url: String,
    /// Created with AI assistance: human review is mandatory before publication.
    #[serde(default)]
    pub ai_assisted: bool,
}

/// `[manufacturer]` section.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Manufacturer {
    /// Manufacturer name.
    #[serde(default)]
    pub name: String,
    /// Manufacturer part number.
    #[serde(default)]
    pub part_number: String,
    /// Product page.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Set only by a server after verifying the manufacturer's domain.
    #[serde(default)]
    pub verified: bool,
}

/// Type of a family parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ParamType {
    /// A length quantity (`"6 mm"`, `"M6"`).
    Length,
    /// An angle quantity (`"90 deg"`).
    Angle,
    /// A mass quantity (`"1.2 kg"`).
    Mass,
    /// A force quantity (`"2 kN"`).
    Force,
    /// One of a list of text values.
    Enum,
    /// An integer.
    Integer,
    /// A dimensionless real number.
    Number,
}

impl ParamType {
    /// Expected physical dimension for quantity types.
    pub fn dimension(self) -> Option<Dimension> {
        match self {
            ParamType::Length => Some(Dimension::Length),
            ParamType::Angle => Some(Dimension::Angle),
            ParamType::Mass => Some(Dimension::Mass),
            ParamType::Force => Some(Dimension::Force),
            ParamType::Number => Some(Dimension::Dimensionless),
            ParamType::Enum | ParamType::Integer => None,
        }
    }
}

/// A parameter value: integer, float or text (quantities are text such as `"6 mm"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    /// Integer value.
    Integer(i64),
    /// Real value.
    Float(f64),
    /// Text value.
    Text(String),
}

impl fmt::Display for ParamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParamValue::Integer(i) => write!(f, "{i}"),
            ParamValue::Float(x) => write!(f, "{x}"),
            ParamValue::Text(s) => f.write_str(s),
        }
    }
}

/// A family parameter definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    /// Parameter type.
    #[serde(rename = "type")]
    pub ty: ParamType,
    /// Discrete allowed values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ParamValue>,
    /// Continuous range `[min, max]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Vec<ParamValue>>,
    /// Default value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<ParamValue>,
    /// Free description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl Parameter {
    /// Checks every value, range bound and default against the declared type; returns one
    /// message per problem.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.values.is_empty() && self.range.is_none() {
            out.push("neither `values` nor `range` given".to_owned());
        }
        if self.ty == ParamType::Enum && self.values.is_empty() {
            out.push("enum parameter without `values`".to_owned());
        }
        if self.ty == ParamType::Enum && self.range.is_some() {
            out.push("enum parameter cannot have a `range`".to_owned());
        }
        let mut check = |what: &str, v: &ParamValue| {
            if let Err(e) = self.value_si(v) {
                out.push(format!("{what} `{v}`: {e}"));
            }
        };
        for v in &self.values {
            check("value", v);
        }
        if let Some(d) = &self.default {
            check("default", d);
        }
        if let Some(range) = &self.range {
            for v in range {
                check("range bound", v);
            }
            if range.len() != 2 {
                out.push(format!(
                    "range must have exactly 2 bounds, got {}",
                    range.len()
                ));
            } else if let (Ok(Some(a)), Ok(Some(b))) =
                (self.value_si(&range[0]), self.value_si(&range[1]))
            {
                if a >= b {
                    out.push(format!("empty range: {} ≥ {}", range[0], range[1]));
                }
            }
        }
        out
    }

    /// Numeric SI value of `v` for this parameter type (`None` for enums).
    pub fn value_si(&self, v: &ParamValue) -> Result<Option<f64>, String> {
        match (self.ty, v) {
            (ParamType::Enum, ParamValue::Text(_)) => Ok(None),
            (ParamType::Enum, _) => Err("enum values must be text".to_owned()),
            (ParamType::Integer, ParamValue::Integer(i)) => Ok(Some(*i as f64)),
            (ParamType::Integer, _) => Err("expected an integer".to_owned()),
            (ParamType::Number, ParamValue::Integer(i)) => Ok(Some(*i as f64)),
            (ParamType::Number, ParamValue::Float(x)) if x.is_finite() => Ok(Some(*x)),
            (ty, ParamValue::Text(s)) => {
                let q = parse_quantity(s).map_err(|e| e.reason)?;
                let expected = ty.dimension().unwrap_or(Dimension::Dimensionless);
                if q.dimension != expected {
                    return Err(format!("expected {expected}, found {}", q.dimension));
                }
                Ok(Some(q.si_value))
            }
            (ty, _) => Err(format!(
                "a {} must be written as a quantity string such as \"6 mm\"",
                ty.dimension().unwrap_or(Dimension::Dimensionless)
            )),
        }
    }
}

/// Maintenance role of a component (doc 15 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MaintenanceRole {
    /// Consumable (filters, belts, fuses…): replaced at an interval.
    Consumable,
    /// Wear part (bearings, bushings…): estimated life.
    Wear,
    /// Spare part (boards, motors, sensors): failure probability, lead time.
    Spare,
    /// Adjustable element (tensioners, stops…): adjustment frequency and tool.
    Adjustable,
    /// Inspection point (sight glasses, lubrication points…): frequency, visibility.
    Inspection,
    /// Permanent (frame, structure): no maintenance.
    Permanent,
}

/// Criticality of a maintenance item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Criticality {
    /// Low.
    Low,
    /// Medium.
    Medium,
    /// High.
    High,
}

/// A maintenance interval; any combination of fields may be given.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Interval {
    /// Operating hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<f64>,
    /// Cycles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycles: Option<u64>,
    /// Calendar days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

impl Interval {
    /// Whether no field is set.
    pub fn is_empty(&self) -> bool {
        self.hours.is_none() && self.cycles.is_none() && self.days.is_none()
    }
}

/// `[maintenance]` section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Maintenance {
    /// Role.
    pub role: MaintenanceRole,
    /// Replacement / adjustment / inspection interval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<Interval>,
    /// Target replacement time (e.g. `"15 min"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_time: Option<String>,
    /// Criticality.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criticality: Option<Criticality>,
    /// Estimated life for wear parts (e.g. `"20000 h"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_life: Option<String>,
    /// Supply lead time for spare parts (e.g. `"3 weeks"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_time: Option<String>,
    /// Failure probability (per year) for spare parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_probability: Option<f64>,
    /// Tool needed for adjustments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjustment_tool: Option<String>,
}

impl Maintenance {
    /// Consistency warnings between the role and the given fields.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let has_interval = self.interval.as_ref().is_some_and(|i| !i.is_empty());
        if let Some(i) = &self.interval {
            if i.hours.is_some_and(|h| !h.is_finite() || h <= 0.0) {
                out.push("interval.hours must be positive".to_owned());
            }
            if i.cycles == Some(0) || i.days == Some(0) {
                out.push("interval values must be positive".to_owned());
            }
        }
        if let Some(p) = self.failure_probability {
            if !(0.0..=1.0).contains(&p) {
                out.push("failure_probability must be within [0, 1]".to_owned());
            }
        }
        match self.role {
            MaintenanceRole::Consumable | MaintenanceRole::Inspection => {
                if !has_interval {
                    out.push(format!("role `{:?}` requires an interval", self.role).to_lowercase());
                }
            }
            MaintenanceRole::Adjustable => {
                if !has_interval {
                    out.push("role `adjustable` requires an adjustment interval".to_owned());
                }
            }
            MaintenanceRole::Wear => {
                if !has_interval && self.estimated_life.is_none() {
                    out.push("role `wear` requires `estimated_life` or an interval".to_owned());
                }
            }
            MaintenanceRole::Spare => {
                if self.lead_time.is_none() && self.failure_probability.is_none() {
                    out.push(
                        "role `spare` should give `lead_time` or `failure_probability`".to_owned(),
                    );
                }
            }
            MaintenanceRole::Permanent => {
                if has_interval
                    || self.replacement_time.is_some()
                    || self.estimated_life.is_some()
                    || self.lead_time.is_some()
                {
                    out.push("role `permanent` must not carry maintenance data".to_owned());
                }
            }
        }
        out
    }
}

/// Quality tier, set by the QC pipeline.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    /// Not evaluated, or blocking checks failed.
    #[default]
    Unrated,
    /// Valid: all blocking checks pass.
    Bronze,
    /// Complete metadata, conventions respected.
    Silver,
    /// Reviewed by a human, used and well rated.
    Gold,
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Tier::Unrated => "unrated",
            Tier::Bronze => "bronze",
            Tier::Silver => "silver",
            Tier::Gold => "gold",
        })
    }
}

/// `[quality]` section (filled by QC only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quality {
    /// Score in `0..=100`.
    #[serde(default)]
    pub score: u32,
    /// Tier.
    #[serde(default)]
    pub tier: Tier,
    /// Identifiers of the checks that passed.
    #[serde(default)]
    pub checks: Vec<String>,
}

/// Severity of a [`ManifestProblem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    /// Should be fixed; does not make the manifest invalid.
    Warning,
    /// The manifest is inconsistent.
    Error,
}

/// A structural problem found by [`Manifest::validate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestProblem {
    /// Dotted field path (e.g. `license.redistributable`).
    pub field: String,
    /// Severity.
    pub severity: Severity,
    /// Explanation.
    pub message: String,
}

impl fmt::Display for ManifestProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        write!(f, "{sev}: {}: {}", self.field, self.message)
    }
}

/// Maximum accepted manifest size in bytes.
pub const MAX_MANIFEST_SIZE: usize = 1024 * 1024;

impl Manifest {
    /// Builds a minimal manifest (no files, empty quality).
    pub fn new(id: PackageId, version: semver::Version, kind: Kind) -> Self {
        Self {
            package: PackageSection {
                id,
                version,
                kind,
                name: BTreeMap::new(),
                description: BTreeMap::new(),
                classification: Vec::new(),
                tags: Vec::new(),
            },
            license: LicenseSection {
                spdx: String::new(),
                redistributable: false,
                attribution: String::new(),
            },
            provenance: Provenance {
                source: Source::Contributed,
                authors: Vec::new(),
                created: String::new(),
                upstream_url: String::new(),
                ai_assisted: false,
            },
            manufacturer: None,
            parameters: BTreeMap::new(),
            maintenance: None,
            quality: Quality::default(),
            files: BTreeMap::new(),
        }
    }

    /// Parses a manifest from TOML text.
    pub fn from_toml(text: &str) -> Result<Self, Error> {
        if text.len() > MAX_MANIFEST_SIZE {
            return Err(Error::LimitExceeded(
                "manifest larger than 1 MiB".to_owned(),
            ));
        }
        toml::from_str(text).map_err(|e| Error::ManifestParse(e.to_string()))
    }

    /// Serializes to TOML. The output is deterministic (sorted maps) and is used as the
    /// canonical form for signatures.
    pub fn to_toml(&self) -> Result<String, Error> {
        toml::to_string(self).map_err(|e| Error::ManifestSerialize(e.to_string()))
    }

    /// `id@version` reference of this package.
    pub fn package_ref(&self) -> PackageRef {
        PackageRef::new(self.package.id.clone(), self.package.version.clone())
    }

    /// Parsed licence expression.
    pub fn license_expr(&self) -> Result<LicenseExpr, crate::license::LicenseError> {
        LicenseExpr::parse(&self.license.spdx)
    }

    /// Redistributability derived from the licence and provenance: `Forbidden` for
    /// non-redistributable licences or connector provenance.
    pub fn derived_redistribution(&self) -> Redistribution {
        if !self.provenance.source.is_publishable() {
            return Redistribution::Forbidden;
        }
        self.license_expr()
            .map_or(Redistribution::Unknown, |e| e.redistribution())
    }

    /// Reports structural problems. An empty result (or warnings only) means the manifest
    /// is consistent; QC adds further policy and completeness checks.
    pub fn validate(&self) -> Vec<ManifestProblem> {
        let mut out = Vec::new();
        let mut push = |field: &str, severity, message: String| {
            out.push(ManifestProblem {
                field: field.to_owned(),
                severity,
                message,
            });
        };
        // Licence.
        match self.license_expr() {
            Err(e) => push("license.spdx", Severity::Error, e.to_string()),
            Ok(expr) => {
                let redis = expr.redistribution();
                if self.license.redistributable && redis == Redistribution::Forbidden {
                    push(
                        "license.redistributable",
                        Severity::Error,
                        format!("licence `{expr}` forbids redistribution: must be false"),
                    );
                }
                if self.license.redistributable && redis == Redistribution::Unknown {
                    push(
                        "license.redistributable",
                        Severity::Warning,
                        format!(
                            "custom licence `{expr}`: redistribution must be assessed by a human"
                        ),
                    );
                }
                if expr.requires_attribution()
                    && self.license.attribution.trim().is_empty()
                    && self.provenance.authors.is_empty()
                {
                    push(
                        "license.attribution",
                        Severity::Warning,
                        "licence requires attribution but neither attribution nor authors are given"
                            .to_owned(),
                    );
                }
            }
        }
        if let Source::Connector(id) = &self.provenance.source {
            if self.license.redistributable {
                push(
                    "license.redistributable",
                    Severity::Error,
                    format!("packages from connector `{id}` are never redistributable"),
                );
            }
        }
        // Names and classification.
        for (lang, name) in &self.package.name {
            if name.trim().is_empty() {
                push(
                    &format!("package.name.{lang}"),
                    Severity::Warning,
                    "empty name".to_owned(),
                );
            }
        }
        for c in &self.package.classification {
            if !is_valid_classification(c) {
                push(
                    "package.classification",
                    Severity::Error,
                    format!("invalid taxonomy path `{c}` (expected lowercase `a/b/c`)"),
                );
            }
        }
        // Parameters.
        if self.package.kind == Kind::ParametricFamily && self.parameters.is_empty() {
            push(
                "parameters",
                Severity::Warning,
                "parametric family without parameters".to_owned(),
            );
        }
        for (name, p) in &self.parameters {
            for msg in p.problems() {
                push(&format!("parameters.{name}"), Severity::Error, msg);
            }
        }
        // Maintenance.
        if let Some(m) = &self.maintenance {
            for msg in m.problems() {
                push("maintenance", Severity::Warning, msg);
            }
        }
        // Files.
        for path in self.files.keys() {
            if path == crate::MANIFEST_FILE || path == crate::SIGNATURE_FILE {
                push(
                    "files",
                    Severity::Error,
                    format!("`{path}` must not be listed in [files]"),
                );
            } else if let Err(e) = layout::check_file_path(path) {
                push("files", Severity::Error, e.to_string());
            }
        }
        out
    }

    /// Whether [`validate`](Self::validate) reports no error.
    pub fn is_valid(&self) -> bool {
        self.validate()
            .iter()
            .all(|p| p.severity != Severity::Error)
    }
}

/// Whether a taxonomy path is well formed: lowercase segments `[a-z0-9-]+` joined by `/`.
pub fn is_valid_classification(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 200
        && path.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[package]
id = "gustave-cad.org/fasteners/iso4762"
version = "1.2.0"
kind = "parametric-family"
name = { fr = "Vis CHC ISO 4762", en = "Socket head cap screw ISO 4762" }
classification = ["mechanical/fasteners/screws/socket-head"]
tags = ["vis", "CHC", "métrique"]

[license]
spdx = "CC0-1.0"
redistributable = true
attribution = ""

[provenance]
source = "generated"
authors = ["@alice"]
created = "2026-10-15"
upstream_url = ""

[manufacturer]
name = ""
part_number = ""
verified = false

[parameters]
d = { type = "length", values = ["M3","M4","M5","M6","M8","M10","M12"] }
l = { type = "length", range = ["6 mm", "200 mm"] }

[maintenance]
role = "consumable"
interval = { hours = 2000 }

[quality]
score = 0
tier = "unrated"
checks = []

[files]
"geometry/model.step" = "b3:0000000000000000000000000000000000000000000000000000000000000000"
"#;

    #[test]
    fn parses_reference_example() {
        let m = Manifest::from_toml(EXAMPLE).expect("parse");
        assert_eq!(m.package.kind, Kind::ParametricFamily);
        assert_eq!(m.package.name["fr"], "Vis CHC ISO 4762");
        assert_eq!(m.parameters.len(), 2);
        assert_eq!(m.provenance.source, Source::Generated);
        assert_eq!(
            m.maintenance.as_ref().map(|x| x.role),
            Some(MaintenanceRole::Consumable)
        );
        assert_eq!(
            m.package_ref().to_string(),
            "gustave-cad.org/fasteners/iso4762@1.2.0"
        );
        let problems = m.validate();
        assert!(problems.is_empty(), "{problems:?}");
        // Round trip through the canonical form.
        let text = m.to_toml().expect("ser");
        let back = Manifest::from_toml(&text).expect("reparse");
        assert_eq!(back, m);
        assert_eq!(back.to_toml().expect("ser"), text);
    }

    #[test]
    fn sources_parse() {
        assert_eq!(
            "harvested:kicad-lib".parse::<Source>().ok(),
            Some(Source::Harvested("kicad-lib".into()))
        );
        assert_eq!(
            "connector:x".parse::<Source>().ok(),
            Some(Source::Connector("x".into()))
        );
        assert!("connector:".parse::<Source>().is_err());
        assert!("stolen:x".parse::<Source>().is_err());
        assert!("other".parse::<Source>().is_err());
        assert!(!Source::Connector("x".into()).is_publishable());
    }

    #[test]
    fn redistributable_consistency() {
        let mut m = Manifest::from_toml(EXAMPLE).expect("parse");
        m.license.spdx = "LicenseRef-proprietary".into();
        assert!(!m.is_valid());
        m.license.redistributable = false;
        assert!(m.is_valid());
        m.license.spdx = "CC0-1.0".into();
        m.license.redistributable = true;
        m.provenance.source = Source::Connector("portal".into());
        assert!(!m.is_valid());
        assert_eq!(m.derived_redistribution(), Redistribution::Forbidden);
        m.license.spdx = "Nope-1.0".into();
        assert!(m.validate().iter().any(|p| p.field == "license.spdx"));
    }

    #[test]
    fn parameter_problems() {
        let p = |ty, values: Vec<ParamValue>, range| Parameter {
            ty,
            values,
            range,
            default: None,
            description: String::new(),
        };
        use ParamValue::{Integer, Text};
        assert!(
            p(ParamType::Length, vec![Text("6 mm".into())], None)
                .problems()
                .is_empty()
        );
        assert!(
            !p(ParamType::Length, vec![Text("6 kg".into())], None)
                .problems()
                .is_empty()
        );
        assert!(
            !p(ParamType::Length, vec![Integer(6)], None)
                .problems()
                .is_empty()
        );
        assert!(!p(ParamType::Length, vec![], None).problems().is_empty());
        assert!(
            !p(
                ParamType::Length,
                vec![],
                Some(vec![Text("9 mm".into()), Text("6 mm".into())])
            )
            .problems()
            .is_empty()
        );
        assert!(
            !p(ParamType::Length, vec![], Some(vec![Text("9 mm".into())]))
                .problems()
                .is_empty()
        );
        assert!(
            p(ParamType::Integer, vec![Integer(1), Integer(2)], None)
                .problems()
                .is_empty()
        );
        assert!(
            !p(ParamType::Integer, vec![Text("x".into())], None)
                .problems()
                .is_empty()
        );
        assert!(
            p(ParamType::Enum, vec![Text("A".into())], None)
                .problems()
                .is_empty()
        );
        assert!(
            !p(ParamType::Enum, vec![], Some(vec![]))
                .problems()
                .is_empty()
        );
        assert!(
            p(ParamType::Angle, vec![Text("45 deg".into())], None)
                .problems()
                .is_empty()
        );
        assert!(
            p(
                ParamType::Mass,
                vec![],
                Some(vec![Text("1 g".into()), Text("1 kg".into())])
            )
            .problems()
            .is_empty()
        );
    }

    #[test]
    fn maintenance_roles() {
        let m = |role, interval: Option<Interval>| Maintenance {
            role,
            interval,
            replacement_time: None,
            criticality: None,
            estimated_life: None,
            lead_time: None,
            failure_probability: None,
            adjustment_tool: None,
        };
        let every = Some(Interval {
            hours: Some(100.0),
            ..Interval::default()
        });
        assert!(
            m(MaintenanceRole::Consumable, every.clone())
                .problems()
                .is_empty()
        );
        assert!(!m(MaintenanceRole::Consumable, None).problems().is_empty());
        assert!(!m(MaintenanceRole::Inspection, None).problems().is_empty());
        assert!(
            !m(MaintenanceRole::Permanent, every.clone())
                .problems()
                .is_empty()
        );
        assert!(m(MaintenanceRole::Permanent, None).problems().is_empty());
        assert!(!m(MaintenanceRole::Wear, None).problems().is_empty());
        assert!(!m(MaintenanceRole::Spare, None).problems().is_empty());
        let mut bad = m(
            MaintenanceRole::Consumable,
            Some(Interval {
                hours: Some(-1.0),
                ..Interval::default()
            }),
        );
        assert!(!bad.problems().is_empty());
        bad.interval = every;
        bad.failure_probability = Some(2.0);
        assert!(!bad.problems().is_empty());
    }

    #[test]
    fn kinds_roundtrip() {
        for k in Kind::ALL {
            assert_eq!(k.as_str().parse::<Kind>().ok(), Some(k));
        }
        assert!("widget".parse::<Kind>().is_err());
        assert!(
            Tier::Gold > Tier::Silver
                && Tier::Silver > Tier::Bronze
                && Tier::Bronze > Tier::Unrated
        );
    }

    #[test]
    fn rejects_bad_manifests() {
        assert!(Manifest::from_toml("").is_err());
        assert!(Manifest::from_toml(&EXAMPLE.replace("1.2.0", "1.2")).is_err());
        assert!(Manifest::from_toml(&EXAMPLE.replace("parametric-family", "gizmo")).is_err());
        assert!(Manifest::from_toml(&EXAMPLE.replace("\"generated\"", "\"stolen\"")).is_err());
        let mut m = Manifest::from_toml(EXAMPLE).expect("parse");
        m.files.insert("../x.step".into(), FileHash::of(b""));
        assert!(!m.is_valid());
        m.files.clear();
        m.package.classification.push("Bad Path".into());
        assert!(!m.is_valid());
    }
}
