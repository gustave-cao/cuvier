//! End-to-end QC scenarios on packages built in temporary directories.

use std::collections::BTreeSet;

use cuvier_qc::{
    AuthorTrust, Category, Check, CheckResult, Pipeline, Policy, PublicationState, QcContext,
    QcInput, QcReport, Status, decide,
};
use cuvpkg::manifest::Tier;
use cuvpkg::{Limits, Package, SigningKey, TrustStore};

const STEP: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('QC fixture'),'2;1');
FILE_NAME('model.step','2026-10-15T00:00:00',('qc'),('Gustave'),'cuvier','cuvier','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
ENDSEC;
END-ISO-10303-21;
";

fn manifest(kind: &str, extra: &str) -> String {
    format!(
        r#"[package]
id = "local/qc/sample"
version = "1.0.0"
kind = "{kind}"
name = {{ fr = "Échantillon", en = "Sample" }}
classification = ["mechanical/samples"]
tags = ["qc"]

[license]
spdx = "CC-BY-4.0"
redistributable = true
attribution = "QC fixtures"

[provenance]
source = "contributed"
authors = ["@qc"]
created = "2026-10-15"
{extra}"#
    )
}

fn build(manifest_text: &str, files: &[(&str, &[u8])]) -> Package {
    let mut p = Package::from_parts(manifest_text.to_owned(), Default::default(), None)
        .expect("manifest parses");
    for (path, bytes) in files {
        p.insert_file(path, bytes.to_vec()).expect("path");
    }
    p.update_file_hashes().expect("hash");
    p
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G'];

fn part(extra: &str) -> Package {
    build(
        &manifest("part", extra),
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    )
}

fn run(p: Package) -> QcReport {
    Pipeline::new(Policy::default()).run(&QcInput::from_package(p))
}

fn status(r: &QcReport, id: &str) -> Status {
    r.check(id)
        .unwrap_or_else(|| panic!("no check {id}"))
        .status
}

#[test]
fn valid_part_from_disk_is_silver_and_publishable() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("pkg");
    part("").write_dir(&dir).expect("write");
    let report =
        Pipeline::new(Policy::default()).run(&QcInput::from_path(&dir, &Limits::default()));
    assert!(!report.blocked, "{}", report.to_text());
    assert_eq!(report.tier, Tier::Silver, "{}", report.to_text());
    assert!(report.score >= 90, "{}", report.to_text());
    assert_eq!(report.package.as_deref(), Some("local/qc/sample@1.0.0"));
    let policy = Policy::default();
    assert_eq!(
        decide(&report, AuthorTrust::Trusted, &policy).state,
        PublicationState::Published
    );
    let d = decide(&report, AuthorTrust::FirstPublication, &policy);
    assert_eq!(d.state, PublicationState::HumanReview);
    assert!(d.reasons.iter().any(|r| r.contains("first publication")));
    assert_eq!(
        decide(&report, AuthorTrust::Known, &policy).state,
        PublicationState::HumanReview
    );

    // Same result from a packed archive.
    let file = tmp.path().join("pkg.cuvpkg");
    part("").write_zip(&file).expect("zip");
    let from_zip =
        Pipeline::new(Policy::default()).run(&QcInput::from_path(&file, &Limits::default()));
    assert_eq!(from_zip, report);
}

#[test]
fn missing_english_name_gives_bronze() {
    let text = manifest("part", "").replace(", en = \"Sample\"", "");
    let p = build(
        &text,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    );
    let r = run(p);
    assert!(!r.blocked);
    assert_eq!(status(&r, "metadata.names"), Status::Warn);
    assert_eq!(r.tier, Tier::Bronze);
    // Bronze is below the default auto-publication tier.
    let d = decide(&r, AuthorTrust::Trusted, &Policy::default());
    assert_eq!(d.state, PublicationState::HumanReview);
    // A lenient policy publishes it.
    let lenient = Policy {
        min_tier_auto_publish: Tier::Bronze,
        min_score_auto_publish: 50,
        ..Policy::default()
    };
    assert_eq!(
        decide(&r, AuthorTrust::Trusted, &lenient).state,
        PublicationState::Published
    );
}

#[test]
fn human_review_gives_gold() {
    let r = Pipeline::new(Policy::default())
        .run(&QcInput::from_package(part("")).with_human_review(true));
    assert_eq!(r.tier, Tier::Gold);
}

#[test]
fn missing_licence_is_blocking() {
    let text = manifest("part", "").replace("spdx = \"CC-BY-4.0\"\n", "");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert!(r.blocked);
    assert_eq!(r.tier, Tier::Unrated);
    assert_eq!(r.score, 0);
    assert_eq!(status(&r, "licence.spdx"), Status::Fail);
    let d = decide(&r, AuthorTrust::Trusted, &Policy::default());
    assert_eq!(d.state, PublicationState::Refused);
    assert!(d.reasons.iter().any(|x| x.starts_with("licence.spdx")));
}

#[test]
fn proprietary_and_non_commercial_licences_are_refused() {
    let text = manifest("part", "").replace("CC-BY-4.0", "LicenseRef-proprietary");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "licence.redistributable"), Status::Fail);
    assert!(r.blocked);

    let text = manifest("part", "").replace("CC-BY-4.0", "CC-BY-NC-4.0");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "licence.policy"), Status::Fail);
    assert_eq!(status(&r, "licence.redistributable"), Status::Pass);
    assert!(r.blocked);

    let text = manifest("part", "").replace("CC-BY-4.0", "LicenseRef-acme-terms");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "licence.redistributable"), Status::Warn);
    assert!(!r.review_reasons.is_empty());
}

