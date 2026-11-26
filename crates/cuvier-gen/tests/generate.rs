//! Geometry sanity, STEP round trip, package validation + QC, signatures, determinism.

use cuvier_gen::{Family, FamilyId, GenOptions, Generated, Request, generate};
use cuvier_qc::{Pipeline, Policy, QcInput};
use cuvpkg::manifest::{Severity, Tier};
use cuvpkg::{Package, SigningKey, TrustStore};
use kernel_api::Kernel;
use kernel_step::{ImportOptions, read_step};

fn req(size: &str, length: Option<f64>) -> Request {
    Request {
        size: size.into(),
        length,
    }
}

/// A small, representative sample: smallest, medium and largest size of every family.
fn samples() -> Vec<(FamilyId, Request)> {
    vec![
        (FamilyId::Iso4762, req("M3", Some(6.0))),
        (FamilyId::Iso4762, req("M6", Some(20.0))),
        (FamilyId::Iso4762, req("M24", Some(100.0))),
        (FamilyId::Iso4017, req("M3", Some(10.0))),
        (FamilyId::Iso4017, req("M12", Some(40.0))),
        (FamilyId::Iso4017, req("M24", Some(80.0))),
        (FamilyId::Iso4032, req("M3", None)),
        (FamilyId::Iso4032, req("M24", None)),
        (FamilyId::Iso7089, req("M3", None)),
        (FamilyId::Iso7089, req("M24", None)),
        (FamilyId::En60715, req("TH35-7.5", Some(100.0))),
        (FamilyId::En60715, req("th35-7.5", Some(2000.0))),
        (FamilyId::Bearing6000, req("6000", None)),
        (FamilyId::Bearing6000, req("6010", None)),
    ]
}

fn gen_one(id: FamilyId, r: &Request) -> Generated {
    let f = Family::load(id).expect("family");
    generate(&f, r, &GenOptions::default()).unwrap_or_else(|e| panic!("{id} {r:?}: {e}"))
}

#[test]
fn geometry_matches_analytic_estimates() {
    let opts = GenOptions::default();
    let k = cuvier_gen::geometry::kernel(opts.chordal_tolerance);
    for (id, r) in samples() {
        let f = Family::load(id).expect("family");
        let part = f
            .build(&r, &k)
            .unwrap_or_else(|e| panic!("{id} {r:?}: {e}"));
        let check = k.check(&part.solid);
        assert!(check.is_valid(), "{id} {r:?}: {check:?}");
        let mesh = part.solid.mesh();
        let v = mesh.volume();
        let e = part.expected;
        // Tessellation error ≤ area × chordal tolerance; keep a margin.
        let tol = mesh.area() * opts.chordal_tolerance + 1e-6 * e.volume;
        assert!(
            (v - e.volume).abs() <= tol,
            "{id} {r:?}: volume {v} vs analytic {} (tol {tol})",
            e.volume
        );
        assert!((v - e.volume).abs() / e.volume < 0.01, "{id} {r:?}");
        let bb = mesh.bbox();
        let got = [
            [bb.min.x, bb.min.y, bb.min.z],
            [bb.max.x, bb.max.y, bb.max.z],
        ];
        let want = [e.min, e.max];
        for (g, w) in got.iter().zip(&want) {
            for a in 0..3 {
                assert!(
                    (g[a] - w[a]).abs() <= 2.0 * opts.chordal_tolerance + 1e-6,
                    "{id} {r:?}: bbox {got:?} vs {want:?}"
                );
            }
        }
        // Mass properties are available and finite (steel, g/mm³).
        let mp = k.mass_properties(&part.solid, 7.85e-3).expect("mass");
        assert!(mp.mass.is_finite() && mp.mass > 0.0);
    }
}

#[test]
fn step_round_trips_through_the_reader() {
    for (id, r) in samples() {
        let g = gen_one(id, &r);
        let step = g.package.file("geometry/model.step").expect("step");
        assert!(step.is_ascii(), "{id}: non-ASCII STEP");
        let text = std::str::from_utf8(step).expect("utf-8");
        assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING"));
        let report = read_step(step, &ImportOptions::default())
            .unwrap_or_else(|e| panic!("{id} {r:?}: {e}"));
        assert_eq!(report.solids.len(), 1, "{id} {r:?}");
        let s = &report.solids[0];
        assert!(s.closed, "{id} {r:?}: re-read solid not closed");
        assert_eq!(s.failed_faces, 0);
        assert!((report.length_unit_mm - 1.0).abs() < 1e-12);
        let (v0, v1) = (g.part.solid.mesh().volume(), s.mesh.volume());
        assert!(
            (v0 - v1).abs() <= 1e-6 * v0.abs(),
            "{id} {r:?}: volume {v0} -> {v1}"
        );
        assert_eq!(g.step.solids, 1);
    }
}

