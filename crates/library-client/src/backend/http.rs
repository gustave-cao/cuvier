//! HTTP(S) backend (ureq, rustls with the `ring` provider, system trust roots).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cuvpkg::{FileHash, PackageId};
use serde::de::DeserializeOwned;

use super::{Backend, BackendResult, MAX_JSON_SIZE};
use crate::error::{BackendError, Error, Result};
use crate::fsutil::encode_component;
use crate::protocol::{ChangeFeed, Discovery, KeyList, PackageInfo, SearchQuery, SearchResponse};

/// User agent sent to servers.
pub const USER_AGENT: &str = concat!("cuvier-library-client/", env!("CARGO_PKG_VERSION"));

/// A Cuvier server reached over HTTP(S).
pub struct HttpBackend {
    base: String,
    meta: ureq::Agent,
    bulk: ureq::Agent,
    token: Option<String>,
}

impl std::fmt::Debug for HttpBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpBackend")
            .field("base", &self.base)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

/// System trust roots, loaded once per process (`SSL_CERT_FILE` / `SSL_CERT_DIR` are
/// honoured). Unreadable certificates are skipped.
fn system_roots() -> &'static ureq::tls::RootCerts {
    static ROOTS: OnceLock<ureq::tls::RootCerts> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let found = rustls_native_certs::load_native_certs();
        let certs: Vec<ureq::tls::Certificate<'static>> = found
            .certs
            .iter()
            .map(|c| ureq::tls::Certificate::from_der(c.as_ref()).to_owned())
            .collect();
        ureq::tls::RootCerts::new_with_certs(&certs)
    })
}

fn agent(proxy: Option<&ureq::Proxy>, connect: Duration, global: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(system_roots().clone())
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_connect(Some(connect))
        .timeout_recv_response(Some(connect))
        .timeout_global(Some(global))
        .proxy(proxy.cloned())
        .tls_config(tls)
        .build()
        .into()
}

impl HttpBackend {
    /// Builds a backend for `base` (`https://host[/prefix]`).
    pub fn new(
        base: &str,
        timeout: Duration,
        download_timeout: Duration,
        proxy: Option<&str>,
        token: Option<String>,
    ) -> Result<Self> {
        let proxy = proxy
            .map(|p| {
                ureq::Proxy::new(p).map_err(|e| Error::Config(format!("invalid proxy `{p}`: {e}")))
            })
            .transpose()?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            meta: agent(proxy.as_ref(), timeout, timeout),
            bulk: agent(proxy.as_ref(), timeout, download_timeout.max(timeout)),
            token,
        })
    }

    fn get_bytes(&self, agent: &ureq::Agent, path: &str, max: u64) -> BackendResult<Vec<u8>> {
        let url = format!("{}{path}", self.base);
        let mut req = agent.get(&url);
        if let Some(t) = &self.token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        let mut resp = req.call().map_err(map_error)?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(max)
            .read_to_vec()
            .map_err(map_error);
        match status {
            200 => body,
            404 => Err(BackendError::NotFound(path.to_owned())),
            _ => {
                let detail = body.ok().map(|b| problem_detail(&b)).unwrap_or_default();
                Err(BackendError::Status { status, detail })
            }
        }
    }

    fn get_json<T: DeserializeOwned>(&self, path: &str) -> BackendResult<T> {
        let bytes = self.get_bytes(&self.meta, path, MAX_JSON_SIZE)?;
        serde_json::from_slice(&bytes).map_err(|e| BackendError::Protocol(format!("{path}: {e}")))
    }
}

fn problem_detail(body: &[u8]) -> String {
    #[derive(serde::Deserialize)]
    struct Problem {
        #[serde(default)]
        title: String,
        #[serde(default)]
        detail: String,
    }
    match serde_json::from_slice::<Problem>(body) {
        Ok(p) if !p.detail.is_empty() => p.detail,
        Ok(p) => p.title,
        Err(_) => String::from_utf8_lossy(&body[..body.len().min(200)]).into_owned(),
    }
}

fn map_error(e: ureq::Error) -> BackendError {
    match e {
        ureq::Error::Timeout(_) => BackendError::Timeout,
        ureq::Error::BodyExceedsLimit(n) => BackendError::TooLarge(n),
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => BackendError::Timeout,
        other => BackendError::Unreachable(other.to_string()),
    }
}

impl Backend for HttpBackend {
    fn url(&self) -> &str {
        &self.base
    }

    fn discovery(&self) -> BackendResult<Discovery> {
        self.get_json("/.well-known/cuvier")
    }

    fn search(&self, q: &SearchQuery) -> BackendResult<SearchResponse> {
        let mut path = format!(
            "/v1/search?q={}&page={}&per_page={}",
            encode_component(&q.text),
            q.page.max(1),
            q.per_page.clamp(1, 100)
        );
        if let Some(k) = q.kind {
            path.push_str(&format!("&kind={k}"));
        }
        if let Some(c) = &q.class {
            path.push_str(&format!("&class={}", encode_component(c)));
        }
        if let Some(l) = &q.license {
            path.push_str(&format!("&license={}", encode_component(l)));
        }
        if let Some(t) = q.min_tier {
            path.push_str(&format!("&tier={t}"));
        }
        for (k, v) in &q.params {
            path.push_str(&format!(
                "&param%5B{}%5D={}",
                encode_component(k),
                encode_component(v)
            ));
        }
        self.get_json(&path)
    }

    fn package(&self, id: &PackageId) -> BackendResult<PackageInfo> {
        self.get_json(&format!(
            "/v1/package?id={}",
            encode_component(&id.to_string())
        ))
    }

    fn blob(&self, hash: &FileHash, max_size: u64) -> BackendResult<Vec<u8>> {
        self.get_bytes(
            &self.bulk,
            &format!("/v1/blobs/b3/{}", hash.to_hex()),
            max_size,
        )
    }

    fn changes(&self, since: Option<&str>, limit: u32) -> BackendResult<ChangeFeed> {
        let mut path = format!("/v1/changes?limit={}", limit.clamp(1, 1000));
        if let Some(s) = since {
            path.push_str(&format!("&since={}", encode_component(s)));
        }
        self.get_json(&path)
    }

    fn keys(&self) -> BackendResult<KeyList> {
        self.get_json("/v1/keys")
    }
}
