//! Property tests: arbitrary input never makes the readers panic.

mod common;

use cuvpkg::{Limits, Manifest, Package};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
        let _ = Package::from_zip_bytes(&bytes);
    }

    #[test]
    fn mutated_valid_archive_never_panics(
        flips in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..16),
        cut in any::<prop::sample::Index>(),
        truncate in any::<bool>(),
    ) {
        let mut bytes = common::part_package().to_zip_bytes().expect("zip");
        for (idx, val) in flips {
            let i = idx.index(bytes.len());
            bytes[i] ^= val;
        }
        if truncate {
            let n = cut.index(bytes.len());
            bytes.truncate(n);
        }
        let limits = Limits { max_total_size: 1 << 20, ..Limits::default() };
        let _ = Package::from_zip_bytes_with_limits(&bytes, &limits);
    }

    #[test]
    fn random_manifest_text_never_panics(text in "\\PC{0,400}") {
        if let Ok(m) = Manifest::from_toml(&text) {
            let _ = m.validate();
        }
    }
}
