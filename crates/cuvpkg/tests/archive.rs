//! Directory/archive round trips, determinism and safe extraction.

mod common;

use common::{FAKE_STEP, PART_MANIFEST, RawEntry, part_package, raw_with_manifest, raw_zip};
use cuvpkg::{Error, Limits, Package};

#[test]
fn raw_writer_produces_readable_archives() {
    let bytes = raw_with_manifest(vec![RawEntry::file(
        "geometry/model.step",
        FAKE_STEP.as_bytes(),
    )]);
    let p = Package::from_zip_bytes(&bytes).expect("valid raw archive");
    assert_eq!(p.file("geometry/model.step"), Some(FAKE_STEP.as_bytes()));
    assert_eq!(p.manifest_text(), PART_MANIFEST);
}

#[test]
fn directory_roundtrip() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("pkg");
    let p = part_package();
    p.write_dir(&dir).expect("write");
    assert!(dir.join("geometry/model.step").is_file());
    let back = Package::read_dir(&dir).expect("read");
    assert_eq!(back, p);
    // Writing into a non-empty directory is refused.
    assert!(p.write_dir(&dir).is_err());
}

#[test]
fn zip_roundtrip_and_determinism() {
    let p = part_package();
    let a = p.to_zip_bytes().expect("zip");
    let b = p.to_zip_bytes().expect("zip");
    assert_eq!(a, b, "same package must give identical bytes");
    let back = Package::from_zip_bytes(&a).expect("read");
    assert_eq!(back, p);
    assert_eq!(back.to_zip_bytes().expect("zip"), a);

    // Insertion order does not matter.
    let mut q =
        Package::from_parts(PART_MANIFEST.to_owned(), Default::default(), None).expect("manifest");
    q.insert_file("thumbnails/iso.png", vec![0x89, b'P', b'N', b'G', 1, 2, 3])
        .expect("path");
    q.insert_file("geometry/model.step", FAKE_STEP.as_bytes().to_vec())
        .expect("path");
    q.update_file_hashes().expect("hash");
    assert_eq!(q.to_zip_bytes().expect("zip"), a);

    // Through the file system, too.
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("pkg");
    p.write_dir(&dir).expect("write");
    let file = tmp.path().join("pkg.cuvpkg");
    Package::read_dir(&dir)
        .expect("read")
        .write_zip(&file)
        .expect("zip");
    assert_eq!(std::fs::read(&file).expect("read"), a);
    assert_eq!(
        Package::read_path(&file, &Limits::default()).expect("read"),
        p
    );
    assert_eq!(
        Package::read_path(&dir, &Limits::default()).expect("read"),
        p
    );

    // Different content → different bytes.
    let mut r = p.clone();
    r.insert_file("docs/notes.md", b"hello".to_vec())
        .expect("path");
    assert_ne!(r.to_zip_bytes().expect("zip"), a);
}

#[test]
fn hash_update_preserves_comments_and_detects_changes() {
    let mut p = part_package();
    assert!(p.manifest_text().starts_with("# Test part"));
    assert!(p.verify_integrity().is_ok());
    assert_eq!(p.manifest().files.len(), 2);

    p.insert_file("geometry/model.step", b"ISO-10303-21; changed".to_vec())
        .expect("path");
    let report = p.verify_integrity();
    assert_eq!(report.mismatched, ["geometry/model.step"]);
    p.insert_file("docs/readme.md", b"doc".to_vec())
        .expect("path");
    assert_eq!(p.verify_integrity().extra, ["docs/readme.md"]);
    p.remove_file("thumbnails/iso.png");
    assert_eq!(p.verify_integrity().missing, ["thumbnails/iso.png"]);
    p.update_file_hashes().expect("hash");
    assert!(p.verify_integrity().is_ok());
    assert!(p.manifest_text().starts_with("# Test part"));
}

#[test]
fn content_hash_ignores_quality_and_signature() {
    let p = part_package();
    let h = p.content_hash().expect("hash");
    let mut q = p.clone();
    let mut m = q.manifest().clone();
    m.quality.score = 80;
    m.quality.tier = cuvpkg::manifest::Tier::Silver;
    q.set_manifest(m).expect("set");
    q.set_signature_text(Some("anything".into()));
    assert_eq!(q.content_hash().expect("hash"), h);
    let mut r = p.clone();
    r.insert_file("docs/x.md", b"x".to_vec()).expect("path");
    assert_ne!(r.content_hash().expect("hash"), h);
}

fn reject(bytes: &[u8]) -> Error {
    match Package::from_zip_bytes(bytes) {
        Ok(_) => panic!("archive should have been rejected"),
        Err(e) => e,
    }
}

#[test]
fn rejects_path_traversal_and_absolute_paths() {
    for name in [
        "../evil.step",
        "geometry/../../evil.step",
        "/etc/passwd",
        "C:/windows/x.step",
        "geometry\\..\\evil.step",
        "geometry/.hidden.step",
    ] {
        let e = reject(&raw_with_manifest(vec![RawEntry::file(name, b"x")]));
        assert!(matches!(e, Error::UnsafePath { .. }), "{name}: {e}");
    }
}

#[test]
fn rejects_disallowed_extensions_and_folders() {
    for name in [
        "geometry/payload.exe",
        "scripts/run.sh",
        "docs/page.html",
        "evil.dll",
    ] {
        let e = reject(&raw_with_manifest(vec![RawEntry::file(name, b"x")]));
        assert!(matches!(e, Error::UnsafePath { .. }), "{name}: {e}");
    }
}

