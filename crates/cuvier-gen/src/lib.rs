//! # cuvier-gen — deterministic generators of standard-part packages
//!
//! Produces `.cuvpkg` packages ([`cuvpkg::Package`]) for parametric families of
//! standard parts, from **sourced dimension tables** embedded in the crate (`data/*.toml`,
//! traced in `PROVENANCE.md`) and the polyhedral kernel of `gustave-kernel`:
//!
//! | family | part |
//! |---|---|
//! | `iso4762` | socket head cap screw, ISO 4762 / DIN 912 style |
//! | `iso4017` | hexagon head screw, ISO 4017 style |
//! | `iso4032` | hexagon nut, ISO 4032 style |
//! | `iso7089` | plain washer, ISO 7089 style |
//! | `en60715` | 35 × 7.5 top-hat rail, EN 60715 style, length as a parameter |
//! | `bearing6000` | deep groove ball bearing envelope, 60 series |
//!
//! Geometry is simplified but dimensionally faithful (threads, chamfers and fillets are
//! not modelled; see [`families`]). Each package contains `geometry/model.step` (STEP
//! AP242, planar B-rep from the kernel), `drawings/preview.svg`,
//! `thumbnails/preview.png` and `family/generator.toml` (generator, version, table revision, sources, values used).
//!
//! Generation is **deterministic**: the same request and options always give
//! byte-identical archives (fixed dates and time stamps, sorted maps, fixed number
//! formatting, deterministic kernel).
//!
//! ```no_run
//! use cuvier_gen::{Family, FamilyId, GenOptions, Request, generate};
//! let family = Family::load(FamilyId::Iso4762)?;
//! let out = generate(&family, &Request { size: "M6".into(), length: Some(20.0) }, &GenOptions::default())?;
//! out.package.write_zip("m6x20.cuvpkg")?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod families;
pub mod geometry;
pub mod png;
pub mod svg;
pub mod table;

#[cfg(feature = "package")]
use std::collections::BTreeMap;

#[cfg(feature = "package")]
use cuvpkg::license::Redistribution;
#[cfg(feature = "package")]
use cuvpkg::manifest::{ParamType, ParamValue, Parameter, Source};
#[cfg(feature = "package")]
use cuvpkg::{Kind, Manifest, Package, PackageId};
#[cfg(feature = "package")]
use kernel_step::{BrepKind, ExportOptions, ExportSolid, ExportStats, Schema, write_step};

pub use families::{Expected, Family, FamilyId, LengthKind, Part, Request};

/// Name of the generator, written in every package.
pub const GENERATOR: &str = "cuvier-gen";
/// Version of the generator (the crate version). Any change of a table value or of the
/// geometry must bump it, since package versions derive from it.
pub const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default licence of generated packages: CC0-1.0 for generated standard-part data
/// (ADR-0004). The licence of the `cuvier-content` repository itself is still to be
/// decided (CC0-1.0 vs CC-BY-4.0).
pub const DEFAULT_LICENSE: &str = "CC0-1.0";

