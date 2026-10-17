//! End-to-end tests of `cuvier gen` (standard-part generators).

use std::path::Path;
use std::process::{Command, Output};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tmp"),
        }
    }

    fn path(&self, rel: &str) -> String {
        self.dir
            .path()
            .join(rel)
            .to_str()
            .expect("utf-8")
            .to_owned()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cuvier"))
            .args(args)
            .args(["--config", &self.path("client.toml")])
            .env("CUVIER_CACHE_DIR", self.path("cache"))
            .output()
            .expect("run cuvier")
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(code(&o), 0, "{args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

#[test]
fn list_families() {
    let env = Env::new();
    let text = env.ok(&["gen", "list"]);
    for f in [
        "iso4762",
        "iso4017",
        "iso4032",
        "iso7089",
        "en60715",
        "bearing6000",
    ] {
        assert!(text.contains(f), "{f} missing:\n{text}");
    }
    let v: serde_json::Value =
        serde_json::from_str(&env.ok(&["gen", "list", "--json"])).expect("json");
    let fams = v["families"].as_array().expect("families");
    assert_eq!(fams.len(), 6);
    assert!(
        fams.iter()
            .all(|f| f["sources"].as_array().is_some_and(|s| s.len() >= 2))
    );
}

#[test]
fn single_part_is_deterministic_across_processes() {
    let env = Env::new();
    let (a, b) = (env.path("a"), env.path("b"));
    let out = env.ok(&["gen", "iso4762", "--size", "M6", "--length", "20", "-o", &a]);
    assert!(
        out.contains("gustave-cad.org/std/iso4762/m6x20@0.1.0"),
        "{out}"
    );
    env.ok(&["gen", "din912", "--size", "m6", "--length", "20", "-o", &b]);
    let fa = std::fs::read(Path::new(&a).join("iso4762-m6x20.cuvpkg")).expect("a");
    let fb = std::fs::read(Path::new(&b).join("iso4762-m6x20.cuvpkg")).expect("b");
    assert!(fa == fb, "archives differ between runs");
    // The archive passes `cuvier check`.
    env.ok(&[
        "check",
        &Path::new(&a).join("iso4762-m6x20.cuvpkg").to_string_lossy(),
    ]);
    // Unpacked output, idempotent.
    let u = env.path("u");
    env.ok(&["gen", "iso7089", "--size", "M8", "-o", &u, "--unpacked"]);
    env.ok(&["gen", "iso7089", "--size", "M8", "-o", &u, "--unpacked"]);
    assert!(Path::new(&u).join("iso7089-m8/cuvpkg.toml").exists());
    assert!(
        Path::new(&u)
            .join("iso7089-m8/geometry/model.step")
            .exists()
    );
}

#[test]
fn dry_run_writes_nothing() {
    let env = Env::new();
    let out = env.path("out");
    let repo = env.path("repo");
    let text = env.ok(&[
        "gen",
        "iso4032",
        "--all",
        "-o",
        &out,
        "--repo",
        &repo,
        "--dry-run",
    ]);
    assert!(text.contains("10 package(s) checked (dry run"), "{text}");
    assert!(!Path::new(&out).exists());
    assert!(!Path::new(&repo).exists());
    let v: serde_json::Value =
        serde_json::from_str(&env.ok(&["gen", "bearing6000", "--all", "--dry-run", "--json"]))
            .expect("json");
    assert_eq!(v["count"], 11);
    assert_eq!(v["refused"], 0);
}

#[test]
fn whole_family_into_a_signed_folder_repository() {
    let env = Env::new();
    let key = env.path("k");
    env.ok(&["keygen", "-o", &key]);
    let repo = env.path("repo");
    let text = env.ok(&[
        "gen",
        "en60715",
        "--all",
        "--repo",
        &repo,
        "--key",
        &format!("{key}.key"),
    ]);
    assert!(text.contains("5 package(s) generated"), "{text}");
    assert!(text.contains("signed"), "{text}");
    // Same request again: already present (immutable, byte-identical versions).
    let again = env.ok(&[
        "gen",
        "en60715",
        "--all",
        "--repo",
        &repo,
        "--key",
        &format!("{key}.key"),
    ]);
    assert!(again.contains("already present"), "{again}");
    // Served as a `file://` library: search and verified fetch.
    env.ok(&["repo", "key", &repo, &format!("{key}.pub")]);
    env.ok(&["servers", "add", "local", &repo]);
    let res = env.ok(&["search", "rail", "--json"]);
    assert!(res.contains("th35-7.5-l1000"), "{res}");
    let fetched = env.path("rail.cuvpkg");
    env.ok(&[
        "fetch",
        "gustave-cad.org/std/en60715/th35-7.5-l1000",
        "--trust",
        &format!("{key}.pub"),
        "-o",
        &fetched,
    ]);
    env.ok(&["verify", &fetched, "--trust", &format!("{key}.pub")]);
}

#[test]
fn usage_errors() {
    let env = Env::new();
    let out = env.path("o");
    for args in [
        vec!["gen", "nope", "--size", "M6"],
        vec!["gen", "iso4032", "--size", "M7", "-o", &out],
        vec!["gen", "iso4762", "--size", "M6", "-o", &out],
        vec![
            "gen", "iso4762", "--size", "M6", "--length", "1000", "-o", &out,
        ],
        vec!["gen", "iso4032", "--size", "M6"],
        vec!["gen", "iso4032", "-o", &out],
        vec!["gen", "iso4032", "--all", "--size", "M7", "--dry-run"],
    ] {
        assert_eq!(code(&env.run(&args)), 2, "{args:?}");
    }
}
