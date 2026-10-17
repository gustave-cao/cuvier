//! The parametric families and their simplified geometry.
//!
//! Conception (français) — simplifications communes, documentées dans chaque paquet :
//! - **filetage non modélisé** : la tige est un cylindre de diamètre nominal `d`, le
//!   taraudage d'un écrou un alésage lisse de diamètre `d` ;
//! - pas de chanfreins, d'arrondis sous tête, de collerette ni de cône au fond des six pans
//!   creux ; arêtes vives ; hexagones parfaits de surplat nominal `s` (le diamètre sur
//!   angles vaut donc `s / cos 30°`, un peu plus que le `e` mini des normes, qui tient compte
//!   des chanfreins) ;
//! - cotes « max » pour les enveloppes (tête, hauteur d'écrou) et nominales sinon, voir
//!   les notes de chaque table ;
//! - roulement : enveloppe pleine (anneau d × D × B), sans bagues, billes ni flasques ;
//! - rail : profil chapeau non perforé, sans rayons de pliage.

use kernel_api::BooleanKind;
use kernel_mesh::{MeshKernel, MeshSolid};

use crate::geometry::{
    boolean, hexagon, hexagon_area, polygon_area, prism_x, prism_z, revolve_z, tube_z,
};
use crate::svg::{Drawing, Shape};
use crate::table::{self, LengthRules, Row, Table};
use crate::{GenError, num_mm};

use std::f64::consts::PI;

/// Identifier of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FamilyId {
    /// Socket head cap screw, ISO 4762 / DIN 912 style.
    Iso4762,
    /// Hexagon head screw, ISO 4017 style.
    Iso4017,
    /// Hexagon nut, ISO 4032 style.
    Iso4032,
    /// Plain washer, ISO 7089 style.
    Iso7089,
    /// 35 × 7.5 top-hat rail, EN 60715 style.
    En60715,
    /// Deep groove ball bearing envelope, 60 series.
    Bearing6000,
}

/// How a family is sized along its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthKind {
    /// No length parameter.
    None,
    /// Screw length under head (series + factors of `d`).
    Screw,
    /// Rail length.
    Rail,
}

impl FamilyId {
    /// Every family.
    pub const ALL: [FamilyId; 6] = [
        FamilyId::Iso4762,
        FamilyId::Iso4017,
        FamilyId::Iso4032,
        FamilyId::Iso7089,
        FamilyId::En60715,
        FamilyId::Bearing6000,
    ];

    /// Short id used on the command line and in package ids.
    pub fn as_str(self) -> &'static str {
        match self {
            FamilyId::Iso4762 => "iso4762",
            FamilyId::Iso4017 => "iso4017",
            FamilyId::Iso4032 => "iso4032",
            FamilyId::Iso7089 => "iso7089",
            FamilyId::En60715 => "en60715",
            FamilyId::Bearing6000 => "bearing6000",
        }
    }

    /// Parses a short id (case-insensitive; `din912` is accepted for `iso4762`).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        if s == "din912" {
            return Some(FamilyId::Iso4762);
        }
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }

    /// Embedded table text.
    pub fn table_text(self) -> &'static str {
        match self {
            FamilyId::Iso4762 => table::ISO4762,
            FamilyId::Iso4017 => table::ISO4017,
            FamilyId::Iso4032 => table::ISO4032,
            FamilyId::Iso7089 => table::ISO7089,
            FamilyId::En60715 => table::EN60715,
            FamilyId::Bearing6000 => table::BEARING6000,
        }
    }

    /// Length parameter kind.
    pub fn length_kind(self) -> LengthKind {
        match self {
            FamilyId::Iso4762 | FamilyId::Iso4017 => LengthKind::Screw,
            FamilyId::En60715 => LengthKind::Rail,
            _ => LengthKind::None,
        }
    }

    /// English description of the family.
    pub fn title_en(self) -> &'static str {
        match self {
            FamilyId::Iso4762 => "Socket head cap screw, ISO 4762 / DIN 912 style",
            FamilyId::Iso4017 => "Hexagon head screw (fully threaded), ISO 4017 style",
            FamilyId::Iso4032 => "Hexagon nut (style 1), ISO 4032 style",
            FamilyId::Iso7089 => "Plain washer (normal series), ISO 7089 style",
            FamilyId::En60715 => "Top-hat rail 35 x 7.5, EN 60715 style (unslotted)",
            FamilyId::Bearing6000 => "Deep groove ball bearing envelope, 60 series",
        }
    }
}