#[test]
fn connector_provenance_is_never_publishable() {
    let text = manifest("part", "")
        .replace(
            "source = \"contributed\"",
            "source = \"connector:vendor-portal\"",
        )
        .replace("redistributable = true", "redistributable = false");
    let r = run(build(
        &text,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    ));
    assert!(r.blocked);
    assert_eq!(status(&r, "licence.provenance"), Status::Fail);
    assert_eq!(
        decide(&r, AuthorTrust::Trusted, &Policy::default()).state,
        PublicationState::Refused
    );

    // Claiming redistributability for a connector package is an inconsistency.
    let text = manifest("part", "").replace("source = \"contributed\"", "source = \"connector:x\"");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "licence.redistributable"), Status::Fail);
}

#[test]
fn ai_assisted_requires_human_review() {
    let r = run(part("ai_assisted = true\n"));
    assert!(!r.blocked);
    assert_eq!(r.tier, Tier::Silver);
    assert!(!r.review_reasons.is_empty());
    let d = decide(&r, AuthorTrust::Trusted, &Policy::default());
    assert_eq!(d.state, PublicationState::HumanReview);
    assert!(d.reasons.iter().any(|x| x.contains("ai_assisted")));
}

#[test]
fn harvested_without_upstream_warns() {
    let text = manifest("part", "").replace(
        "source = \"contributed\"",
        "source = \"harvested:open-lib\"",
    );
    let r = run(build(
        &text,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    ));
    assert_eq!(status(&r, "licence.provenance"), Status::Warn);
    assert!(!r.blocked);
}

#[test]
fn required_files_per_kind() {
    let r = run(build(&manifest("part", ""), &[("thumbnails/iso.png", PNG)]));
    assert_eq!(status(&r, "geometry.required-files"), Status::Fail);
    assert!(r.blocked);

    // Tool: geometry + envelope.
    let tool = manifest("tool", "");
    let r = run(build(
        &tool,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    ));
    assert_eq!(status(&r, "geometry.required-files"), Status::Fail);
    let r = run(build(
        &tool,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            (
                "tool/envelope.toml",
                b"[envelope]\nreach = \"250 mm\"\nclearance = \"40 mm\"\n",
            ),
            ("thumbnails/iso.png", PNG),
        ],
    ));
    assert_eq!(
        status(&r, "geometry.required-files"),
        Status::Pass,
        "{}",
        r.to_text()
    );
    let r = run(build(
        &tool,
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("tool/envelope.toml", b"not toml ["),
        ],
    ));
    assert_eq!(status(&r, "geometry.required-files"), Status::Fail);

    // Human model.
    let r = run(build(
        &manifest("human-model", ""),
        &[("human/model.toml", b"[stature]\np50 = \"1750 mm\"\n")],
    ));
    assert_ne!(status(&r, "geometry.required-files"), Status::Fail);
    let r = run(build(
        &manifest("human-model", ""),
        &[("docs/readme.md", b"x")],
    ));
    assert_eq!(status(&r, "geometry.required-files"), Status::Fail);
}

