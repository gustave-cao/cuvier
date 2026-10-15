//! End-to-end tests of the `cuvier` binary.

use std::path::Path;
use std::process::{Command, Output};

const STEP: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('CLI fixture'),'2;1');
FILE_NAME('model.step','2026-10-15T00:00:00',('cli'),('Gustave'),'cuvier','cuvier','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
ENDSEC;
END-ISO-10303-21;
";

fn cuvier(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cuvier"))
        .args(args)
        .output()
        .expect("run cuvier")
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn init_part(dir: &Path) {
    let o = cuvier(&[
        "init",
        s(dir),
        "--kind",
        "part",
        "--id",
        "local/cli/bracket",
        "--name-fr",
        "Équerre",
        "--name-en",
        "Bracket",
        "--license",
        "CC-BY-4.0",
        "--author",
        "@cli",
    ]);
    assert_eq!(code(&o), 0, "{o:?}");
    std::fs::write(dir.join("geometry/model.step"), STEP).expect("write step");
    std::fs::write(dir.join("thumbnails/iso.png"), [0x89, b'P', b'N', b'G']).expect("png");
}

#[test]
fn full_workflow() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("bracket");
    init_part(&dir);
    let manifest = std::fs::read_to_string(dir.join("cuvpkg.toml")).expect("manifest");
    assert!(manifest.contains("kind = \"part\""));
    assert!(manifest.contains("redistributable = true"));

    // Before hashing, integrity fails: blocking → exit 1.
    let o = cuvier(&["check", s(&dir)]);
    assert_eq!(code(&o), 1, "{}", stdout(&o));
    assert!(stdout(&o).contains("security.integrity"));
    // Packing refuses inconsistent hashes.
    let archive = tmp.path().join("bracket.cuvpkg");
    assert_eq!(code(&cuvier(&["pack", s(&dir), "-o", s(&archive)])), 2);

    let o = cuvier(&["hash", s(&dir)]);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(stdout(&o).contains("hashed 2 file(s)"));
    let manifest = std::fs::read_to_string(dir.join("cuvpkg.toml")).expect("manifest");
    assert!(
        manifest.starts_with("# Cuvier package manifest"),
        "comments preserved"
    );
    assert!(manifest.contains("\"geometry/model.step\" = \"b3:"));

    // Now QC passes (bronze: no classification yet).
    let o = cuvier(&["check", s(&dir), "--json", "--author-trust", "trusted"]);
    assert_eq!(code(&o), 0, "{}", stdout(&o));
    let report: serde_json::Value = serde_json::from_str(&stdout(&o)).expect("json");
    assert_eq!(report["blocked"], false);
    assert_eq!(report["tier"], "bronze");
    assert_eq!(report["package"], "local/cli/bracket@0.1.0");
    assert_eq!(report["decision"]["state"], "human-review");

    // Deterministic packing.
    let o = cuvier(&["pack", s(&dir), "-o", s(&archive)]);
    assert_eq!(code(&o), 0, "{o:?}");
    let first = std::fs::read(&archive).expect("archive");
    let archive2 = tmp.path().join("again.cuvpkg");
    assert_eq!(code(&cuvier(&["pack", s(&dir), "-o", s(&archive2)])), 0);
    assert_eq!(std::fs::read(&archive2).expect("archive"), first);

    // Unpack and compare.
    let out = tmp.path().join("unpacked");
    assert_eq!(code(&cuvier(&["unpack", s(&archive), "-o", s(&out)])), 0);
    assert_eq!(
        std::fs::read_to_string(out.join("geometry/model.step")).expect("step"),
        STEP
    );
    assert_eq!(
        code(&cuvier(&["unpack", s(&archive), "-o", s(&out)])),
        2,
        "non-empty target"
    );

    // Check accepts archives as well.
    let o = cuvier(&["check", s(&archive)]);
    assert_eq!(code(&o), 0, "{}", stdout(&o));
    assert!(stdout(&o).contains("tier: bronze"));

    // Keys, signing and verification.
    let alice = tmp.path().join("alice");
    let o = cuvier(&["keygen", "-o", s(&alice)]);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(
        code(&cuvier(&["keygen", "-o", s(&alice)])),
        2,
        "no overwrite"
    );
    let mallory = tmp.path().join("mallory");
    assert_eq!(code(&cuvier(&["keygen", "-o", s(&mallory)])), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(alice.with_extension("key"))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let alice_key = alice.with_extension("key");
    let alice_pub = alice.with_extension("pub");
    let mallory_pub = mallory.with_extension("pub");

    let o = cuvier(&["verify", s(&archive), "--trust", s(&alice_pub)]);
    assert_eq!(code(&o), 1, "unsigned");
    let o = cuvier(&["sign", s(&archive), "--key", s(&alice_key)]);
    assert_eq!(code(&o), 0, "{o:?}");
    let o = cuvier(&["verify", s(&archive), "--trust", s(&alice_pub)]);
    assert_eq!(code(&o), 0, "{}", stdout(&o));
    assert!(stdout(&o).contains("signature: ok"));
    let o = cuvier(&["verify", s(&archive), "--trust", s(&mallory_pub)]);
    assert_eq!(code(&o), 1);

    // Strict policy: signature required and verified.
    let policy = tmp.path().join("policy.toml");
    std::fs::write(&policy, "require_signature = true\n").expect("policy");
    let o = cuvier(&[
        "check",
        s(&archive),
        "--policy",
        s(&policy),
        "--trust",
        s(&alice_pub),
    ]);
    assert_eq!(code(&o), 0, "{}", stdout(&o));
    let o = cuvier(&["check", s(&dir), "--policy", s(&policy)]);
    assert_eq!(code(&o), 1, "unsigned directory under strict policy");

    // Sign the directory, then tamper with a file.
    assert_eq!(code(&cuvier(&["sign", s(&dir), "--key", s(&alice_key)])), 0);
    assert!(dir.join("SIGNATURE").is_file());
    assert_eq!(
        code(&cuvier(&["verify", s(&dir), "--trust", s(&alice_pub)])),
        0
    );
    std::fs::write(dir.join("geometry/model.step"), format!("{STEP}\n")).expect("tamper");
    let o = cuvier(&["verify", s(&dir), "--trust", s(&alice_pub)]);
    assert_eq!(code(&o), 1);
    assert!(stdout(&o).contains("integrity: FAILED"));
    // Re-hashing drops the stale signature.
    let o = cuvier(&["hash", s(&dir)]);
    assert!(stdout(&o).contains("SIGNATURE was removed"));
    assert!(!dir.join("SIGNATURE").exists());
}

#[test]
fn connector_package_is_refused() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("vendor");
    init_part(&dir);
    let manifest = std::fs::read_to_string(dir.join("cuvpkg.toml"))
        .expect("manifest")
        .replace("source = \"contributed\"", "source = \"connector:vendor\"")
        .replace("redistributable = true", "redistributable = false");
    std::fs::write(dir.join("cuvpkg.toml"), manifest).expect("write");
    assert_eq!(code(&cuvier(&["hash", s(&dir)])), 0);
    let o = cuvier(&["check", s(&dir), "--author-trust", "trusted"]);
    assert_eq!(code(&o), 1);
    let out = stdout(&o);
    assert!(out.contains("never publishable"), "{out}");
    assert!(out.contains("decision: refused"), "{out}");
}

#[test]
fn errors_and_unsafe_inputs() {
    let tmp = tempfile::tempdir().expect("tmp");
    // Missing directory → I/O error (exit 2).
    assert_eq!(
        code(&cuvier(&[
            "pack",
            s(&tmp.path().join("nope")),
            "-o",
            "x.cuvpkg"
        ])),
        2
    );
    // Invalid id / licence / kind.
    let d = tmp.path().join("x");
    assert_eq!(
        code(&cuvier(&[
            "init",
            s(&d),
            "--kind",
            "part",
            "--id",
            "Bad Id"
        ])),
        2
    );
    assert_eq!(
        code(&cuvier(&[
            "init",
            s(&d),
            "--kind",
            "part",
            "--id",
            "local/a/b",
            "--license",
            "Nope"
        ])),
        2
    );
    assert_eq!(
        code(&cuvier(&[
            "init",
            s(&d),
            "--kind",
            "gizmo",
            "--id",
            "local/a/b"
        ])),
        2
    );
    // A garbage archive is reported by `check` as a blocking security failure.
    let bad = tmp.path().join("bad.cuvpkg");
    std::fs::write(&bad, b"PK\x03\x04 not really a zip").expect("write");
    let o = cuvier(&["check", s(&bad)]);
    assert_eq!(code(&o), 1);
    assert!(stdout(&o).contains("security.archive"));
    assert_eq!(
        code(&cuvier(&[
            "unpack",
            s(&bad),
            "-o",
            s(&tmp.path().join("u"))
        ])),
        2
    );
    // Every kind can be scaffolded.
    for kind in [
        "part",
        "parametric-family",
        "assembly",
        "electrical-device",
        "symbol",
        "material",
        "profile",
        "tool",
        "human-model",
    ] {
        let d = tmp.path().join(kind);
        let o = cuvier(&["init", s(&d), "--kind", kind, "--id", "local/kinds/x"]);
        assert_eq!(code(&o), 0, "{kind}: {o:?}");
        assert_eq!(code(&cuvier(&["hash", s(&d)])), 0, "{kind}");
    }
}
