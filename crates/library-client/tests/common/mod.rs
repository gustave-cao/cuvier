//! Test helpers: fixture packages, folder repositories and an in-process mock HTTP server
//! (tiny_http) that serves a folder repository with the protocol routes.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use cuvpkg::{Package, SigningKey};
use library_client::backend::{Backend, FolderBackend, FolderRepository};
use library_client::config::{ClientConfig, ServerConfig, TrustedKey};
use library_client::protocol::SearchQuery;

pub const FAKE_STEP: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Cuvier test block'),'2;1');
FILE_NAME('model.step','2026-10-15T00:00:00',('tests'),('Gustave'),'cuvier','cuvier','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('origin',(0.,0.,0.));
ENDSEC;
END-ISO-10303-21;
";

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_seed(&[seed; 32])
}

/// A small part package `id@version`, signed by `signer` if given.
pub fn package(id: &str, version: &str, name: &str, signer: Option<&SigningKey>) -> Package {
    let manifest = format!(
        r#"[package]
id = "{id}"
version = "{version}"
kind = "part"
name = {{ fr = "{name}", en = "{name}" }}
classification = ["mechanical/blocks"]
tags = ["test"]

[license]
spdx = "CC0-1.0"
redistributable = true

[provenance]
source = "contributed"
authors = ["@tests"]
"#
    );
    let mut p = Package::from_parts(manifest, Default::default(), None).expect("manifest");
    p.insert_file(
        "geometry/model.step",
        format!("{FAKE_STEP}/* {id}@{version} */").into_bytes(),
    )
    .expect("file");
    p.update_file_hashes().expect("hash");
    if let Some(k) = signer {
        p.sign(k).expect("sign");
    }
    p
}

/// Creates a folder repository in `dir/name`.
pub fn repo(dir: &Path, name: &str) -> FolderRepository {
    FolderRepository::create(dir.join(name), name, false).expect("repo")
}

/// A configuration with a cache in `dir/cache`, trusting `trusted` locally.
pub fn config(dir: &Path, servers: Vec<ServerConfig>, trusted: &[&SigningKey]) -> ClientConfig {
    let mut c = ClientConfig::default();
    c.cache.dir = Some(dir.join("cache"));
    c.timeout_ms = 1000;
    c.servers = servers;
    c.trust.keys = trusted
        .iter()
        .map(|k| TrustedKey {
            key: k.public_key().to_text(),
            label: "test".into(),
        })
        .collect();
    c
}

pub fn folder_server(name: &str, repo: &FolderRepository, priority: i32) -> ServerConfig {
    let mut s = ServerConfig::new(name, library_client::folder_url(repo.root()));
    s.priority = priority;
    s
}

/// Behaviour switches of the mock server.
#[derive(Default)]
pub struct Behaviour {
    /// Delay before each answer, in ms.
    pub delay_ms: AtomicU64,
    /// Flip one byte of every blob served.
    pub corrupt_blobs: AtomicBool,
}

/// An HTTP server exposing a folder repository through the protocol routes.
pub struct MockServer {
    pub url: String,
    pub behaviour: Arc<Behaviour>,
    server: Arc<tiny_http::Server>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' {
            s.get(i + 1..i + 3)
        } else {
            None
        };
        if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_params(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn respond(
    root: &Path,
    backend: &FolderBackend,
    url: &str,
    behaviour: &Behaviour,
) -> (u16, Vec<u8>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let params = query_params(query);
    let param = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let json = |v: Result<serde_json::Value, String>| match v {
        Ok(v) => (200, serde_json::to_vec(&v).expect("json")),
        Err(e) if e.contains("not found") => (404, br#"{"title":"not found"}"#.to_vec()),
        Err(e) => (500, e.into_bytes()),
    };
    let to_val =
        |r: Result<serde_json::Value, library_client::BackendError>| r.map_err(|e| e.to_string());
    match path {
        "/.well-known/cuvier" => json(to_val(
            backend
                .discovery()
                .map(|d| serde_json::to_value(d).expect("v")),
        )),
        "/v1/search" => {
            let mut q = SearchQuery::text(param("q").unwrap_or_default());
            q.page = param("page").and_then(|p| p.parse().ok()).unwrap_or(1);
            q.per_page = param("per_page").and_then(|p| p.parse().ok()).unwrap_or(20);
            json(to_val(
                backend
                    .search(&q)
                    .map(|d| serde_json::to_value(d).expect("v")),
            ))
        }
        "/v1/package" => match param("id").map(|i| cuvpkg::PackageId::parse(&i)) {
            Some(Ok(id)) => json(to_val(
                backend
                    .package(&id)
                    .map(|d| serde_json::to_value(d).expect("v")),
            )),
            _ => (400, b"bad id".to_vec()),
        },
        "/v1/changes" => json(to_val(
            backend
                .changes(param("since").as_deref(), 100)
                .map(|d| serde_json::to_value(d).expect("v")),
        )),
        "/v1/keys" => json(to_val(
            backend.keys().map(|d| serde_json::to_value(d).expect("v")),
        )),
        p if p.starts_with("/v1/blobs/b3/") => {
            let hex = &p["/v1/blobs/b3/".len()..];
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return (400, b"bad hash".to_vec());
            }
            match std::fs::read(root.join("v1/blobs/b3").join(hex)) {
                Ok(mut bytes) => {
                    if behaviour.corrupt_blobs.load(Ordering::SeqCst) {
                        let mid = bytes.len() / 2;
                        bytes[mid] ^= 0xFF;
                    }
                    (200, bytes)
                }
                Err(_) => (404, br#"{"title":"not found"}"#.to_vec()),
            }
        }
        _ => (404, br#"{"title":"no route"}"#.to_vec()),
    }
}

impl MockServer {
    /// Serves `root` (a folder repository) on a random local port.
    pub fn serve(root: PathBuf) -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind"));
        let port = server.server_addr().to_ip().expect("ip").port();
        let behaviour = Arc::new(Behaviour::default());
        let (srv, beh) = (Arc::clone(&server), Arc::clone(&behaviour));
        std::thread::spawn(move || {
            let backend = FolderBackend::new(root.clone());
            for req in srv.incoming_requests() {
                let root = root.clone();
                let backend = backend.clone();
                let beh = Arc::clone(&beh);
                // One thread per request so that a slow answer does not block others.
                std::thread::spawn(move || {
                    let delay = beh.delay_ms.load(Ordering::SeqCst);
                    if delay > 0 {
                        std::thread::sleep(Duration::from_millis(delay));
                    }
                    let (status, body) = respond(&root, &backend, req.url(), &beh);
                    let _ =
                        req.respond(tiny_http::Response::from_data(body).with_status_code(status));
                });
            }
        });
        Self {
            url: format!("http://127.0.0.1:{port}"),
            behaviour,
            server,
        }
    }

    pub fn server_config(&self, name: &str, priority: i32) -> ServerConfig {
        let mut s = ServerConfig::new(name, self.url.clone());
        s.priority = priority;
        s
    }
}

/// A local URL on which nothing listens.
pub fn dead_url() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = l.local_addr().expect("addr").port();
    drop(l);
    format!("http://127.0.0.1:{port}")
}
