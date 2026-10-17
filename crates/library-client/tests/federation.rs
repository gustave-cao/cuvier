//! End-to-end tests of the library client against folder repositories and an in-process
//! mock HTTP server: federated search, verified downloads, cache, offline mode, failures.

mod common;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::*;
use cuvpkg::{FileHash, PackageId, PackageRef};
use library_client::config::ServerConfig;
use library_client::protocol::{Revocation, SearchQuery};
use library_client::{Client, ClientOptions, Error, OutcomeStatus};

fn pref(s: &str) -> PackageRef {
    PackageRef::parse(s).expect("ref")
}

fn client(config: library_client::ClientConfig) -> Client {
    Client::new(config, ClientOptions::default()).expect("client")
}

#[test]
fn folder_servers_search_fetch_cache_and_offline() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(1);
    let a = repo(dir.path(), "a");
    let b = repo(dir.path(), "b");
    a.add_package(
        &package("local/t/bloc", "1.0.0", "Bloc équerre", Some(&k)),
        false,
    )
    .expect("add");
    a.add_package(
        &package("local/t/bloc", "1.1.0", "Bloc équerre", Some(&k)),
        false,
    )
    .expect("add");
    b.add_package(
        &package("local/t/roulement", "2.0.0", "Roulement 6204", Some(&k)),
        false,
    )
    .expect("add");
    let cfg = config(
        dir.path(),
        vec![folder_server("a", &a, 50), folder_server("b", &b, 60)],
        &[&k],
    );

    let mut c = client(cfg.clone());
    let res = c.search(&SearchQuery::text("equerre"), true);
    assert!(res.servers.iter().all(|s| s.status == OutcomeStatus::Ok));
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].summary.version.to_string(), "1.1.0");
    let all = c.search(&SearchQuery::text(""), false);
    assert_eq!(all.hits.len(), 3);

    // Fetch: downloaded from `a`, verified, cached.
    let f = c.fetch(&pref("local/t/bloc@1.0.0")).expect("fetch");
    assert_eq!(f.source, "a");
    assert!(f.verification.signed);
    assert!(f.cached);
    assert_eq!(c.cache().len(), 1);
    // Second fetch comes from the cache.
    let f2 = c.fetch(&pref("local/t/bloc@1.0.0")).expect("fetch");
    assert_eq!(f2.source, "cache");
    assert_eq!(f2.archive, f.archive);

    // Latest resolution.
    let latest = c
        .resolve_latest(&PackageId::parse("local/t/bloc").expect("id"))
        .expect("latest");
    assert_eq!(latest.version.to_string(), "1.1.0");

    // Offline: cache only.
    let off = Client::new(
        cfg,
        ClientOptions {
            offline: true,
            ..Default::default()
        },
    )
    .expect("client");
    let res = off.search(&SearchQuery::text("bloc"), false);
    assert!(res.offline);
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].sources[0].server, "cache");
    assert!(
        res.servers
            .iter()
            .skip(1)
            .all(|s| s.status == OutcomeStatus::Skipped)
    );
    let mut off = off;
    assert_eq!(
        off.fetch(&pref("local/t/bloc@1.0.0"))
            .expect("cached")
            .source,
        "cache"
    );
    assert!(matches!(
        off.fetch(&pref("local/t/roulement@2.0.0")),
        Err(Error::NotCached(_))
    ));
}

#[test]
fn duplicates_are_merged_by_priority() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(2);
    let a = repo(dir.path(), "a");
    let b = repo(dir.path(), "b");
    let p = package("local/t/vis", "1.0.0", "Vis M6", Some(&k));
    a.add_package(&p, false).expect("add");
    b.add_package(&p, false).expect("add");
    let mut c = client(config(
        dir.path(),
        vec![folder_server("a", &a, 10), folder_server("b", &b, 90)],
        &[&k],
    ));
    let res = c.search(&SearchQuery::text("vis"), false);
    assert_eq!(res.hits.len(), 1);
    let h = &res.hits[0];
    assert_eq!(h.sources.len(), 2);
    assert_eq!(h.sources[0].server, "b");
    assert!(!h.conflict);
    assert_eq!(c.fetch(&h.package_ref()).expect("fetch").source, "b");
}

