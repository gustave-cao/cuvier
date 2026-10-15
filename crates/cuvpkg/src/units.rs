//! Minimal quantity parser used to validate family parameters.
//!
//! Supports lengths (`mm`, `cm`, `m`, `in`), angles (`deg`, `°`, `rad`), masses (`g`, `kg`)
//! and forces (`N`, `kN`). Metric thread designations such as `M6` are read as lengths
//! (nominal diameter in millimetres). A bare number is dimensionless.
//!
//! Values are normalised to SI units (m, rad, kg, N).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Physical dimension of a quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Dimension {
    /// Length (metre).
    Length,
    /// Plane angle (radian).
    Angle,
    /// Mass (kilogram).
    Mass,
    /// Force (newton).
    Force,
    /// Pure number.
    Dimensionless,
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Length => "length",
            Self::Angle => "angle",
            Self::Mass => "mass",
            Self::Force => "force",
            Self::Dimensionless => "dimensionless",
        })
    }
}

/// A parsed quantity, normalised to SI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantity {
    /// Value in the SI unit of its dimension.
    pub si_value: f64,
    /// Dimension.
    pub dimension: Dimension,
}

/// Error raised by [`parse_quantity`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot parse quantity `{input}`: {reason}")]
pub struct QuantityError {
    /// Offending input.
    pub input: String,
    /// Why it failed.
    pub reason: String,
}

/// Maximum accepted input length.
const MAX_LEN: usize = 64;

/// Parses a quantity such as `"6 mm"`, `"0.25in"`, `"90 deg"`, `"1.5 kg"`, `"M6"` or `"12"`.
pub fn parse_quantity(input: &str) -> Result<Quantity, QuantityError> {
    let err = |reason: &str| QuantityError {
        input: input.to_owned(),
        reason: reason.to_owned(),
    };
    let s = input.trim();
    if s.is_empty() {
        return Err(err("empty"));
    }
    if s.len() > MAX_LEN {
        return Err(err("too long"));
    }
    // Metric thread designation: M6, M2.5.
    if let Some(rest) = s.strip_prefix('M') {
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            let v = parse_number(rest).ok_or_else(|| err("invalid thread designation"))?;
            return Ok(Quantity {
                si_value: v * 1e-3,
                dimension: Dimension::Length,
            });
        }
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(s.len());
    // Avoid treating a trailing exponent marker as part of the number (e.g. "5e" is invalid
    // anyway) — number parsing below rejects such inputs.
    let (num, unit) = s.split_at(split);
    let value = parse_number(num.trim()).ok_or_else(|| err("invalid number"))?;
    let (factor, dimension) = match unit.trim() {
        "" => (1.0, Dimension::Dimensionless),
        "mm" => (1e-3, Dimension::Length),
        "cm" => (1e-2, Dimension::Length),
        "m" => (1.0, Dimension::Length),
        "in" | "\"" => (0.0254, Dimension::Length),
        "deg" | "°" => (std::f64::consts::PI / 180.0, Dimension::Angle),
        "rad" => (1.0, Dimension::Angle),
        "g" => (1e-3, Dimension::Mass),
        "kg" => (1.0, Dimension::Mass),
        "N" => (1.0, Dimension::Force),
        "kN" => (1e3, Dimension::Force),
        _ => return Err(err("unknown unit")),
    };
    Ok(Quantity {
        si_value: value * factor,
        dimension,
    })
}

fn parse_number(s: &str) -> Option<f64> {
    if s.is_empty() || !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn parses_units() {
        let q = parse_quantity("6 mm").expect("ok");
        assert_eq!(q.dimension, Dimension::Length);
        assert!(close(q.si_value, 0.006));
        assert!(close(parse_quantity("1in").expect("ok").si_value, 0.0254));
        assert!(close(parse_quantity("2.5 cm").expect("ok").si_value, 0.025));
        assert_eq!(
            parse_quantity("90 deg").expect("ok").dimension,
            Dimension::Angle
        );
        assert_eq!(
            parse_quantity("90°").expect("ok").dimension,
            Dimension::Angle
        );
        assert!(close(parse_quantity("500 g").expect("ok").si_value, 0.5));
        assert_eq!(
            parse_quantity("2 kN").expect("ok").dimension,
            Dimension::Force
        );
        assert_eq!(
            parse_quantity("12").expect("ok").dimension,
            Dimension::Dimensionless
        );
        let m6 = parse_quantity("M6").expect("ok");
        assert_eq!(m6.dimension, Dimension::Length);
        assert!(close(m6.si_value, 0.006));
        assert!(close(parse_quantity("1e3 mm").expect("ok").si_value, 1.0));
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "",
            "mm",
            "6 furlongs",
            "M",
            "Mx",
            "NaN",
            "inf mm",
            "1..2 mm",
            "e mm",
        ] {
            assert!(parse_quantity(bad).is_err(), "{bad}");
        }
        assert!(parse_quantity(&"9".repeat(100)).is_err());
    }
}
