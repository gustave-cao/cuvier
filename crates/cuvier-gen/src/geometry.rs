//! Solid construction helpers on top of the polyhedral kernel (`kernel-mesh`).
//!
//! Conception (français) : toutes les pièces sont construites avec les opérations
//! publiques du noyau (profils plans, extrusion, révolution, booléens). Conventions :
//! millimètres, axe de la pièce = Z, face d'appui de la tête (ou face inférieure) en
//! `z = 0`, tige vers les `z` négatifs. Les profils hexagonaux ont deux sommets sur l'axe X
//! (surplats parallèles à X). Les booléens sont construits avec un recouvrement franc
//! (pas de faces coplanaires entre opérandes) pour rester robustes.

use kernel_api::gustave_geom::{Circle2, Curve2};
use kernel_api::gustave_math::{Point2, Point3, Tolerance, Transform3, Vec3};
use kernel_api::{
    Axis, BooleanKind, ExtrudeParams, Kernel, Profile, RevolveParams, polygon_curves,
};
use kernel_mesh::{MeshKernel, MeshKernelOptions, MeshSolid};

use crate::GenError;

/// Default chordal tolerance of the generated meshes (mm).
pub const DEFAULT_CHORDAL_TOLERANCE: f64 = 0.02;

/// Builds the kernel used by the generators.
pub fn kernel(chordal_tolerance: f64) -> MeshKernel {
    MeshKernel::with_options(MeshKernelOptions {
        chordal_tolerance,
        ..MeshKernelOptions::default()
    })
}

/// Vertices of a regular hexagon of width across flats `s`, centred at the origin, with
/// two corners on the X axis (counter-clockwise).
pub fn hexagon(s: f64) -> Vec<Point2> {
    let r = s / 3f64.sqrt();
    (0..6)
        .map(|i| {
            let a = std::f64::consts::FRAC_PI_3 * f64::from(i);
            Point2::new(r * a.cos(), r * a.sin())
        })
        .collect()
}

/// Area of a regular hexagon of width across flats `s`.
pub fn hexagon_area(s: f64) -> f64 {
    3f64.sqrt() / 2.0 * s * s
}

fn circle(r: f64) -> Vec<Curve2> {
    vec![Curve2::Circle(Circle2 {
        center: Point2::new(0.0, 0.0),
        radius: r,
    })]
}

fn frame_z(z: f64) -> Transform3 {
    Transform3::translation(Vec3::new(0.0, 0.0, z))
}

/// Prism along +Z from `z0` to `z0 + h`, whose section is the polygon `outer` with
/// optional circular hole of radius `hole` (centred on the axis).
pub fn prism_z(
    k: &MeshKernel,
    outer: &[Point2],
    hole: Option<f64>,
    z0: f64,
    h: f64,
    feature: &str,
) -> Result<MeshSolid, GenError> {
    let holes = hole.map(circle).into_iter().collect();
    let p = Profile::from_chains(
        frame_z(z0),
        polygon_curves(outer),
        holes,
        &Tolerance::default(),
    )?;
    Ok(k.extrude(&p, &ExtrudeParams::new(feature, h))?.shape)
}

/// Tube (or disc when `inner` is `None`) along +Z from `z0` to `z0 + h`.
pub fn tube_z(
    k: &MeshKernel,
    outer: f64,
    inner: Option<f64>,
    z0: f64,
    h: f64,
    feature: &str,
) -> Result<MeshSolid, GenError> {
    let holes = inner.map(circle).into_iter().collect();
    let p = Profile::from_chains(frame_z(z0), circle(outer), holes, &Tolerance::default())?;
    Ok(k.extrude(&p, &ExtrudeParams::new(feature, h))?.shape)
}

/// Full revolution about Z of a half-section given as `(radius, z)` points (closed
/// polygon, on one side of the axis).
pub fn revolve_z(
    k: &MeshKernel,
    half_section: &[(f64, f64)],
    feature: &str,
) -> Result<MeshSolid, GenError> {
    let frame = Transform3::from_frame(Point3::ORIGIN, Vec3::X, Vec3::Z)
        .ok_or_else(|| GenError::Geometry("invalid XZ frame".into()))?;
    let pts: Vec<Point2> = half_section
        .iter()
        .map(|&(r, z)| Point2::new(r, z))
        .collect();
    let p = Profile::from_chains(
        frame,
        polygon_curves(&pts),
        Vec::new(),
        &Tolerance::default(),
    )?;
    let params = RevolveParams {
        feature: feature.to_owned(),
        axis: Axis::new(Point3::ORIGIN, Vec3::Z),
        angle: std::f64::consts::TAU,
    };
    Ok(k.revolve(&p, &params)?.shape)
}

/// Prism along +X of length `l`, whose section is the polygon `section` given in the
/// world `(y, z)` plane.
pub fn prism_x(
    k: &MeshKernel,
    section: &[(f64, f64)],
    l: f64,
    feature: &str,
) -> Result<MeshSolid, GenError> {
    let frame = Transform3::from_frame(Point3::ORIGIN, Vec3::Y, Vec3::Z)
        .ok_or_else(|| GenError::Geometry("invalid YZ frame".into()))?;
    let pts: Vec<Point2> = section.iter().map(|&(y, z)| Point2::new(y, z)).collect();
    let p = Profile::from_chains(
        frame,
        polygon_curves(&pts),
        Vec::new(),
        &Tolerance::default(),
    )?;
    Ok(k.extrude(&p, &ExtrudeParams::new(feature, l))?.shape)
}

/// Boolean combination.
pub fn boolean(
    k: &MeshKernel,
    a: &MeshSolid,
    b: &MeshSolid,
    kind: BooleanKind,
    feature: &str,
) -> Result<MeshSolid, GenError> {
    Ok(k.boolean(a, b, kind, feature)?.shape)
}

/// Shoelace area of a closed polygon given as `(x, y)` pairs.
pub fn polygon_area(points: &[(f64, f64)]) -> f64 {
    let n = points.len();
    let twice: f64 = (0..n)
        .map(|i| {
            let (x0, y0) = points[i];
            let (x1, y1) = points[(i + 1) % n];
            x0 * y1 - x1 * y0
        })
        .sum();
    0.5 * twice.abs()
}