#[test]
fn http_server_search_fetch_keys_and_changes() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(3);
    let a = repo(dir.path(), "a");
    a.add_package(
        &package("srv.example/acme/moteur", "1.0.0", "Moteur 200 W", Some(&k)),
        false,
    )
    .expect("add");
    a.add_key(&k.public_key(), "acme", vec![]).expect("key");
    let mock = MockServer::serve(a.root().to_path_buf());
    let mut srv = mock.server_config("http", 50);
    srv.trust_keys = true; // the key is only known through the server's key list
    let mut c = client(config(dir.path(), vec![srv], &[]));
    let res = c.search(&SearchQuery::text("moteur"), false);
    assert_eq!(
        res.servers[1].status,
        OutcomeStatus::Ok,
        "{:?}",
        res.servers
    );
    assert_eq!(res.hits.len(), 1);
    let f = c.fetch(&res.hits[0].package_ref()).expect("fetch");
    assert_eq!(f.source, "http");
    assert!(
        f.verification
            .label
            .as_deref()
            .unwrap_or("")
            .contains("server `http`")
    );

    let feed = c.changes("http", None, 100).expect("changes");
    assert_eq!(feed.changes.len(), 2);
    let next = c.changes("http", Some(&feed.next), 100).expect("changes");
    assert!(next.changes.is_empty());
    assert_eq!(next.next, feed.next);
}

#[test]
fn untrusted_server_keys_are_not_used() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(4);
    let a = repo(dir.path(), "a");
    a.add_package(&package("local/t/x", "1.0.0", "X", Some(&k)), false)
        .expect("add");
    a.add_key(&k.public_key(), "k", vec![]).expect("key");
    // trust_keys = false (default): the server's key list must not grant trust.
    let mut c = client(config(dir.path(), vec![folder_server("a", &a, 50)], &[]));
    let err = c.fetch(&pref("local/t/x@1.0.0")).expect_err("refused");
    assert!(err.is_refusal(), "{err}");
    assert!(err.to_string().contains("unknown signing key"), "{err}");
}

#[test]
fn slow_server_times_out_and_others_answer() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(5);
    let a = repo(dir.path(), "a");
    let slow = repo(dir.path(), "slow");
    a.add_package(&package("local/t/bride", "1.0.0", "Bride", Some(&k)), false)
        .expect("add");
    slow.add_package(
        &package("local/t/bride-lente", "1.0.0", "Bride lente", Some(&k)),
        false,
    )
    .expect("add");
    let mock = MockServer::serve(slow.root().to_path_buf());
    mock.behaviour.delay_ms.store(3000, Ordering::SeqCst);
    let mut s = mock.server_config("slow", 90);
    s.timeout_ms = Some(300);
    let c = client(config(
        dir.path(),
        vec![s, folder_server("a", &a, 50)],
        &[&k],
    ));
    let t0 = Instant::now();
    let res = c.search(&SearchQuery::text("bride"), false);
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_millis(1500), "took {elapsed:?}");
    let slow = res
        .servers
        .iter()
        .find(|s| s.server == "slow")
        .expect("slow");
    assert_eq!(slow.status, OutcomeStatus::Timeout);
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].summary.id.name(), "bride");
}

#[test]
fn server_down_does_not_prevent_others() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(6);
    let a = repo(dir.path(), "a");
    a.add_package(
        &package("local/t/rail", "1.0.0", "Rail DIN", Some(&k)),
        false,
    )
    .expect("add");
    let down_http = ServerConfig {
        priority: 99,
        ..ServerConfig::new("down", dead_url())
    };
    let down_folder = ServerConfig::new(
        "gone",
        library_client::folder_url(&dir.path().join("does-not-exist")),
    );
    let mut c = client(config(
        dir.path(),
        vec![down_http, down_folder, folder_server("a", &a, 50)],
        &[&k],
    ));
    let res = c.search(&SearchQuery::text("rail"), false);
    assert_eq!(res.hits.len(), 1);
    for name in ["down", "gone"] {
        let s = res
            .servers
            .iter()
            .find(|s| s.server == name)
            .expect("outcome");
        assert_eq!(s.status, OutcomeStatus::Error, "{s:?}");
    }
    let f = c.fetch(&pref("local/t/rail@1.0.0")).expect("fetch");
    assert_eq!(f.source, "a");
}

#[test]
fn corrupted_download_is_refused_then_next_source_used() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(7);
    let a = repo(dir.path(), "a");
    let good = repo(dir.path(), "good");
    let p = package("local/t/goupille", "1.0.0", "Goupille", Some(&k));
    a.add_package(&p, false).expect("add");
    good.add_package(&p, false).expect("add");
    let mock = MockServer::serve(a.root().to_path_buf());
    mock.behaviour.corrupt_blobs.store(true, Ordering::SeqCst);

    // Only the corrupting server: refused.
    let mut c = client(config(
        dir.path(),
        vec![mock.server_config("bad", 90)],
        &[&k],
    ));
    match c.fetch(&pref("local/t/goupille@1.0.0")) {
        Err(Error::HashMismatch { .. }) => {}
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
    assert!(c.cache().is_empty());

    // With a second, lower-priority server: success from it, failure recorded.
    let mut c = client(config(
        dir.path(),
        vec![
            mock.server_config("bad", 90),
            folder_server("good", &good, 10),
        ],
        &[&k],
    ));
    let f = c.fetch(&pref("local/t/goupille@1.0.0")).expect("fetch");
    assert_eq!(f.source, "good");
    assert!(
        f.failures
            .iter()
            .any(|(s, m)| s == "bad" && m.contains("hash mismatch"))
    );
}

