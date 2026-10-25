//! Redistribution guard (doc 06 §8, doc 05 §3, ADR-0021 `library.not_redistributable`):
//! a package marked `redistributable = false`, or downloaded by a client connector, is
//! refused by every export (here the folder repository, the only export of packages that
//! exists today); the others pass, with unchanged deterministic archives.

mod common;

use common::*;
use cuvpkg::Package;
use cuvpkg::manifest::Source;
use library_client::Error;
use library_client::backend::{AddStatus, FolderRepository};
use library_client::redistribution::{NOT_REDISTRIBUTABLE, check_redistributable};

/// `package(...)` with `redistributable = false` and, if given, a connector provenance.
fn not_redistributable(id: &str, connector: Option<&str>) -> Package {
    let mut p = package(id, "1.0.0", "Bloc", None);
    let mut m = p.manifest().clone();
    m.license.redistributable = false;
    if let Some(c) = connector {
        m.provenance.source = Source::Connector(c.into());
    }
    p.set_manifest(m).expect("manifest");
    p.update_file_hashes().expect("hash");
    p
}

fn assert_blocked(e: &Error, packages: &[&str], sources: &[&str]) {
    assert_eq!(e.code(), NOT_REDISTRIBUTABLE, "{e}");
    let params = e.params();
    assert_eq!(
        params["packages"],
        serde_json::json!(packages),
        "{params:?}"
    );
    assert_eq!(params["sources"], serde_json::json!(sources), "{params:?}");
}

#[test]
fn a_non_redistributable_package_is_refused_by_a_repository() {
    let tmp = tempfile::tempdir().expect("tmp");
    let repo = repo(tmp.path(), "partage");
    let blocked = not_redistributable("local/me/vendor-block", Some("vendor-portal"));
    // Aperçu à blanc compris : le refus est annoncé avant toute écriture.
    for dry_run in [true, false] {
        let e = repo.add_package(&blocked, dry_run).expect_err("refused");
        assert_blocked(
            &e,
            &["local/me/vendor-block@1.0.0"],
            &["connector:vendor-portal"],
        );
        assert!(!e.is_refusal(), "a licence refusal, not a security one");
    }
    // Rien n'a été publié.
    let index =
        std::fs::read_to_string(tmp.path().join("partage/v1/index.json")).unwrap_or_default();
    assert!(!index.contains("vendor-block"), "{index}");
    // `redistributable = false` seul (provenance ordinaire) suffit aussi.
    let flag_only = not_redistributable("local/me/private-block", None);
    let e = repo.add_package(&flag_only, false).expect_err("refused");
    assert_blocked(&e, &["local/me/private-block@1.0.0"], &["contributed"]);
}

#[test]
fn the_guard_lists_every_offending_package_and_passes_otherwise() {
    let ok = package("local/me/ok", "1.0.0", "Bloc", None);
    let a = not_redistributable("local/me/a", Some("vendor-portal"));
    let b = not_redistributable("local/me/b", None);
    let e =
        check_redistributable([a.manifest(), ok.manifest(), b.manifest()]).expect_err("refused");
    assert_blocked(
        &e,
        &["local/me/a@1.0.0", "local/me/b@1.0.0"],
        &["connector:vendor-portal", "contributed"],
    );
    check_redistributable([ok.manifest()]).expect("redistributable");
    check_redistributable(std::iter::empty()).expect("nothing to check");
}

#[test]
fn redistributable_packages_pass_with_deterministic_archives() {
    let tmp = tempfile::tempdir().expect("tmp");
    let p = package("local/me/ok", "1.0.0", "Bloc", None);
    let expected = blake3::hash(&p.to_zip_bytes().expect("zip"));
    let mut blobs = Vec::new();
    for name in ["un", "deux"] {
        let repo = FolderRepository::create(tmp.path().join(name), name, false).expect("repo");
        let (status, summary) = repo.add_package(&p, false).expect("published");
        assert_eq!(status, AddStatus::Added);
        assert_eq!(summary.archive.hash.to_hex(), expected.to_hex().to_string());
        let blob = tmp
            .path()
            .join(name)
            .join("v1/blobs/b3")
            .join(summary.archive.hash.to_hex());
        blobs.push(std::fs::read(blob).expect("blob"));
    }
    assert_eq!(blobs[0], blobs[1], "same bytes in both repositories");
}