impl std::fmt::Display for FamilyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What to generate: a size and, for families with a length, a length in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Size designation (`M6`, `6204`, `TH35-7.5`).
    pub size: String,
    /// Length (mm) for screws and rails.
    pub length: Option<f64>,
}

/// A parameter value written to `[parameters]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamSpec {
    /// Parameter name.
    pub name: &'static str,
    /// Value text (`"M6"`, `"20 mm"`).
    pub value: String,
    /// Description.
    pub description: &'static str,
}

/// Analytic expectations of the exact (non-tessellated) geometry, used by tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Expected {
    /// Exact volume (mm³).
    pub volume: f64,
    /// Bounding box minimum.
    pub min: [f64; 3],
    /// Bounding box maximum.
    pub max: [f64; 3],
}

/// A generated part, before packaging.
#[derive(Debug, Clone)]
pub struct Part {
    /// Family.
    pub family: FamilyId,
    /// Request after normalisation (canonical size spelling).
    pub request: Request,
    /// Package name segment (`m6x20`).
    pub name: String,
    /// ASCII designation (`M6x20`).
    pub designation: String,
    /// French display name.
    pub name_fr: String,
    /// English display name.
    pub name_en: String,
    /// Taxonomy paths.
    pub classification: Vec<String>,
    /// Search tags.
    pub tags: Vec<String>,
    /// Parameters.
    pub parameters: Vec<ParamSpec>,
    /// The solid.
    pub solid: MeshSolid,
    /// Analytic expectations.
    pub expected: Expected,
    /// Preview drawing.
    pub drawing: Drawing,
    /// Table row used.
    pub row: Row,
}

/// A loaded family: its table and length rules.
#[derive(Debug, Clone)]
pub struct Family {
    id: FamilyId,
    table: Table,
    lengths: LengthRules,
}

impl Family {
    /// Loads and checks the embedded table of `id`.
    pub fn load(id: FamilyId) -> Result<Self, GenError> {
        let table = Table::parse(id.table_text())?;
        if table.table.id != id.as_str() {
            return Err(GenError::Table(format!(
                "table id `{}` does not match family `{id}`",
                table.table.id
            )));
        }
        Ok(Self {
            id,
            table,
            lengths: LengthRules::parse(table::LENGTHS)?,
        })
    }

    /// Family id.
    pub fn id(&self) -> FamilyId {
        self.id
    }

    /// The dimension table.
    pub fn table(&self) -> &Table {
        &self.table
    }

    /// The length rules.
    pub fn lengths(&self) -> &LengthRules {
        &self.lengths
    }

    /// Allowed custom length range (mm) for a row, if the family has a length.
    pub fn length_range(&self, row: &Row) -> Result<Option<(f64, f64)>, GenError> {
        Ok(match self.id.length_kind() {
            LengthKind::None => None,
            LengthKind::Screw => {
                let d = row.get("d")?;
                let s = &self.lengths.screws;
                Some((s.custom_min_factor * d, s.custom_max_factor * d))
            }
            LengthKind::Rail => Some((self.lengths.rail.custom_min, self.lengths.rail.custom_max)),
        })
    }

    /// Catalogue lengths (mm) generated by `--all` for a row.
    pub fn catalogue_lengths(&self, row: &Row) -> Result<Vec<f64>, GenError> {
        Ok(match self.id.length_kind() {
            LengthKind::None => Vec::new(),
            LengthKind::Screw => {
                let d = row.get("d")?;
                let s = &self.lengths.screws;
                s.series
                    .iter()
                    .copied()
                    .filter(|l| {
                        *l >= s.catalogue_min_factor * d - 1e-9
                            && *l <= s.catalogue_max_factor * d + 1e-9
                    })
                    .collect()
            }
            LengthKind::Rail => self.lengths.rail.catalogue.clone(),
        })
    }

