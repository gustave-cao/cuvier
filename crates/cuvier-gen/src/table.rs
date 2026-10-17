//! Sourced dimension tables (`data/*.toml`) and their integrity rules.
//!
//! Conception (français) : chaque table est un fichier TOML embarqué dans le binaire
//! (`include_str!`), constitué par nos soins à partir de sources publiques consultées
//! ponctuellement (doc 05 §3, doc 06 §7). Une table déclare ses sources (`[[sources]]`,
//! URL citable obligatoire) et chaque ligne nomme les sources qui la confirment
//! (`source = [...]`). Les contrôles d'intégrité (colonnes requises, valeurs positives,
//! tailles uniques et croissantes, sources déclarées) sont exécutés par les tests et par
//! [`Table::problems`] avant toute génération.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::GenError;

/// Embedded table of the `iso4762` family.
pub const ISO4762: &str = include_str!("../data/iso4762.toml");
/// Embedded table of the `iso4017` family.
pub const ISO4017: &str = include_str!("../data/iso4017.toml");
/// Embedded table of the `iso4032` family.
pub const ISO4032: &str = include_str!("../data/iso4032.toml");
/// Embedded table of the `iso7089` family.
pub const ISO7089: &str = include_str!("../data/iso7089.toml");
/// Embedded table of the `en60715` family.
pub const EN60715: &str = include_str!("../data/en60715.toml");
/// Embedded table of the `bearing6000` family.
pub const BEARING6000: &str = include_str!("../data/bearing6000.toml");
/// Embedded length rules (nominal length series, catalogue ranges).
pub const LENGTHS: &str = include_str!("../data/lengths.toml");

/// Every embedded table, as `(file name, text)`.
pub const ALL_TABLES: [(&str, &str); 6] = [
    ("iso4762.toml", ISO4762),
    ("iso4017.toml", ISO4017),
    ("iso4032.toml", ISO4032),
    ("iso7089.toml", ISO7089),
    ("en60715.toml", EN60715),
    ("bearing6000.toml", BEARING6000),
];

/// `[table]` header of a dimension table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableInfo {
    /// Table id (equal to the family id).
    pub id: String,
    /// Human title (French).
    pub title: String,
    /// Unit of every value (`mm`).
    pub unit: String,
    /// Revision, bumped whenever a value changes.
    pub revision: u32,
    /// Compilation date (`YYYY-MM-DD`); also used as the fixed creation date of the
    /// generated packages (determinism).
    pub compiled: String,
    /// Name of the key field of the rows (`size`).
    pub key: String,
    /// Required numeric columns, the first one being the monotonic size column.
    pub columns: Vec<String>,
    /// Free notes (definitions of the columns, simplifications).
    #[serde(default)]
    pub notes: String,
}

/// A public source of a table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableSource {
    /// Short id referenced by the rows.
    pub id: String,
    /// Description of the document.
    pub title: String,
    /// Citable URL.
    pub url: String,
    /// Date of consultation (`YYYY-MM-DD`).
    pub accessed: String,
    /// Columns this source was used to establish or cross-check.
    pub columns: Vec<String>,
}

/// One row (one size) of a table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Row {
    /// Size designation (`M6`, `6204`, `TH35-7.5`).
    pub size: String,
    /// Ids of the sources confirming this row.
    pub source: Vec<String>,
    /// Remarks (discrepancies between sources…).
    #[serde(default)]
    pub note: String,
    /// Numeric values by column.
    #[serde(flatten)]
    pub values: BTreeMap<String, f64>,
}

impl Row {
    /// Value of `column` (error if missing).
    pub fn get(&self, column: &str) -> Result<f64, GenError> {
        self.values
            .get(column)
            .copied()
            .ok_or_else(|| GenError::Table(format!("row `{}` has no column `{column}`", self.size)))
    }
}

/// A sourced dimension table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// Header.
    pub table: TableInfo,
    /// Sources.
    pub sources: Vec<TableSource>,
    /// Rows, by increasing size.
    pub rows: Vec<Row>,
}

impl Table {
    /// Parses a table and checks its integrity.
    pub fn parse(text: &str) -> Result<Self, GenError> {
        let t: Table = toml::from_str(text).map_err(|e| GenError::Table(e.to_string()))?;
        let problems = t.problems();
        if problems.is_empty() {
            Ok(t)
        } else {
            Err(GenError::Table(format!(
                "table `{}`: {}",
                t.table.id,
                problems.join("; ")
            )))
        }
    }