const SYMBOL: &str = "symbol relay\npin A1 (0,0)\npin A2 (0,10)\npin 11 (10,0)\npin 14 (10,10)\n";
const TERMINALS: &str = r#"
[[terminal]]
id = "A1"
function = "coil"
[[terminal]]
id = "A2"
function = "coil"
[[terminal]]
id = "11"
function = "contact-common"
[[terminal]]
id = "14"
function = "contact-no"
"#;

#[test]
fn electrical_device_checks() {
    let text = manifest("electrical-device", "");
    let ok = build(
        &text,
        &[
            ("electrical/symbol.ksym", SYMBOL.as_bytes()),
            ("electrical/terminals.toml", TERMINALS.as_bytes()),
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    );
    let r = run(ok);
    assert_eq!(status(&r, "electrical.required-files"), Status::Pass);
    assert_eq!(
        status(&r, "electrical.terminals"),
        Status::Pass,
        "{}",
        r.to_text()
    );
    assert!(!r.blocked);

    let missing = build(&text, &[("electrical/symbol.ksym", SYMBOL.as_bytes())]);
    let r = run(missing);
    assert_eq!(status(&r, "electrical.required-files"), Status::Fail);
    assert!(r.blocked);

    let wrong = TERMINALS.replace("\"14\"", "\"24\"");
    let r = run(build(
        &text,
        &[
            ("electrical/symbol.ksym", SYMBOL.as_bytes()),
            ("electrical/terminals.toml", wrong.as_bytes()),
        ],
    ));
    assert_eq!(status(&r, "electrical.terminals"), Status::Fail);
    let r = run(build(
        &text,
        &[
            ("electrical/symbol.ksym", SYMBOL.as_bytes()),
            (
                "electrical/terminals.toml",
                b"[[terminal]]\nid = \"A1\"\n[[terminal]]\nid = \"A1\"\n",
            ),
        ],
    ));
    assert_eq!(status(&r, "electrical.terminals"), Status::Fail);
    // Not applicable to parts.
    assert_eq!(
        status(&run(part("")), "electrical.terminals"),
        Status::Skipped
    );
}

#[test]
fn broken_step_is_blocking() {
    let p = build(
        &manifest("part", ""),
        &[
            ("geometry/model.step", b"solid cube\nendsolid\n"),
            ("thumbnails/iso.png", PNG),
        ],
    );
    let r = run(p);
    assert_eq!(status(&r, "geometry.step-sanity"), Status::Fail);
    assert!(r.blocked);
}

#[test]
fn integrity_mismatch_is_blocking() {
    let mut p = part("");
    p.insert_file("geometry/model.step", format!("{STEP}\n").into_bytes())
        .expect("path");
    let r = run(p);
    assert_eq!(status(&r, "security.integrity"), Status::Fail);
    assert!(r.blocked);

    let unhashed = Package::from_parts(manifest("part", ""), Default::default(), None)
        .map(|mut p| {
            p.insert_file("geometry/model.step", STEP.as_bytes().to_vec())
                .expect("path");
            p
        })
        .expect("parts");
    assert_eq!(status(&run(unhashed), "security.integrity"), Status::Fail);
}

#[test]
fn unsafe_archive_is_reported_not_panicking() {
    // A zip whose only entry tries to escape.
    let mut p = part("");
    p.insert_file("docs/zeros.txt", vec![0; 4 * 1024 * 1024])
        .expect("path");
    p.update_file_hashes().expect("hash");
    let bomb = p.to_zip_bytes().expect("zip");
    let r =
        Pipeline::new(Policy::default()).run(&QcInput::from_zip_bytes(&bomb, &Limits::default()));
    assert_eq!(status(&r, "security.archive"), Status::Fail);
    assert_eq!(status(&r, "licence.spdx"), Status::Skipped);
    assert!(r.blocked);
    assert!(r.package.is_none());
    let r = Pipeline::new(Policy::default())
        .run(&QcInput::from_zip_bytes(b"garbage", &Limits::default()));
    assert!(r.blocked);
    assert!(r.to_text().contains("BLOCKED"));
}

#[test]
fn signatures() {
    let key = SigningKey::from_seed(&[42; 32]);
    let mut trust = TrustStore::new();
    trust.add(key.public_key(), "qc");
    let strict = Policy {
        require_signature: true,
        ..Policy::default()
    };

    let unsigned = part("");
    let r = Pipeline::new(strict.clone()).run(&QcInput::from_package(unsigned.clone()));
    assert_eq!(status(&r, "security.signature-required"), Status::Fail);
    assert!(r.blocked);
    // Not blocking under the default policy.
    let r = run(unsigned.clone());
    assert_eq!(status(&r, "security.signature-required"), Status::Warn);
    assert!(!r.blocked);

    let mut signed = unsigned;
    signed.sign(&key).expect("sign");
    let r = Pipeline::new(strict.clone())
        .run(&QcInput::from_package(signed.clone()).with_trust(trust.clone()));
    assert!(!r.blocked, "{}", r.to_text());
    assert_eq!(status(&r, "security.signature-valid"), Status::Pass);

    let mut tampered = signed.clone();
    let mut m = tampered.manifest().clone();
    m.package.tags.push("evil".into());
    let sig = tampered.signature_text().map(str::to_owned);
    tampered.set_manifest(m).expect("set");
    tampered.set_signature_text(sig);
    let r = Pipeline::new(strict).run(&QcInput::from_package(tampered).with_trust(trust));
    assert_eq!(status(&r, "security.signature-valid"), Status::Fail);
    assert!(r.blocked);

    // Without a trust store the signature cannot be verified: warning only.
    let r = run(signed);
    assert_eq!(status(&r, "security.signature-valid"), Status::Warn);
}

#[test]
fn family_parameter_plausibility() {
    let good = r#"
[parameters]
d = { type = "length", values = ["M3", "M4", "M6"], default = "M4" }
l = { type = "length", range = ["6 mm", "200 mm"] }
n = { type = "integer", values = [1, 2, 3] }
"#;
    let p = build(
        &manifest("parametric-family", good),
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    );
    let r = run(p);
    assert_eq!(
        status(&r, "plausibility.parameters"),
        Status::Pass,
        "{}",
        r.to_text()
    );
    assert_eq!(r.tier, Tier::Silver);

    let bad = r#"
[parameters]
d = { type = "length", values = ["6 kg"] }
l = { type = "length", range = ["200 mm", "6 mm"], default = "500 mm" }
"#;
    let p = build(
        &manifest("parametric-family", bad),
        &[
            ("geometry/model.step", STEP.as_bytes()),
            ("thumbnails/iso.png", PNG),
        ],
    );
    let r = run(p);
    assert_eq!(status(&r, "plausibility.parameters"), Status::Warn);
    assert!(!r.blocked, "plausibility is not blocking");
    assert!(r.score < 100);

    let none = build(
        &manifest("parametric-family", ""),
        &[("family/table.csv", b"d,l\n")],
    );
    assert_eq!(status(&run(none), "plausibility.parameters"), Status::Warn);
}

#[test]
fn maintenance_role_consistency() {
    let ok = "\n[maintenance]\nrole = \"consumable\"\ninterval = { hours = 2000 }\n";
    assert_eq!(status(&run(part(ok)), "metadata.maintenance"), Status::Pass);
    let bad = "\n[maintenance]\nrole = \"consumable\"\n";
    let r = run(part(bad));
    assert_eq!(status(&r, "metadata.maintenance"), Status::Warn);
    assert_eq!(r.tier, Tier::Bronze);
    let permanent = "\n[maintenance]\nrole = \"permanent\"\ninterval = { days = 30 }\n";
    assert_eq!(
        status(&run(part(permanent)), "metadata.maintenance"),
        Status::Warn
    );
}

#[test]
fn manufacturer_and_classification() {
    let mf = "\n[manufacturer]\nname = \"ACME\"\npart_number = \"\"\nverified = true\n";
    let r = run(part(mf));
    assert_eq!(status(&r, "metadata.manufacturer"), Status::Warn);
    assert_eq!(
        r.check("metadata.manufacturer").map(|c| c.messages.len()),
        Some(2)
    );
    let text = manifest("part", "").replace(
        "classification = [\"mechanical/samples\"]",
        "classification = []",
    );
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "metadata.classification"), Status::Warn);
    let text = manifest("part", "").replace("mechanical/samples", "Bad Path");
    let r = run(build(&text, &[("geometry/model.step", STEP.as_bytes())]));
    assert_eq!(status(&r, "metadata.manifest"), Status::Fail);
}