#[test]
fn revoked_key_is_refused_even_from_cache() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(8);
    let a = repo(dir.path(), "a");
    a.add_package(&package("local/t/ecrou", "1.0.0", "Écrou", Some(&k)), false)
        .expect("add");
    let cfg = config(dir.path(), vec![folder_server("a", &a, 50)], &[&k]);
    let mut c = client(cfg.clone());
    c.fetch(&pref("local/t/ecrou@1.0.0"))
        .expect("fetch before revocation");

    // The server publishes a revocation: the cached copy is refused too.
    a.revoke_key(&k.public_key().key_id(), "compromised", "test")
        .expect("revoke");
    let mut c = client(cfg.clone());
    let err = c.fetch(&pref("local/t/ecrou@1.0.0")).expect_err("revoked");
    assert!(err.is_refusal());
    assert!(err.to_string().contains("revoked"), "{err}");

    // Offline, the last received revocation list still applies.
    let mut off = Client::new(
        cfg.clone(),
        ClientOptions {
            offline: true,
            ..Default::default()
        },
    )
    .expect("client");
    assert!(off.fetch(&pref("local/t/ecrou@1.0.0")).is_err());

    // A local revocation works without any server.
    let dir2 = tempfile::tempdir().expect("tmp");
    let b = repo(dir2.path(), "b");
    b.add_package(&package("local/t/ecrou", "1.0.0", "Écrou", Some(&k)), false)
        .expect("add");
    let mut cfg2 = config(dir2.path(), vec![folder_server("b", &b, 50)], &[&k]);
    cfg2.trust.revoked.push(Revocation {
        key_id: k.public_key().key_id(),
        revoked_at: String::new(),
        reason: "retired".into(),
        comment: String::new(),
        superseded_by: None,
    });
    assert!(client(cfg2).fetch(&pref("local/t/ecrou@1.0.0")).is_err());
}

#[test]
fn unsigned_packages_need_explicit_permission() {
    let dir = tempfile::tempdir().expect("tmp");
    let a = repo(dir.path(), "a");
    a.add_package(&package("local/t/brut", "1.0.0", "Brut", None), false)
        .expect("add");
    let cfg = config(dir.path(), vec![folder_server("a", &a, 50)], &[]);
    let err = client(cfg.clone())
        .fetch(&pref("local/t/brut@1.0.0"))
        .expect_err("unsigned");
    assert!(err.to_string().contains("not signed"), "{err}");
    let mut c = Client::new(
        cfg,
        ClientOptions {
            allow_unsigned: true,
            ..Default::default()
        },
    )
    .expect("client");
    let f = c.fetch(&pref("local/t/brut@1.0.0")).expect("fetch");
    assert!(!f.verification.signed);
}

#[test]
fn namespace_restricted_server_key() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(9);
    let a = repo(dir.path(), "a");
    a.add_package(
        &package("local/intrus/piece", "1.0.0", "Pièce", Some(&k)),
        false,
    )
    .expect("add");
    a.add_package(
        &package("local/acme/piece", "1.0.0", "Pièce", Some(&k)),
        false,
    )
    .expect("add");
    a.add_key(&k.public_key(), "acme", vec!["local/acme".into()])
        .expect("key");
    let mut s = folder_server("a", &a, 50);
    s.trust_keys = true;
    let mut c = client(config(dir.path(), vec![s], &[]));
    c.fetch(&pref("local/acme/piece@1.0.0"))
        .expect("in namespace");
    let err = c
        .fetch(&pref("local/intrus/piece@1.0.0"))
        .expect_err("outside namespace");
    assert!(err.to_string().contains("may only sign"), "{err}");
}

#[test]
fn substituted_archive_is_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(10);
    let a = repo(dir.path(), "a");
    let (_, v1) = a
        .add_package(
            &package("local/t/plaque", "1.0.0", "Plaque", Some(&k)),
            false,
        )
        .expect("add");
    let (_, v2) = a
        .add_package(
            &package("local/t/plaque", "2.0.0", "Plaque", Some(&k)),
            false,
        )
        .expect("add");
    // A malicious server serves the (validly signed) 1.0.0 archive as 2.0.0.
    let index = a.root().join("v1/packages/local/t/plaque/_index.json");
    let text = std::fs::read_to_string(&index).expect("read");
    std::fs::write(
        &index,
        text.replace(&v2.archive.hash.to_string(), &v1.archive.hash.to_string()),
    )
    .expect("write");
    let mut c = client(config(dir.path(), vec![folder_server("a", &a, 50)], &[&k]));
    let err = c
        .fetch(&pref("local/t/plaque@2.0.0"))
        .expect_err("substituted");
    assert!(err.to_string().contains("instead"), "{err}");
}