    /// Integrity problems (empty when the table is usable).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let info = &self.table;
        if info.unit != "mm" {
            out.push(format!("unit must be `mm`, found `{}`", info.unit));
        }
        if info.key != "size" {
            out.push(format!("key must be `size`, found `{}`", info.key));
        }
        if !is_date(&info.compiled) {
            out.push(format!(
                "`compiled` is not a YYYY-MM-DD date: `{}`",
                info.compiled
            ));
        }
        if info.columns.is_empty() {
            out.push("no columns declared".to_owned());
        }
        if self.sources.is_empty() {
            out.push("no sources declared".to_owned());
        }
        let mut source_ids = BTreeSet::new();
        for s in &self.sources {
            if !source_ids.insert(s.id.as_str()) {
                out.push(format!("duplicate source id `{}`", s.id));
            }
            if !s.url.starts_with("https://") {
                out.push(format!("source `{}`: URL must be https", s.id));
            }
            if s.title.trim().is_empty() {
                out.push(format!("source `{}`: empty title", s.id));
            }
            if !is_date(&s.accessed) {
                out.push(format!("source `{}`: `accessed` is not a date", s.id));
            }
            for c in &s.columns {
                if !info.columns.contains(c) {
                    out.push(format!("source `{}`: unknown column `{c}`", s.id));
                }
            }
        }
        if self.rows.is_empty() {
            out.push("no rows".to_owned());
        }
        let mut sizes = BTreeSet::new();
        let mut previous: Option<(String, f64)> = None;
        for row in &self.rows {
            if !sizes.insert(row.size.as_str()) {
                out.push(format!("duplicate size `{}`", row.size));
            }
            if row.source.is_empty() {
                out.push(format!("row `{}`: no source", row.size));
            }
            for s in &row.source {
                if !source_ids.contains(s.as_str()) {
                    out.push(format!("row `{}`: undeclared source `{s}`", row.size));
                }
            }
            for c in &info.columns {
                match row.values.get(c) {
                    None => out.push(format!("row `{}`: missing column `{c}`", row.size)),
                    Some(v) if !(v.is_finite() && *v > 0.0) => {
                        out.push(format!("row `{}`: `{c}` must be positive", row.size));
                    }
                    Some(_) => {}
                }
            }
            for c in row.values.keys() {
                if !info.columns.contains(c) {
                    out.push(format!("row `{}`: undeclared column `{c}`", row.size));
                }
            }
            if let Some(first) = info.columns.first() {
                if let Some(&v) = row.values.get(first) {
                    if let Some((prev_size, prev)) = &previous {
                        if v <= *prev {
                            out.push(format!(
                                "sizes not strictly increasing: `{}` ({first} = {v}) after `{prev_size}` ({prev})",
                                row.size
                            ));
                        }
                    }
                    previous = Some((row.size.clone(), v));
                }
            }
        }
        out
    }

    /// The row of `size` (case-insensitive).
    pub fn row(&self, size: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.size.eq_ignore_ascii_case(size))
    }

    /// Size designations, in table order.
    pub fn sizes(&self) -> Vec<&str> {
        self.rows.iter().map(|r| r.size.as_str()).collect()
    }

    /// The declared source `id`.
    pub fn source(&self, id: &str) -> Option<&TableSource> {
        self.sources.iter().find(|s| s.id == id)
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Length rules of the screw families (`[screws]` of `data/lengths.toml`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrewLengths {
    /// Nominal length series (mm), increasing.
    pub series: Vec<f64>,
    /// Catalogue (`--all`): lengths of the series with `l ≥ factor × d`.
    pub catalogue_min_factor: f64,
    /// Catalogue (`--all`): lengths of the series with `l ≤ factor × d`.
    pub catalogue_max_factor: f64,
    /// Custom lengths must satisfy `l ≥ factor × d`.
    pub custom_min_factor: f64,
    /// Custom lengths must satisfy `l ≤ factor × d`.
    pub custom_max_factor: f64,
    /// Source ids.
    pub source: Vec<String>,
}

/// Length rules of the DIN rail (`[rail]` of `data/lengths.toml`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RailLengths {
    /// Catalogue lengths (mm) for `--all`.
    pub catalogue: Vec<f64>,
    /// Smallest custom length (mm).
    pub custom_min: f64,
    /// Largest custom length (mm).
    pub custom_max: f64,
    /// Source ids.
    pub source: Vec<String>,
}

/// `data/lengths.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LengthRules {
    /// Header (columns unused).
    pub table: TableInfo,
    /// Sources.
    pub sources: Vec<TableSource>,
    /// Screw lengths.
    pub screws: ScrewLengths,
    /// Rail lengths.
    pub rail: RailLengths,
}

impl LengthRules {
    /// Parses and checks the rules.
    pub fn parse(text: &str) -> Result<Self, GenError> {
        let r: LengthRules = toml::from_str(text).map_err(|e| GenError::Table(e.to_string()))?;
        let problems = r.problems();
        if problems.is_empty() {
            Ok(r)
        } else {
            Err(GenError::Table(format!("lengths: {}", problems.join("; "))))
        }
    }

    /// Integrity problems.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let increasing = |v: &[f64]| {
            !v.is_empty()
                && v.iter().all(|x| x.is_finite() && *x > 0.0)
                && v.windows(2).all(|w| w[0] < w[1])
        };
        if !increasing(&self.screws.series) {
            out.push("screw series must be positive and strictly increasing".to_owned());
        }
        if !increasing(&self.rail.catalogue) {
            out.push("rail catalogue must be positive and strictly increasing".to_owned());
        }
        let s = &self.screws;
        if !(0.0 < s.custom_min_factor
            && s.custom_min_factor <= s.catalogue_min_factor
            && s.catalogue_min_factor < s.catalogue_max_factor
            && s.catalogue_max_factor <= s.custom_max_factor)
        {
            out.push("screw factors must satisfy 0 < custom_min ≤ catalogue_min < catalogue_max ≤ custom_max".to_owned());
        }
        let r = &self.rail;
        if !(0.0 < r.custom_min
            && r.custom_min < r.custom_max
            && r.catalogue
                .iter()
                .all(|l| (r.custom_min..=r.custom_max).contains(l)))
        {
            out.push("rail catalogue must lie within the custom range".to_owned());
        }
        let ids: BTreeSet<&str> = self.sources.iter().map(|s| s.id.as_str()).collect();
        for id in s.source.iter().chain(&r.source) {
            if !ids.contains(id.as_str()) {
                out.push(format!("undeclared source `{id}`"));
            }
        }
        for src in &self.sources {
            if !src.url.starts_with("https://") {
                out.push(format!("source `{}`: URL must be https", src.id));
            }
        }
        out
    }
}