#[test]
fn duplicates_are_flagged() {
    let p = part("");
    let h = p.content_hash().expect("hash");
    let r = Pipeline::new(Policy::default())
        .run(&QcInput::from_package(p).with_known_hashes(BTreeSet::from([h])));
    assert_eq!(status(&r, "duplicates.content"), Status::Warn);
    assert!(!r.blocked);
}

#[test]
fn report_serialization_and_quality_update() {
    let p = part("");
    let r = run(p.clone());
    let json = r.to_json();
    assert_eq!(QcReport::from_json(&json).expect("json"), r);
    assert!(json.contains("\"tier\": \"silver\""));
    let text = r.to_text();
    assert!(text.contains("tier: silver") && text.contains("licence.spdx"));
    let mut m = p.manifest().clone();
    r.apply_to_manifest(&mut m);
    assert_eq!(m.quality.tier, Tier::Silver);
    assert_eq!(m.quality.score, r.score);
    assert!(m.quality.checks.contains(&"licence.spdx".to_owned()));
    // The pipeline is deterministic.
    assert_eq!(run(p), r);
}

struct AlwaysWarn;

impl Check for AlwaysWarn {
    fn id(&self) -> &'static str {
        "metadata.custom"
    }
    fn category(&self) -> Category {
        Category::Metadata
    }
    fn blocking(&self) -> bool {
        false
    }
    fn description(&self) -> &'static str {
        "custom server check"
    }
    fn run(&self, _ctx: &QcContext<'_>) -> CheckResult {
        CheckResult::warn("custom").with_score_delta(-30)
    }
}

#[test]
fn custom_checks_plug_in() {
    let mut pipeline = Pipeline::new(Policy::default());
    let n = pipeline.checks().len();
    pipeline.push(Box::new(AlwaysWarn));
    assert_eq!(pipeline.checks().len(), n + 1);
    let r = pipeline.run(&QcInput::from_package(part("")));
    assert_eq!(status(&r, "metadata.custom"), Status::Warn);
    assert_eq!(r.tier, Tier::Bronze);
    assert!(r.score <= 70);

    let mut only = Pipeline::empty(Policy::default());
    only.push(Box::new(AlwaysWarn));
    let r = only.run(&QcInput::from_package(part("")));
    assert_eq!(r.checks.len(), 1);
    assert_eq!(r.score, 70);
}

#[test]
fn check_ids_are_unique_and_categorised() {
    let pipeline = Pipeline::new(Policy::default());
    let mut ids = BTreeSet::new();
    for c in pipeline.checks() {
        assert!(ids.insert(c.id()), "duplicate id {}", c.id());
        assert!(c.id().starts_with(&c.category().to_string()), "{}", c.id());
    }
    assert!(ids.len() >= 18);
}