    /// Every request of the catalogue (all sizes × catalogue lengths).
    pub fn catalogue(&self) -> Result<Vec<Request>, GenError> {
        let mut out = Vec::new();
        for row in &self.table.rows {
            if self.id.length_kind() == LengthKind::None {
                out.push(Request {
                    size: row.size.clone(),
                    length: None,
                });
            } else {
                for l in self.catalogue_lengths(row)? {
                    out.push(Request {
                        size: row.size.clone(),
                        length: Some(l),
                    });
                }
            }
        }
        Ok(out)
    }

    /// Validates a request and returns its row and length.
    pub fn resolve(&self, req: &Request) -> Result<(&Row, Option<f64>), GenError> {
        let row = self
            .table
            .row(&req.size)
            .ok_or_else(|| GenError::UnknownSize {
                family: self.id.to_string(),
                size: req.size.clone(),
                available: self.table.sizes().join(", "),
            })?;
        let range = self.length_range(row)?;
        let length = match (range, req.length) {
            (None, None) => None,
            (None, Some(_)) => {
                return Err(GenError::Request(format!(
                    "family `{}` has no length parameter",
                    self.id
                )));
            }
            (Some(_), None) => {
                return Err(GenError::Request(format!(
                    "family `{}` needs a length (mm)",
                    self.id
                )));
            }
            (Some((lo, hi)), Some(l)) => {
                if !(l.is_finite() && l >= lo - 1e-9 && l <= hi + 1e-9) {
                    return Err(GenError::Request(format!(
                        "length {l} mm out of range for {} {}: [{}, {}] mm",
                        self.id,
                        row.size,
                        num_mm(lo),
                        num_mm(hi)
                    )));
                }
                // Lengths are rounded to 0.01 mm so that names and files stay stable.
                Some((l * 100.0).round() / 100.0)
            }
        };
        Ok((row, length))
    }

