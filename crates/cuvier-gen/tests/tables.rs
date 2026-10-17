//! Integrity of the embedded dimension tables.

use cuvier_gen::table::{ALL_TABLES, LENGTHS, LengthRules, Table};
use cuvier_gen::{Family, FamilyId};

#[test]
fn every_table_parses_and_is_consistent() {
    for (file, text) in ALL_TABLES {
        let t = Table::parse(text).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(t.problems().is_empty(), "{file}: {:?}", t.problems());
        assert_eq!(format!("{}.toml", t.table.id), file);
        // Every column is established by at least one source.
        for c in &t.table.columns {
            assert!(
                c == "d" || t.sources.iter().any(|s| s.columns.contains(c)),
                "{file}: column `{c}` has no source"
            );
        }
        // Every source is used by at least one row.
        for s in &t.sources {
            assert!(
                t.rows.iter().any(|r| r.source.contains(&s.id)),
                "{file}: source `{}` unused",
                s.id
            );
        }
        // Rows of multi-row tables are confirmed by at least two independent sources.
        for r in &t.rows {
            assert!(
                r.source.len() >= 2,
                "{file}: row `{}` has a single source",
                r.size
            );
        }
    }
}

#[test]
fn every_family_loads_with_its_table() {
    for id in FamilyId::ALL {
        let f = Family::load(id).expect("family");
        assert_eq!(f.table().table.id, id.as_str());
        assert!(!f.catalogue().expect("catalogue").is_empty());
        assert_eq!(FamilyId::parse(id.as_str()), Some(id));
    }
    assert_eq!(FamilyId::parse("DIN912"), Some(FamilyId::Iso4762));
    assert_eq!(FamilyId::parse("nope"), None);
}

fn rows(id: FamilyId) -> Vec<std::collections::BTreeMap<String, f64>> {
    Family::load(id)
        .expect("family")
        .table()
        .rows
        .iter()
        .map(|r| r.values.clone())
        .collect()
}

#[test]
fn dimensions_are_geometrically_plausible() {
    for v in rows(FamilyId::Iso4762) {
        let (d, dk, k, s, t, p) = (v["d"], v["dk"], v["k"], v["s"], v["t"], v["pitch"]);
        assert!(dk > d && (k - d).abs() < 1e-9, "{v:?}");
        // The socket fits in the head, is shallower than the head and narrower than d.
        assert!(s / 3f64.sqrt() < dk / 2.0 && t < k && s < d, "{v:?}");
        assert!(p < d / 4.0, "{v:?}");
    }
    for v in rows(FamilyId::Iso4017) {
        assert!(v["s"] > v["d"] && v["k"] < v["d"], "{v:?}");
    }
    for v in rows(FamilyId::Iso4032) {
        assert!(v["s"] > v["d"] && v["m"] < v["d"], "{v:?}");
    }
    for v in rows(FamilyId::Iso7089) {
        assert!(
            v["d1"] > v["d"] && v["d2"] > v["d1"] && v["h"] < v["d"],
            "{v:?}"
        );
    }
    for v in rows(FamilyId::Bearing6000) {
        assert!(v["D"] > v["d"] && v["B"] < v["D"] - v["d"], "{v:?}");
    }
    for v in rows(FamilyId::En60715) {
        assert_eq!((v["w"], v["h"]), (35.0, 7.5));
        assert!(v["wh"] < v["w"] && 2.0 * v["t"] < v["h"], "{v:?}");
    }
    // Shared sizes agree on the coarse pitch between the screw and nut tables.
    let a = rows(FamilyId::Iso4762);
    let b = rows(FamilyId::Iso4032);
    for (x, y) in a.iter().zip(&b) {
        assert_eq!((x["d"], x["pitch"]), (y["d"], y["pitch"]));
    }
}

#[test]
fn length_rules_are_consistent() {
    let r = LengthRules::parse(LENGTHS).expect("lengths");
    assert!(r.problems().is_empty());
    for id in [FamilyId::Iso4762, FamilyId::Iso4017] {
        let f = Family::load(id).expect("family");
        for row in &f.table().rows {
            let lengths = f.catalogue_lengths(row).expect("lengths");
            assert!(!lengths.is_empty(), "{}", row.size);
            let (lo, hi) = f.length_range(row).expect("range").expect("some");
            assert!(lengths.iter().all(|l| (lo..=hi).contains(l)));
        }
    }
}

#[test]
fn corrupted_tables_are_rejected() {
    let good = cuvier_gen::table::ISO4762;
    let cases = [
        // Non-monotonic sizes.
        good.replacen("d = 4.0", "d = 2.0", 1),
        // Missing column.
        good.replacen("t = 1.3\n", "", 1),
        // Undeclared source.
        good.replacen(
            "source = [\"fasten\", \"torqbolt\", \"engineersedge\"]",
            "source = [\"nowhere\"]",
            1,
        ),
        // Non-positive value.
        good.replacen("dk = 5.5", "dk = -5.5", 1),
        // Duplicate size.
        good.replacen("size = \"M4\"", "size = \"M3\"", 1),
        // Insecure URL.
        good.replacen("https://fasten.it", "http://fasten.it", 1),
        // Unknown column.
        good.replacen("t = 1.3\n", "t = 1.3\nzz = 1.0\n", 1),
    ];
    for (i, text) in cases.iter().enumerate() {
        assert_ne!(text, good, "case {i} did not change the table");
        assert!(Table::parse(text).is_err(), "case {i} accepted");
    }
}