/// Errors of the generators.
#[derive(Debug, thiserror::Error)]
pub enum GenError {
    /// Unknown family id.
    #[error("unknown family `{0}` (see `cuvier gen list`)")]
    UnknownFamily(String),
    /// Unknown size in a family.
    #[error("unknown size `{size}` for family `{family}` (available: {available})")]
    UnknownSize {
        /// Family id.
        family: String,
        /// Requested size.
        size: String,
        /// Sizes of the table.
        available: String,
    },
    /// Invalid request (length missing or out of range…).
    #[error("{0}")]
    Request(String),
    /// Invalid embedded table.
    #[error("invalid table: {0}")]
    Table(String),
    /// Geometry construction failed.
    #[error("geometry: {0}")]
    Geometry(String),
    /// Kernel error.
    #[error("kernel: {0}")]
    Kernel(#[from] kernel_api::KernelError),
    /// STEP export error.
    #[cfg(feature = "package")]
    #[error("STEP export: {0}")]
    Step(#[from] kernel_step::StepError),
    /// Package error.
    #[cfg(feature = "package")]
    #[error("package: {0}")]
    Package(#[from] cuvpkg::Error),
}

/// Formats a millimetre value compactly (`20`, `1.25`), at most 3 decimals.
pub fn num_mm(v: f64) -> String {
    svg::num(v)
}

/// Generation options.
#[derive(Debug, Clone, PartialEq)]
pub struct GenOptions {
    /// Server (authority) part of the package ids.
    pub server: String,
    /// SPDX licence of the generated packages.
    pub license: String,
    /// Authors written in `[provenance]`.
    pub authors: Vec<String>,
    /// Chordal tolerance of the tessellated curved faces (mm).
    pub chordal_tolerance: f64,
    /// `provenance.ai_assisted`: the tables were compiled with AI assistance and have not
    /// yet been reviewed by a human (see `PROVENANCE.md`); forces a human review before
    /// publication on servers. `false` by default since the human review of the tables
    /// (2026-11-26, tables in revision 2).
    pub ai_assisted: bool,
}

impl Default for GenOptions {
    fn default() -> Self {
        Self {
            server: "gustave-cad.org".into(),
            license: DEFAULT_LICENSE.into(),
            authors: vec!["Gustave contributors".into()],
            chordal_tolerance: geometry::DEFAULT_CHORDAL_TOLERANCE,
            // Tables relues par un humain le 2026-11-26 (PROVENANCE.md).
            ai_assisted: false,
        }
    }
}

/// A generated package.
#[cfg(feature = "package")]
#[derive(Debug, Clone)]
pub struct Generated {
    /// The package (manifest with `[files]` hashes, unsigned).
    pub package: Package,
    /// The generated part (solid, expectations).
    pub part: Part,
    /// STEP export statistics.
    pub step: ExportStats,
}

#[cfg(feature = "package")]
impl Generated {
    /// Conventional archive file name (`iso4762-m6x20.cuvpkg`).
    pub fn file_name(&self) -> String {
        format!(
            "{}-{}.{}",
            self.part.family,
            self.part.name,
            cuvpkg::ARCHIVE_EXTENSION
        )
    }
}

/// Generates the package of one request.
#[cfg(feature = "package")]
pub fn generate(
    family: &Family,
    request: &Request,
    opts: &GenOptions,
) -> Result<Generated, GenError> {
    if !(opts.chordal_tolerance.is_finite() && (0.001..=1.0).contains(&opts.chordal_tolerance)) {
        return Err(GenError::Request(
            "chordal tolerance must lie in [0.001, 1] mm".into(),
        ));
    }
    let k = geometry::kernel(opts.chordal_tolerance);
    let part = family.build(request, &k)?;
    let info = &family.table().table;

    // STEP (AP242, planar advanced B-rep), fixed time stamp for determinism.
    let product = format!("{} {}", part.family, part.designation);
    let step_opts = ExportOptions {
        schema: Schema::Ap242,
        brep: BrepKind::Advanced,
        merge_faces: true,
        file_name: "model.step".into(),
        product_name: product.clone(),
        author: String::new(),
        organization: "Gustave".into(),
        originating_system: format!("{GENERATOR} {GENERATOR_VERSION}"),
        time_stamp: Some(format!("{}T00:00:00", info.compiled)),
        ..ExportOptions::default()
    };
    let (step_text, step_stats) = write_step(
        &[ExportSolid {
            name: &product,
            mesh: part.solid.mesh(),
            colour: Some([0.62, 0.64, 0.67]),
        }],
        &step_opts,
    )?;

    let id = PackageId::parse(&format!(
        "{}/std/{}/{}",
        opts.server, part.family, part.name
    ))?;
    let version = semver::Version::parse(GENERATOR_VERSION)
        .map_err(|e| GenError::Request(format!("generator version: {e}")))?;
    let mut m = Manifest::new(id, version, Kind::Part);
    m.package.name = BTreeMap::from([
        ("fr".to_owned(), part.name_fr.clone()),
        ("en".to_owned(), part.name_en.clone()),
    ]);
    let sources: Vec<&table::TableSource> = part
        .row
        .source
        .iter()
        .filter_map(|s| family.table().source(s))
        .collect();
    let urls: Vec<&str> = sources.iter().map(|s| s.url.as_str()).collect();
    m.package.description = BTreeMap::from([
        (
            "fr".to_owned(),
            format!(
                "Modèle simplifié (filetage, chanfreins et arrondis non modélisés) généré par {GENERATOR} {GENERATOR_VERSION} à partir de la table `{}` rév. {} constituée par les contributeurs Gustave ; sources : {}. Détails : family/generator.toml.",
                info.id,
                info.revision,
                urls.join(", ")
            ),
        ),
        (
            "en".to_owned(),
            format!(
                "Simplified model (threads, chamfers and fillets not modelled) generated by {GENERATOR} {GENERATOR_VERSION} from table `{}` rev. {} compiled by the Gustave contributors; sources: {}. Details: family/generator.toml.",
                info.id,
                info.revision,
                urls.join(", ")
            ),
        ),
    ]);
    m.package.classification = part.classification.clone();
    m.package.tags = part.tags.clone();
    m.license.spdx = opts.license.clone();
    if let Err(e) = m.license_expr() {
        return Err(GenError::Request(format!(
            "licence `{}`: {e}",
            opts.license
        )));
    }
    m.license.redistributable = m.derived_redistribution() == Redistribution::Allowed;
    if m.license_expr().is_ok_and(|e| e.requires_attribution()) {
        m.license.attribution =
            "Gustave contributors (cuvier-gen); dimension sources in family/generator.toml".into();
    }
    m.provenance.source = Source::Generated;
    m.provenance.authors = opts.authors.clone();
    m.provenance.created = info.compiled.clone();
    m.provenance.upstream_url = urls.first().map(|s| (*s).to_owned()).unwrap_or_default();
    m.provenance.ai_assisted = opts.ai_assisted;
    for p in &part.parameters {
        let ty = if p.value.ends_with(" mm") || p.value.starts_with('M') {
            ParamType::Length
        } else {
            ParamType::Enum
        };
        let value = ParamValue::Text(p.value.clone());
        m.parameters.insert(
            p.name.to_owned(),
            Parameter {
                ty,
                values: vec![value.clone()],
                range: None,
                default: Some(value),
                description: p.description.to_owned(),
            },
        );
    }

    let mut package = Package::new(m)?;
    package.insert_file("geometry/model.step", step_text.into_bytes())?;
    package.insert_file("drawings/preview.svg", part.drawing.to_svg().into_bytes())?;
    package.insert_file("thumbnails/preview.png", png::thumbnail(&part.drawing))?;
    package.insert_file(
        "family/generator.toml",
        generator_record(family, &part, opts)?.into_bytes(),
    )?;
    package.update_file_hashes()?;
    Ok(Generated {
        package,
        part,
        step: step_stats,
    })
}

/// `family/generator.toml`: generator, version, table, request, values and sources.
#[cfg(feature = "package")]
fn generator_record(family: &Family, part: &Part, opts: &GenOptions) -> Result<String, GenError> {
    use toml::Value;
    let info = &family.table().table;
    let mut root = toml::map::Map::new();
    let s = |v: &str| Value::String(v.to_owned());
    root.insert("generator".into(), s(GENERATOR));
    root.insert("version".into(), s(GENERATOR_VERSION));
    root.insert("family".into(), s(part.family.as_str()));
    root.insert("family_title".into(), s(part.family.title_en()));
    root.insert("table".into(), s(&format!("{}.toml", info.id)));
    root.insert(
        "table_revision".into(),
        Value::Integer(i64::from(info.revision)),
    );
    root.insert("table_compiled".into(), s(&info.compiled));
    root.insert("size".into(), s(&part.request.size));
    if let Some(l) = part.request.length {
        root.insert("length_mm".into(), Value::Float(l));
    }
    root.insert(
        "kernel".into(),
        s("gustave-kernel/kernel-mesh (polyhedral)"),
    );
    root.insert(
        "chordal_tolerance_mm".into(),
        Value::Float(opts.chordal_tolerance),
    );
    root.insert(
        "simplifications".into(),
        s("threads not modelled (nominal diameter), no chamfers, fillets, washer faces or socket cone; sharp-cornered hexagons of nominal width across flats; bearing = solid envelope; rail unslotted, no bend radii"),
    );
    root.insert(
        "licence_note".into(),
        s("Package licence set per ADR-0004 (generated standard-part data: CC0-1.0) unless overridden; the licence of the cuvier-content repository is still to be decided (CC0-1.0 vs CC-BY-4.0)."),
    );
    root.insert("table_notes".into(), s(&info.notes));
    let mut values = toml::map::Map::new();
    for (k, v) in &part.row.values {
        values.insert(k.clone(), Value::Float(*v));
    }
    root.insert("values_mm".into(), Value::Table(values));
    if !part.row.note.is_empty() {
        root.insert("row_note".into(), s(&part.row.note));
    }
    let sources: Vec<Value> = part
        .row
        .source
        .iter()
        .filter_map(|id| family.table().source(id))
        .map(|src| {
            let mut t = toml::map::Map::new();
            t.insert("id".into(), s(&src.id));
            t.insert("title".into(), s(&src.title));
            t.insert("url".into(), s(&src.url));
            t.insert("accessed".into(), s(&src.accessed));
            t.insert(
                "columns".into(),
                Value::Array(src.columns.iter().map(|c| s(c)).collect()),
            );
            Value::Table(t)
        })
        .collect();
    root.insert("sources".into(), Value::Array(sources));
    toml::to_string(&Value::Table(root)).map_err(|e| GenError::Table(e.to_string()))
}

/// Loads a family by its short id.
pub fn family(id: &str) -> Result<Family, GenError> {
    let fid = FamilyId::parse(id).ok_or_else(|| GenError::UnknownFamily(id.to_owned()))?;
    Family::load(fid)
}
