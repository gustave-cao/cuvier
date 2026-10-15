//! Shared helpers for integration tests: fixture packages and a raw zip writer able to
//! produce malicious archives that well-behaved zip libraries refuse to create.

#![allow(dead_code)]

use cuvpkg::Package;

/// A small but syntactically valid STEP AP242 text file.
pub const FAKE_STEP: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Cuvier test block'),'2;1');
FILE_NAME('model.step','2026-10-15T00:00:00',('tests'),('Gustave'),'cuvier','cuvier','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('origin',(0.,0.,0.));
#2=DIRECTION('z',(0.,0.,1.));
#3=DIRECTION('x',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
ENDSEC;
END-ISO-10303-21;
";

/// Manifest of a valid `part` package (with a comment, to check formatting preservation).
pub const PART_MANIFEST: &str = r#"# Test part — this comment must survive `hash`.
[package]
id = "local/tests/block-20"
version = "0.1.0"
kind = "part"
name = { fr = "Bloc 20 mm", en = "20 mm block" }
classification = ["mechanical/blocks"]
tags = ["test"]

[license]
spdx = "CC0-1.0"
redistributable = true

[provenance]
source = "contributed"
authors = ["@tests"]
created = "2026-10-15"
"#;

/// Builds a valid part package with hashes filled in.
pub fn part_package() -> Package {
    let mut p = Package::from_parts(PART_MANIFEST.to_owned(), Default::default(), None)
        .expect("valid manifest");
    p.insert_file("geometry/model.step", FAKE_STEP.as_bytes().to_vec())
        .expect("path");
    p.insert_file("thumbnails/iso.png", vec![0x89, b'P', b'N', b'G', 1, 2, 3])
        .expect("path");
    p.update_file_hashes().expect("hash");
    p
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// One entry of a raw (stored, uncompressed) archive.
pub struct RawEntry {
    /// Name as written in headers.
    pub name: String,
    /// Content.
    pub data: Vec<u8>,
    /// Unix mode stored in the external attributes (`None` = DOS entry).
    pub unix_mode: Option<u32>,
    /// Declared uncompressed size override (to lie about sizes).
    pub declared_size: Option<u32>,
}

impl RawEntry {
    /// A regular file entry.
    pub fn file(name: &str, data: &[u8]) -> Self {
        Self {
            name: name.to_owned(),
            data: data.to_vec(),
            unix_mode: None,
            declared_size: None,
        }
    }
}

/// Writes a stored zip with exactly the given entries (duplicates allowed).
pub fn raw_zip(entries: &[RawEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let offset = out.len() as u32;
        let crc = crc32(&e.data);
        let size = e.data.len() as u32;
        let declared = e.declared_size.unwrap_or(size);
        let name = e.name.as_bytes();
        // Local file header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&declared.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&e.data);
        // Central directory header.
        let made_by: u16 = if e.unix_mode.is_some() {
            (3 << 8) | 20
        } else {
            20
        };
        let external: u32 = e.unix_mode.map_or(0, |m| m << 16);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&made_by.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&declared.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&external.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Raw archive containing a valid manifest plus `extra` entries.
pub fn raw_with_manifest(extra: Vec<RawEntry>) -> Vec<u8> {
    let mut entries = vec![RawEntry::file("cuvpkg.toml", PART_MANIFEST.as_bytes())];
    entries.extend(extra);
    raw_zip(&entries)
}
