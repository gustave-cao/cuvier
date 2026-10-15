//! Signing, verification and tamper detection.

mod common;

use common::part_package;
use cuvpkg::{Package, SigningKey, TrustStore};

fn store_with(key: &SigningKey) -> TrustStore {
    let mut t = TrustStore::new();
    t.add(key.public_key(), "test key");
    t
}

#[test]
fn sign_and_verify() {
    let key = SigningKey::from_seed(&[1u8; 32]);
    let mut p = part_package();
    let sig = p.sign(&key).expect("sign");
    assert_eq!(sig.key_id, key.public_key().key_id());
    let v = store_with(&key).verify_package(&p).expect("verify");
    assert_eq!(v.label, "test key");
    // Survives an archive round trip.
    let back = Package::from_zip_bytes(&p.to_zip_bytes().expect("zip")).expect("read");
    store_with(&key)
        .verify_package(&back)
        .expect("verify after zip");
}

#[test]
fn tampered_file_fails() {
    let key = SigningKey::from_seed(&[2u8; 32]);
    let mut p = part_package();
    p.sign(&key).expect("sign");
    let mut tampered = p.clone();
    tampered
        .insert_file("geometry/model.step", b"ISO-10303-21; evil".to_vec())
        .expect("path");
    assert!(store_with(&key).verify_package(&tampered).is_err());
    let mut added = p.clone();
    added
        .insert_file("docs/extra.md", b"x".to_vec())
        .expect("path");
    assert!(store_with(&key).verify_package(&added).is_err());
}

#[test]
fn tampered_manifest_fails_but_formatting_does_not_matter() {
    let key = SigningKey::from_seed(&[3u8; 32]);
    let mut p = part_package();
    p.sign(&key).expect("sign");
    let sig = p.signature_text().map(str::to_owned);

    // Semantic change: licence switched.
    let text = p.manifest_text().replace("CC0-1.0", "CC-BY-4.0");
    let evil = Package::from_parts(text, p.files().clone(), sig.clone()).expect("parts");
    assert!(store_with(&key).verify_package(&evil).is_err());

    // Formatting-only change: comment removed, canonical form unchanged.
    let text = p
        .manifest_text()
        .replace("# Test part", "# Another comment");
    let same = Package::from_parts(text, p.files().clone(), sig).expect("parts");
    store_with(&key)
        .verify_package(&same)
        .expect("formatting is not signed");
}

#[test]
fn unknown_key_unsigned_and_garbage_fail() {
    let key = SigningKey::from_seed(&[4u8; 32]);
    let other = SigningKey::from_seed(&[5u8; 32]);
    let mut p = part_package();
    assert!(store_with(&key).verify_package(&p).is_err(), "unsigned");
    p.sign(&other).expect("sign");
    assert!(store_with(&key).verify_package(&p).is_err(), "unknown key");
    assert!(TrustStore::new().verify_package(&p).is_err());
    // Signature bytes flipped.
    let mut sig = p.signature().expect("present").expect("parse");
    sig.signature[0] ^= 1;
    p.set_signature_text(Some(sig.to_text()));
    assert!(
        store_with(&other).verify_package(&p).is_err(),
        "flipped bit"
    );
    p.set_signature_text(Some("garbage".into()));
    assert!(store_with(&other).verify_package(&p).is_err());
}

#[test]
fn rehash_drops_signature() {
    let key = SigningKey::from_seed(&[6u8; 32]);
    let mut p = part_package();
    p.sign(&key).expect("sign");
    p.update_file_hashes().expect("hash");
    assert!(p.signature_text().is_none());
}