#[test]
fn rejects_duplicates() {
    let dup = raw_with_manifest(vec![
        RawEntry::file("geometry/model.step", b"a"),
        RawEntry::file("geometry/model.step", b"b"),
    ]);
    assert!(matches!(reject(&dup), Error::DuplicateEntry(_)));
    let case = raw_with_manifest(vec![
        RawEntry::file("docs/a.md", b"a"),
        RawEntry::file("docs/A.md", b"b"),
    ]);
    assert!(matches!(reject(&case), Error::DuplicateEntry(_)));
    let two_manifests = raw_with_manifest(vec![RawEntry::file("cuvpkg.toml", b"x")]);
    assert!(matches!(reject(&two_manifests), Error::DuplicateEntry(_)));
}

#[test]
fn rejects_symlinks() {
    let mut link = RawEntry::file("geometry/model.step", b"/etc/passwd");
    link.unix_mode = Some(0o120_777);
    assert!(matches!(
        reject(&raw_with_manifest(vec![link])),
        Error::Symlink(_)
    ));
}

#[test]
fn rejects_too_many_files() {
    let entries: Vec<RawEntry> = (0..50)
        .map(|i| RawEntry::file(&format!("docs/n{i}.md"), b"x"))
        .collect();
    let bytes = raw_with_manifest(entries);
    let limits = Limits {
        max_files: 20,
        ..Limits::default()
    };
    let e = Package::from_zip_bytes_with_limits(&bytes, &limits).expect_err("too many");
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
    // The default limits accept it.
    Package::from_zip_bytes(&bytes).expect("ok with defaults");
}

#[test]
fn rejects_zip_bombs() {
    // 8 MiB of zeros deflates to a few KiB: ratio ≫ 100.
    let mut p = part_package();
    p.insert_file("docs/zeros.txt", vec![0u8; 8 * 1024 * 1024])
        .expect("path");
    p.update_file_hashes().expect("hash");
    let bytes = p.to_zip_bytes().expect("zip");
    assert!(bytes.len() < 100 * 1024);
    let e = Package::from_zip_bytes(&bytes).expect_err("bomb");
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");

    // Total and per-file size limits.
    let small = Limits {
        max_total_size: 4096,
        max_ratio: u64::MAX,
        ..Limits::default()
    };
    let e = Package::from_zip_bytes_with_limits(&bytes, &small).expect_err("total");
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
    let small = Limits {
        max_file_size: 1024,
        max_ratio: u64::MAX,
        ..Limits::default()
    };
    let e = Package::from_zip_bytes_with_limits(&bytes, &small).expect_err("file");
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
    let small = Limits {
        max_archive_size: 100,
        ..Limits::default()
    };
    assert!(Package::from_zip_bytes_with_limits(&bytes, &small).is_err());
}

#[test]
fn rejects_lying_sizes() {
    let mut e = RawEntry::file("docs/a.md", &[b'a'; 4096]);
    e.declared_size = Some(10);
    assert!(Package::from_zip_bytes(&raw_with_manifest(vec![e])).is_err());
}

#[test]
fn rejects_missing_or_invalid_manifest() {
    let bytes = raw_zip(&[RawEntry::file("geometry/model.step", b"x")]);
    assert!(matches!(reject(&bytes), Error::MissingManifest));
    let bytes = raw_zip(&[RawEntry::file("cuvpkg.toml", b"not = [valid")]);
    assert!(matches!(reject(&bytes), Error::ManifestParse(_)));
    assert!(Package::from_zip_bytes(b"").is_err());
    assert!(Package::from_zip_bytes(b"PK\x03\x04garbage").is_err());
}

#[cfg(unix)]
#[test]
fn directory_reading_rejects_symlinks_and_bad_paths() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("pkg");
    part_package().write_dir(&dir).expect("write");
    std::os::unix::fs::symlink("/etc/passwd", dir.join("docs.md")).expect("symlink");
    assert!(matches!(Package::read_dir(&dir), Err(Error::Symlink(_))));
    std::fs::remove_file(dir.join("docs.md")).expect("rm");
    Package::read_dir(&dir).expect("valid again");
    std::fs::write(dir.join("geometry/run.sh"), b"#!/bin/sh").expect("write");
    assert!(matches!(
        Package::read_dir(&dir),
        Err(Error::UnsafePath { .. })
    ));
    std::fs::remove_file(dir.join("geometry/run.sh")).expect("rm");
    std::fs::create_dir(dir.join(".git")).expect("mkdir");
    assert!(Package::read_dir(&dir).is_err());
    std::fs::remove_dir(dir.join(".git")).expect("rm");
    std::fs::remove_file(dir.join("cuvpkg.toml")).expect("rm");
    assert!(matches!(
        Package::read_dir(&dir),
        Err(Error::MissingManifest)
    ));
}

#[test]
fn unpack_to_directory() {
    let tmp = tempfile::tempdir().expect("tmp");
    let p = part_package();
    let bytes = p.to_zip_bytes().expect("zip");
    let back = Package::from_zip_bytes(&bytes).expect("read");
    let out = tmp.path().join("out");
    back.write_dir(&out).expect("write");
    assert_eq!(
        std::fs::read(out.join("geometry/model.step")).expect("read"),
        FAKE_STEP.as_bytes()
    );
}
