//! Minimal deterministic SVG preview (`drawings/preview.svg`).
//!
//! Conception (français) : un aperçu 2D très simple (silhouette, coupe ou vue de dessus)
//! tracé à partir des mêmes cotes que le solide ; nombres formatés à 3 décimales pour que
//! le fichier soit identique octet pour octet d'une génération à l'autre.

use std::fmt::Write as _;

/// A 2D shape of a preview, in millimetres (Y up).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Closed polygon.
    Polygon(Vec<(f64, f64)>),
    /// Circle.
    Circle {
        /// Centre X.
        cx: f64,
        /// Centre Y.
        cy: f64,
        /// Radius.
        r: f64,
    },
}

/// A titled 2D view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drawing {
    /// Title written in the SVG `<title>` (ASCII recommended).
    pub title: String,
    /// Shapes.
    pub shapes: Vec<Shape>,
}

/// Formats a number with at most 3 decimals, without trailing zeros.
pub fn num(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

impl Drawing {
    fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let mut b: Option<(f64, f64, f64, f64)> = None;
        let mut add = |x: f64, y: f64| {
            b = Some(match b {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        };
        for s in &self.shapes {
            match s {
                Shape::Polygon(p) => p.iter().for_each(|&(x, y)| add(x, y)),
                Shape::Circle { cx, cy, r } => {
                    add(cx - r, cy - r);
                    add(cx + r, cy + r);
                }
            }
        }
        b
    }

    /// Renders the drawing as a standalone SVG document (millimetre user units).
    pub fn to_svg(&self) -> String {
        let (x0, y0, x1, y1) = self.bounds().unwrap_or((0.0, 0.0, 1.0, 1.0));
        let margin = 0.05 * (x1 - x0).max(y1 - y0).max(1.0);
        let (w, h) = (x1 - x0 + 2.0 * margin, y1 - y0 + 2.0 * margin);
        let stroke = 0.004 * w.max(h);
        let mut out = String::new();
        // `write!` into a String cannot fail.
        let _ = writeln!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}mm\" height=\"{}mm\">",
            num(x0 - margin),
            num(-y1 - margin),
            num(w),
            num(h),
            num(w),
            num(h)
        );
        let _ = writeln!(out, "<title>{}</title>", escape(&self.title));
        let _ = writeln!(
            out,
            "<g fill=\"none\" stroke=\"#333\" stroke-width=\"{}\" stroke-linejoin=\"round\">",
            num(stroke)
        );
        for s in &self.shapes {
            match s {
                Shape::Polygon(p) => {
                    let pts: Vec<String> = p
                        .iter()
                        .map(|&(x, y)| format!("{},{}", num(x), num(-y)))
                        .collect();
                    let _ = writeln!(out, "<polygon points=\"{}\"/>", pts.join(" "));
                }
                Shape::Circle { cx, cy, r } => {
                    let _ = writeln!(
                        out,
                        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                        num(*cx),
                        num(-cy),
                        num(*r)
                    );
                }
            }
        }
        out.push_str("</g>\n</svg>\n");
        out
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_compact() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(1.25), "1.25");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(2.0 / 3.0), "0.667");
    }

    #[test]
    fn svg_is_well_formed() {
        let d = Drawing {
            title: "a & b".into(),
            shapes: vec![
                Shape::Polygon(vec![(0.0, 0.0), (10.0, 0.0), (10.0, 5.0)]),
                Shape::Circle {
                    cx: 0.0,
                    cy: 0.0,
                    r: 2.0,
                },
            ],
        };
        let svg = d.to_svg();
        assert!(svg.starts_with("<svg xmlns="));
        assert!(svg.contains("<title>a &amp; b</title>"));
        assert!(svg.contains("<polygon points=\"0,0 10,0 10,-5\"/>"));
        assert!(svg.trim_end().ends_with("</svg>"));
    }
}