    /// Builds the part of a request.
    pub fn build(&self, req: &Request, k: &MeshKernel) -> Result<Part, GenError> {
        let (row, length) = self.resolve(req)?;
        let row = row.clone();
        let request = Request {
            size: row.size.clone(),
            length,
        };
        let l = length.unwrap_or(0.0);
        let size = row.size.clone();
        let lower = size.to_ascii_lowercase();
        let p = |name: &'static str, value: String, description: &'static str| ParamSpec {
            name,
            value,
            description,
        };
        let mm = |v: f64| format!("{} mm", num_mm(v));
        match self.id {
            FamilyId::Iso4762 => {
                let (d, pitch, dk, kh, s, t) = (
                    row.get("d")?,
                    row.get("pitch")?,
                    row.get("dk")?,
                    row.get("k")?,
                    row.get("s")?,
                    row.get("t")?,
                );
                let half = [
                    (0.0, -l),
                    (d / 2.0, -l),
                    (d / 2.0, 0.0),
                    (dk / 2.0, 0.0),
                    (dk / 2.0, kh),
                    (0.0, kh),
                ];
                let body = revolve_z(k, &half, "Body")?;
                let socket = prism_z(k, &hexagon(s), None, kh - t, t + 1.0, "Socket")?;
                let solid = boolean(k, &body, &socket, BooleanKind::Difference, "Socket")?;
                let volume =
                    PI * (d / 2.0).powi(2) * l + PI * (dk / 2.0).powi(2) * kh - hexagon_area(s) * t;
                let designation = format!("{size}x{}", num_mm(l));
                let mut outline: Vec<(f64, f64)> = half.to_vec();
                outline.extend(half[1..half.len() - 1].iter().rev().map(|&(r, z)| (-r, z)));
                Ok(Part {
                    family: self.id,
                    name: format!("{lower}x{}", num_mm(l)),
                    name_fr: format!("Vis CHC {size}x{} (type ISO 4762)", num_mm(l)),
                    name_en: format!(
                        "Socket head cap screw {size}x{} (ISO 4762 style)",
                        num_mm(l)
                    ),
                    classification: vec!["mechanical/fasteners/screws/socket-head".into()],
                    tags: tags(&[
                        "vis",
                        "CHC",
                        "six pans creux",
                        "ISO 4762",
                        "DIN 912",
                        "socket head cap screw",
                        &size,
                    ]),
                    parameters: vec![
                        p(
                            "d",
                            size.clone(),
                            "nominal thread diameter (thread not modelled)",
                        ),
                        p("l", mm(l), "nominal length under head"),
                        p("pitch", mm(pitch), "coarse thread pitch (informative)"),
                        p("dk", mm(dk), "head diameter (max)"),
                        p("k", mm(kh), "head height (max)"),
                        p("s", mm(s), "hexagon socket size (nominal)"),
                        p("t", mm(t), "socket depth (min)"),
                    ],
                    solid,
                    expected: Expected {
                        volume,
                        min: [-dk / 2.0, -dk / 2.0, -l],
                        max: [dk / 2.0, dk / 2.0, kh],
                    },
                    drawing: Drawing {
                        title: format!("ISO 4762 style {designation} - side view (simplified)"),
                        shapes: vec![Shape::Polygon(outline)],
                    },
                    designation,
                    request,
                    row,
                })
            }
            FamilyId::Iso4017 => {
                let (d, pitch, s, kh) = (
                    row.get("d")?,
                    row.get("pitch")?,
                    row.get("s")?,
                    row.get("k")?,
                );
                let head = prism_z(k, &hexagon(s), None, 0.0, kh, "Head")?;
                let shank = tube_z(k, d / 2.0, None, -l, l + kh / 2.0, "Shank")?;
                let solid = boolean(k, &head, &shank, BooleanKind::Union, "Screw")?;
                let volume = hexagon_area(s) * kh + PI * (d / 2.0).powi(2) * l;
                let e = s / 3f64.sqrt();
                let designation = format!("{size}x{}", num_mm(l));
                Ok(Part {
                    family: self.id,
                    name: format!("{lower}x{}", num_mm(l)),
                    name_fr: format!(
                        "Vis H {size}x{} entièrement filetée (type ISO 4017)",
                        num_mm(l)
                    ),
                    name_en: format!("Hexagon head screw {size}x{} (ISO 4017 style)", num_mm(l)),
                    classification: vec!["mechanical/fasteners/screws/hex-head".into()],
                    tags: tags(&[
                        "vis",
                        "tête hexagonale",
                        "ISO 4017",
                        "hexagon head screw",
                        &size,
                    ]),
                    parameters: vec![
                        p(
                            "d",
                            size.clone(),
                            "nominal thread diameter (thread not modelled)",
                        ),
                        p("l", mm(l), "nominal length under head"),
                        p("pitch", mm(pitch), "coarse thread pitch (informative)"),
                        p("s", mm(s), "width across flats (nominal)"),
                        p("k", mm(kh), "head height (nominal)"),
                    ],
                    solid,
                    expected: Expected {
                        volume,
                        min: [-e, -s / 2.0, -l],
                        max: [e, s / 2.0, kh],
                    },
                    drawing: Drawing {
                        title: format!("ISO 4017 style {designation} - side view (simplified)"),
                        shapes: vec![
                            Shape::Polygon(vec![(-e, 0.0), (e, 0.0), (e, kh), (-e, kh)]),
                            Shape::Polygon(vec![
                                (-d / 2.0, -l),
                                (d / 2.0, -l),
                                (d / 2.0, 0.0),
                                (-d / 2.0, 0.0),
                            ]),
                        ],
                    },
                    designation,
                    request,
                    row,
                })
            }
            FamilyId::Iso4032 => {
                let (d, pitch, s, m) = (
                    row.get("d")?,
                    row.get("pitch")?,
                    row.get("s")?,
                    row.get("m")?,
                );
                let solid = prism_z(k, &hexagon(s), Some(d / 2.0), 0.0, m, "Nut")?;
                let volume = (hexagon_area(s) - PI * (d / 2.0).powi(2)) * m;
                let e = s / 3f64.sqrt();
                let hex: Vec<(f64, f64)> = hexagon(s).iter().map(|q| (q.x, q.y)).collect();
                Ok(Part {
                    family: self.id,
                    name: lower.clone(),
                    name_fr: format!("Écrou H {size} (type ISO 4032)"),
                    name_en: format!("Hexagon nut {size} (ISO 4032 style)"),
                    classification: vec!["mechanical/fasteners/nuts/hex".into()],
                    tags: tags(&["écrou", "hexagonal", "ISO 4032", "hexagon nut", &size]),
                    parameters: vec![
                        p(
                            "d",
                            size.clone(),
                            "nominal thread diameter (plain bore of diameter d)",
                        ),
                        p("pitch", mm(pitch), "coarse thread pitch (informative)"),
                        p("s", mm(s), "width across flats (nominal)"),
                        p("m", mm(m), "nut height (max)"),
                    ],
                    solid,
                    expected: Expected {
                        volume,
                        min: [-e, -s / 2.0, 0.0],
                        max: [e, s / 2.0, m],
                    },
                    drawing: Drawing {
                        title: format!("ISO 4032 style {size} - top view (simplified)"),
                        shapes: vec![
                            Shape::Polygon(hex),
                            Shape::Circle {
                                cx: 0.0,
                                cy: 0.0,
                                r: d / 2.0,
                            },
                        ],
                    },
                    designation: size.clone(),
                    request,
                    row,
                })
            }
            FamilyId::Iso7089 => {
                let (d1, d2, h) = (row.get("d1")?, row.get("d2")?, row.get("h")?);
                let solid = tube_z(k, d2 / 2.0, Some(d1 / 2.0), 0.0, h, "Washer")?;
                let volume = PI * ((d2 / 2.0).powi(2) - (d1 / 2.0).powi(2)) * h;
                Ok(Part {
                    family: self.id,
                    name: lower.clone(),
                    name_fr: format!("Rondelle plate {size} série normale (type ISO 7089)"),
                    name_en: format!("Plain washer {size}, normal series (ISO 7089 style)"),
                    classification: vec!["mechanical/fasteners/washers/plain".into()],
                    tags: tags(&["rondelle", "plate", "ISO 7089", "plain washer", &size]),
                    parameters: vec![
                        p("d", size.clone(), "nominal size (screw diameter)"),
                        p("d1", mm(d1), "inside diameter (min)"),
                        p("d2", mm(d2), "outside diameter (max)"),
                        p("h", mm(h), "thickness (nominal)"),
                    ],
                    solid,
                    expected: Expected {
                        volume,
                        min: [-d2 / 2.0, -d2 / 2.0, 0.0],
                        max: [d2 / 2.0, d2 / 2.0, h],
                    },
                    drawing: Drawing {
                        title: format!("ISO 7089 style {size} - top view"),
                        shapes: vec![
                            Shape::Circle {
                                cx: 0.0,
                                cy: 0.0,
                                r: d2 / 2.0,
                            },
                            Shape::Circle {
                                cx: 0.0,
                                cy: 0.0,
                                r: d1 / 2.0,
                            },
                        ],
                    },
                    designation: size.clone(),
                    request,
                    row,
                })
            }
            FamilyId::En60715 => {
                let (w, wh, h, t) = (row.get("w")?, row.get("wh")?, row.get("h")?, row.get("t")?);
                if !(wh < w && 2.0 * t < wh && 2.0 * t < h) {
                    return Err(GenError::Table(format!("inconsistent rail row `{size}`")));
                }
                let section = rail_section(w, wh, h, t);
                let solid = prism_x(k, &section, l, "Rail")?;
                let area = wh * t + 2.0 * t * (h - t) + (w - wh) * t;
                let designation = format!("{size} L{}", num_mm(l));
                Ok(Part {
                    family: self.id,
                    name: format!("{lower}-l{}", num_mm(l)),
                    name_fr: format!(
                        "Rail chapeau {size} non perforé, L = {} mm (type EN 60715)",
                        num_mm(l)
                    ),
                    name_en: format!(
                        "Top-hat rail {size} unslotted, L = {} mm (EN 60715 style)",
                        num_mm(l)
                    ),
                    classification: vec!["electrical/mounting/din-rails".into()],
                    tags: tags(&[
                        "rail DIN",
                        "rail chapeau",
                        "EN 60715",
                        "TH35",
                        "DIN rail",
                        "top hat rail",
                    ]),
                    parameters: vec![
                        p("profile", size.clone(), "profile designation"),
                        p("l", mm(l), "rail length"),
                        p("w", mm(w), "overall width"),
                        p("h", mm(h), "overall height"),
                        p("t", mm(t), "sheet thickness (typical)"),
                    ],
                    solid,
                    expected: Expected {
                        volume: area * l,
                        min: [0.0, -w / 2.0, 0.0],
                        max: [l, w / 2.0, h],
                    },
                    drawing: Drawing {
                        title: format!(
                            "EN 60715 style {size} - cross-section (area {} mm2, polygon {} mm2)",
                            num_mm(area),
                            num_mm(polygon_area(&section))
                        ),
                        shapes: vec![Shape::Polygon(section)],
                    },
                    designation,
                    request,
                    row,
                })
            }
            FamilyId::Bearing6000 => {
                let (d, dd, b) = (row.get("d")?, row.get("D")?, row.get("B")?);
                let solid = tube_z(k, dd / 2.0, Some(d / 2.0), 0.0, b, "Envelope")?;
                let volume = PI * ((dd / 2.0).powi(2) - (d / 2.0).powi(2)) * b;
                Ok(Part {
                    family: self.id,
                    name: lower.clone(),
                    name_fr: format!(
                        "Roulement rigide à billes {size}, enveloppe {}x{}x{}",
                        num_mm(d),
                        num_mm(dd),
                        num_mm(b)
                    ),
                    name_en: format!(
                        "Deep groove ball bearing {size}, envelope {}x{}x{}",
                        num_mm(d),
                        num_mm(dd),
                        num_mm(b)
                    ),
                    classification: vec!["mechanical/bearings/ball/deep-groove".into()],
                    tags: tags(&[
                        "roulement",
                        "billes",
                        "deep groove ball bearing",
                        "série 60",
                        &size,
                    ]),
                    parameters: vec![
                        p("designation", size.clone(), "basic designation"),
                        p("d", mm(d), "bore diameter"),
                        p("D", mm(dd), "outside diameter"),
                        p("B", mm(b), "width"),
                    ],
                    solid,
                    expected: Expected {
                        volume,
                        min: [-dd / 2.0, -dd / 2.0, 0.0],
                        max: [dd / 2.0, dd / 2.0, b],
                    },
                    drawing: Drawing {
                        title: format!("Bearing {size} envelope - top view"),
                        shapes: vec![
                            Shape::Circle {
                                cx: 0.0,
                                cy: 0.0,
                                r: dd / 2.0,
                            },
                            Shape::Circle {
                                cx: 0.0,
                                cy: 0.0,
                                r: d / 2.0,
                            },
                        ],
                    },
                    designation: size.clone(),
                    request,
                    row,
                })
            }
        }
    }
}

/// Cross-section of the top-hat rail in the `(y, z)` plane: crown (bottom, against the
/// mounting plate) at `z ∈ [0, t]`, flanges at `z ∈ [h − t, h]`.
pub fn rail_section(w: f64, wh: f64, h: f64, t: f64) -> Vec<(f64, f64)> {
    let (a, b) = (w / 2.0, wh / 2.0);
    vec![
        (-b, 0.0),
        (b, 0.0),
        (b, h - t),
        (a, h - t),
        (a, h),
        (b - t, h),
        (b - t, t),
        (-(b - t), t),
        (-(b - t), h),
        (-a, h),
        (-a, h - t),
        (-b, h - t),
    ]
}

fn tags(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}