#[test]
fn cache_lru_eviction_and_integrity() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(11);
    let a = repo(dir.path(), "a");
    let mut size = 0;
    for n in ["p1", "p2", "p3"] {
        let (_, s) = a
            .add_package(
                &package(&format!("local/t/{n}"), "1.0.0", n, Some(&k)),
                false,
            )
            .expect("add");
        size = size.max(s.archive.size);
    }
    let mut cfg = config(dir.path(), vec![folder_server("a", &a, 50)], &[&k]);
    cfg.cache.max_size = size * 2 + size / 2; // room for two archives
    let mut c = client(cfg.clone());
    c.fetch(&pref("local/t/p1@1.0.0")).expect("p1");
    c.fetch(&pref("local/t/p2@1.0.0")).expect("p2");
    c.fetch(&pref("local/t/p1@1.0.0"))
        .expect("p1 again (touch)");
    let f3 = c.fetch(&pref("local/t/p3@1.0.0")).expect("p3");
    assert_eq!(f3.evicted, vec!["local/t/p2@1.0.0".to_owned()]);
    assert!(c.cache().total_size() <= cfg.cache.max_size);
    let refs: Vec<String> = c
        .cache()
        .entries()
        .map(|e| e.summary.package_ref().to_string())
        .collect();
    assert_eq!(refs, ["local/t/p1@1.0.0", "local/t/p3@1.0.0"]);

    // Corrupt a cached blob: detected on read, re-downloaded online.
    let entry = c
        .cache()
        .entry(&pref("local/t/p1@1.0.0"))
        .expect("entry")
        .clone();
    let blob = c.cache().blob_path(&entry.archive.hash);
    let mut bytes = std::fs::read(&blob).expect("blob");
    bytes[10] ^= 0x55;
    std::fs::write(&blob, &bytes).expect("corrupt");
    let mut c = client(cfg.clone());
    let f = c.fetch(&pref("local/t/p1@1.0.0")).expect("refetched");
    assert_eq!(f.source, "a");
    assert!(
        f.failures
            .iter()
            .any(|(s, m)| s == "cache" && m.contains("hash mismatch"))
    );
    assert_eq!(
        FileHash::of(&std::fs::read(&blob).expect("blob")),
        entry.archive.hash
    );

    // Offline with a corrupted cache: refused.
    std::fs::write(&blob, &bytes).expect("corrupt again");
    let mut off = Client::new(
        cfg,
        ClientOptions {
            offline: true,
            ..Default::default()
        },
    )
    .expect("client");
    assert!(off.fetch(&pref("local/t/p1@1.0.0")).is_err());
}

#[test]
fn dry_run_writes_nothing() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(12);
    let a = repo(dir.path(), "a");
    a.add_package(&package("local/t/sec", "1.0.0", "Sec", Some(&k)), false)
        .expect("add");
    let mut c = Client::new(
        config(dir.path(), vec![folder_server("a", &a, 50)], &[&k]),
        ClientOptions {
            dry_run: true,
            ..Default::default()
        },
    )
    .expect("client");
    let f = c.fetch(&pref("local/t/sec@1.0.0")).expect("fetch");
    assert!(!f.cached);
    assert!(!dir.path().join("cache").exists());

    // Repository dry run.
    let (status, _) = a
        .add_package(&package("local/t/sec", "1.1.0", "Sec", Some(&k)), true)
        .expect("plan");
    assert_eq!(status, library_client::backend::AddStatus::Added);
    let index = std::fs::read_to_string(a.root().join("v1/packages/local/t/sec/_index.json"))
        .expect("read");
    assert!(!index.contains("1.1.0"));
}

#[test]
fn versions_are_immutable_in_folder_repository() {
    let dir = tempfile::tempdir().expect("tmp");
    let k = key(13);
    let a = repo(dir.path(), "a");
    let p = package("local/t/imm", "1.0.0", "Imm", Some(&k));
    a.add_package(&p, false).expect("add");
    let (status, _) = a.add_package(&p, false).expect("idempotent");
    assert_eq!(status, library_client::backend::AddStatus::AlreadyPresent);
    let other = package("local/t/imm", "1.0.0", "Autre", Some(&k));
    assert!(a.add_package(&other, false).is_err());
    a.yank(&pref("local/t/imm@1.0.0")).expect("yank");
    let mut c = client(config(dir.path(), vec![folder_server("a", &a, 50)], &[&k]));
    assert!(c.search(&SearchQuery::text("imm"), false).hits.is_empty());
    // Yanked versions stay downloadable.
    c.fetch(&pref("local/t/imm@1.0.0")).expect("yanked fetch");
}
