//! End-to-end tests of the library commands (`repo`, `servers`, `search`, `fetch`,
//! `cache`) against a folder repository.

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
        let config = self.path("client.toml");
        Command::new(env!("CARGO_BIN_EXE_cuvier"))
            .args(args)
            .args(["--config", &config])
            .env("CUVIER_CACHE_DIR", self.path("cache"))
            .output()
            .expect("run cuvier")
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(code(&o), 0, "{args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        serde_json::from_str(&self.ok(args)).expect("json")
    }
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn make_package(env: &Env, name: &str, label: &str) -> String {
    let dir = env.path(name);
    env.ok(&[
        "init",
        &dir,
        "--kind",
        "part",
        "--id",
        &format!("local/cli/{name}"),
        "--name-fr",
        label,
        "--name-en",
        label,
    ]);
    std::fs::write(Path::new(&dir).join("geometry/model.step"), STEP).expect("step");
    env.ok(&["hash", &dir]);
    env.ok(&["sign", &dir, "--key", &env.path("k.key")]);
    dir
}

#[test]
fn library_workflow() {
    let env = Env::new();
    env.ok(&["keygen", "-o", &env.path("k")]);
    let bracket = make_package(&env, "bracket", "Équerre");
    let archive = env.path("rail.cuvpkg");
    let rail = make_package(&env, "rail", "Rail DIN");
    env.ok(&["pack", &rail, "-o", &archive]);

    // Folder repository: dry run first, then for real.
    let repo = env.path("repo");
    let out = env.ok(&["repo", "add", &repo, &bracket, &archive, "--dry-run"]);
    assert!(out.contains("would publish"), "{out}");
    assert!(!Path::new(&repo).exists());
    env.ok(&["repo", "add", &repo, &bracket, &archive]);

    // Servers.
    env.ok(&["servers", "add", "local", &repo, "--dry-run"]);
    assert!(!Path::new(&env.path("client.toml")).exists());
    env.ok(&["servers", "add", "local", &repo, "--priority", "70"]);
    assert_eq!(code(&env.run(&["servers", "add", "local", &repo])), 2);
    let list = env.json(&["servers", "list", "--json"]);
    assert_eq!(list["servers"][0]["priority"], 70);
    assert!(
        list["servers"][0]["url"]
            .as_str()
            .expect("url")
            .starts_with("file://")
    );

    // Search.
    let res = env.json(&["search", "equerre", "--json"]);
    assert_eq!(res["hits"].as_array().expect("hits").len(), 1);
    assert_eq!(res["hits"][0]["summary"]["id"], "local/cli/bracket");
    let text = env.ok(&["search", "rail"]);
    assert!(text.contains("local/cli/rail@0.1.0"), "{text}");

    // Fetch without trusting the key: refused (exit 1), nothing cached.
    let o = env.run(&["fetch", "local/cli/bracket"]);
    assert_eq!(code(&o), 1, "{o:?}");
    // With the key.
    let out = env.path("out.cuvpkg");
    let f = env.json(&[
        "fetch",
        "local/cli/bracket",
        "--trust",
        &env.path("k.pub"),
        "-o",
        &out,
        "--json",
    ]);
    assert_eq!(f["source"], "local");
    assert_eq!(f["verification"]["signed"], true);
    assert!(Path::new(&out).exists());
    env.ok(&["verify", &out, "--trust", &env.path("k.pub")]);

    // Cache.
    let ls = env.json(&["cache", "ls", "--json"]);
    assert_eq!(ls["entries"].as_array().expect("entries").len(), 1);
    let off = env.json(&[
        "fetch",
        "local/cli/bracket@0.1.0",
        "--offline",
        "--trust",
        &env.path("k.pub"),
        "--json",
    ]);
    assert_eq!(off["source"], "cache");
    let o = env.run(&["fetch", "local/cli/rail@0.1.0", "--offline"]);
    assert_eq!(code(&o), 1, "{o:?}");
    let off_search = env.json(&["search", "rail", "--offline", "--json"]);
    assert!(off_search["hits"].as_array().expect("hits").is_empty());

    let dry = env.json(&["cache", "clear", "--dry-run", "--json"]);
    assert_eq!(dry["removed"], 1);
    assert_eq!(
        env.json(&["cache", "ls", "--json"])["entries"]
            .as_array()
            .expect("e")
            .len(),
        1
    );
    env.ok(&["cache", "clear"]);
    assert!(
        env.json(&["cache", "ls", "--json"])["entries"]
            .as_array()
            .expect("e")
            .is_empty()
    );

    // Revocation published by the repository: refused even with the key trusted locally.
    let pubkey = std::fs::read_to_string(env.path("k.pub")).expect("pub");
    let id = cuvpkg::PublicKey::from_text(&pubkey).expect("key").key_id();
    env.ok(&["repo", "revoke", &repo, &id, "--reason", "compromised"]);
    let o = env.run(&["fetch", "local/cli/rail", "--trust", &env.path("k.pub")]);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("revoked"));

    // Unknown package → 1; servers remove.
    assert_eq!(code(&env.run(&["fetch", "local/cli/nothing@1.0.0"])), 1);
    env.ok(&["servers", "remove", "local"]);
    assert_eq!(code(&env.run(&["servers", "remove", "local"])), 2);
}

#[test]
fn all_servers_down_is_exit_1() {
    let env = Env::new();
    env.ok(&[
        "servers",
        "add",
        "gone",
        &format!("file://{}", env.path("missing")),
    ]);
    let o = env.run(&["search", "x"]);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("gone"));
}

/// Doc 06 §8 (revue doc 19, lot G) : `repo add` refuse toute la commande dès qu'un paquet
/// n'est pas redistribuable (code `library.not_redistributable`, paquets et provenance) ;
/// rien n'est écrit. Sans lui, la commande passe.
#[test]
fn repo_add_refuses_non_redistributable_packages() {
    let env = Env::new();
    let make = |name: &str| {
        let dir = env.path(name);
        env.ok(&[
            "init",
            &dir,
            "--kind",
            "part",
            "--id",
            &format!("local/cli/{name}"),
            "--name-fr",
            name,
            "--name-en",
            name,
        ]);
        std::fs::write(Path::new(&dir).join("geometry/model.step"), STEP).expect("step");
        dir
    };
    let ok = make("ok");
    env.ok(&["hash", &ok]);
    let vendor = make("vendor");
    let manifest = Path::new(&vendor).join("cuvpkg.toml");
    let text = std::fs::read_to_string(&manifest)
        .expect("manifest")
        .replace("source = \"contributed\"", "source = \"connector:vendor\"")
        .replace("redistributable = true", "redistributable = false");
    std::fs::write(&manifest, text).expect("write");
    env.ok(&["hash", &vendor]);

    let repo = env.path("repo");
    for dry in [true, false] {
        let mut args = vec!["repo", "add", &repo, &ok, &vendor];
        if dry {
            args.push("--dry-run");
        }
        let o = env.run(&args);
        assert_eq!(code(&o), 1, "{o:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("code: library.not_redistributable"), "{err}");
        assert!(err.contains("local/cli/vendor@"), "{err}");
        assert!(err.contains("connector:vendor"), "{err}");
        assert!(
            !err.contains("local/cli/ok@"),
            "only the offending package: {err}"
        );
        assert!(!Path::new(&repo).exists(), "nothing written");
    }
    let out = env.ok(&["repo", "add", &repo, &ok]);
    assert!(out.contains("published: local/cli/ok@"), "{out}");
}