#[test]
fn packages_validate_and_pass_qc() {
    let key = SigningKey::from_seed(&[7; 32]);
    let mut trust = TrustStore::new();
    trust.add(key.public_key(), "test");
    let pipeline = Pipeline::new(Policy::default());
    for (id, r) in samples() {
        let g = gen_one(id, &r);
        let m = g.package.manifest();
        let errors: Vec<_> = m
            .validate()
            .into_iter()
            .filter(|p| p.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{id}: {errors:?}");
        assert!(g.package.verify_integrity().is_ok());
        assert!(m.license.redistributable);
        assert_eq!(m.license.spdx, "CC0-1.0");
        assert!(m.provenance.upstream_url.starts_with("https://"));
        assert!(!m.parameters.is_empty());
        for f in [
            "geometry/model.step",
            "drawings/preview.svg",
            "thumbnails/preview.png",
            "family/generator.toml",
        ] {
            assert!(g.package.file(f).is_some(), "{id}: missing {f}");
        }
        // Provenance record: generator, version, table revision and source URLs.
        let rec: toml::Value = toml::from_str(
            std::str::from_utf8(g.package.file("family/generator.toml").expect("rec"))
                .expect("utf-8"),
        )
        .expect("toml");
        assert_eq!(rec["generator"].as_str(), Some("cuvier-gen"));
        assert_eq!(rec["version"].as_str(), Some(cuvier_gen::GENERATOR_VERSION));
        assert!(rec["table_revision"].as_integer().is_some());
        let srcs = rec["sources"].as_array().expect("sources");
        assert!(srcs.len() >= 2, "{id}");
        assert!(
            srcs.iter()
                .all(|s| s["url"].as_str().is_some_and(|u| u.starts_with("https://")))
        );

        // QC on the unsigned package, then signed and verified.
        let report = pipeline.run(&QcInput::from_package(g.package.clone()));
        assert!(!report.blocked, "{id}: {}", report.to_text());
        assert_eq!(report.tier, Tier::Silver, "{id}: {}", report.to_text());
        let mut signed = g.package.clone();
        signed.sign(&key).expect("sign");
        trust.verify_package(&signed).expect("verify");
        let bytes = signed.to_zip_bytes().expect("zip");
        let back = Package::from_zip_bytes(&bytes).expect("read back");
        trust.verify_package(&back).expect("verify after zip");
        let report = pipeline.run(&QcInput::from_package(back).with_trust(trust.clone()));
        assert!(!report.blocked, "{id}: {}", report.to_text());
        assert!(report.tier >= Tier::Bronze);
        // Tables relues par un humain (2026-11-26) : `ai_assisted = false`, plus de revue
        // imposée pour cette raison.
        assert!(!m.provenance.ai_assisted, "{id}");
        assert!(
            report
                .review_reasons
                .iter()
                .all(|r| !r.contains("ai_assisted")),
            "{id}: {:?}",
            report.review_reasons
        );
    }
}

#[test]
fn generation_is_deterministic() {
    for (id, r) in [
        (FamilyId::Iso4762, req("M8", Some(30.0))),
        (FamilyId::Iso4017, req("M10", Some(50.0))),
        (FamilyId::En60715, req("TH35-7.5", Some(500.0))),
        (FamilyId::Iso4032, req("M16", None)),
    ] {
        let a = gen_one(id, &r).package.to_zip_bytes().expect("zip");
        let b = gen_one(id, &r).package.to_zip_bytes().expect("zip");
        assert!(a == b, "{id} {r:?}: archives differ");
        // A signature over identical content is identical too (ed25519 is deterministic).
        let key = SigningKey::from_seed(&[1; 32]);
        let mut pa = Package::from_zip_bytes(&a).expect("a");
        let mut pb = Package::from_zip_bytes(&b).expect("b");
        pa.sign(&key).expect("sign");
        pb.sign(&key).expect("sign");
        assert_eq!(
            pa.to_zip_bytes().expect("zip"),
            pb.to_zip_bytes().expect("zip")
        );
    }
}

#[test]
fn names_ids_and_parameters() {
    let g = gen_one(FamilyId::Iso4762, &req("m6", Some(20.0)));
    let m = g.package.manifest();
    assert_eq!(
        m.package.id.to_string(),
        "gustave-cad.org/std/iso4762/m6x20"
    );
    assert_eq!(g.file_name(), "iso4762-m6x20.cuvpkg");
    assert_eq!(
        m.parameters["d"]
            .default
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("M6")
    );
    assert_eq!(m.parameters["l"].values[0].to_string(), "20 mm");
    assert_eq!(m.parameters["dk"].values[0].to_string(), "10 mm");
    let rail = gen_one(FamilyId::En60715, &req("TH35-7.5", Some(1000.0)));
    assert_eq!(
        rail.package.manifest().package.id.to_string(),
        "gustave-cad.org/std/en60715/th35-7.5-l1000"
    );
    let svg = std::str::from_utf8(rail.package.file("drawings/preview.svg").expect("svg"))
        .expect("utf-8");
    assert!(svg.contains("<polygon"));
}

#[test]
fn invalid_requests_are_refused() {
    let screws = Family::load(FamilyId::Iso4762).expect("family");
    let nuts = Family::load(FamilyId::Iso4032).expect("family");
    let opts = GenOptions::default();
    for (f, r) in [
        (&screws, req("M7", Some(20.0))),
        (&screws, req("M6", None)),
        (&screws, req("M6", Some(2.0))),
        (&screws, req("M6", Some(500.0))),
        (&screws, req("M6", Some(f64::NAN))),
        (&nuts, req("M6", Some(10.0))),
    ] {
        assert!(generate(f, &r, &opts).is_err(), "{r:?} accepted");
    }
    let bad_licence = GenOptions {
        license: "Not-A-Licence".into(),
        ..GenOptions::default()
    };
    assert!(generate(&nuts, &req("M6", None), &bad_licence).is_err());
    let cc_by = GenOptions {
        license: "CC-BY-4.0".into(),
        ..GenOptions::default()
    };
    let g = generate(&nuts, &req("M6", None), &cc_by).expect("cc-by");
    assert!(!g.package.manifest().license.attribution.is_empty());
}
