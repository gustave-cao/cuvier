//! The federated client: search across servers, verified downloads, cache, offline mode.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use cuvpkg::{Limits, Package, PackageId, PackageRef};
use serde::Serialize;

use crate::backend::{self, Backend, BackendResult};
use crate::cache::Cache;
use crate::config::{CACHE_SOURCE, ClientConfig, ServerConfig};
use crate::error::{BackendError, Error, Result};
use crate::protocol::{ChangeFeed, PackageSummary, SearchQuery};
use crate::search::{MergedHit, merge};
use crate::trust::{TrustPolicy, Verification};

/// Default timeout of archive downloads (body), on top of the per-server timeout.
pub const DEFAULT_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Run-time options that override the configuration.
#[derive(Debug, Clone, Default)]
pub struct ClientOptions {
    /// Force offline mode (cache only).
    pub offline: bool,
    /// Do not write anything (cache, key lists); network reads still happen.
    pub dry_run: bool,
    /// Accept unsigned packages even if the configuration requires signatures.
    pub allow_unsigned: bool,
    /// Extra locally trusted keys (`cuvier-ed25519-public-v1:…`, label).
    pub extra_keys: Vec<(cuvpkg::PublicKey, String)>,
    /// Archive download timeout (default [`DEFAULT_DOWNLOAD_TIMEOUT`]).
    pub download_timeout: Option<Duration>,
}

/// Status of one server during a federated call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutcomeStatus {
    /// Answered.
    Ok,
    /// Did not answer in time.
    Timeout,
    /// Failed.
    Error,
    /// Not contacted (offline mode).
    Skipped,
}

/// What happened with one server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerOutcome {
    /// Server name.
    pub server: String,
    /// Status.
    pub status: OutcomeStatus,
    /// Number of results (searches).
    pub count: usize,
    /// Elapsed time in milliseconds.
    pub elapsed_ms: u64,
    /// Error message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Result of a federated search.
#[derive(Debug, Clone, Serialize)]
pub struct SearchResults {
    /// Merged and ranked hits.
    pub hits: Vec<MergedHit>,
    /// Per-server outcome (the cache comes first).
    pub servers: Vec<ServerOutcome>,
    /// Offline mode was in effect.
    pub offline: bool,
}

impl SearchResults {
    /// Whether at least one source (cache or server) answered.
    pub fn any_source_ok(&self) -> bool {
        self.servers.iter().any(|s| s.status == OutcomeStatus::Ok)
    }
}

/// A downloaded (or cached) and verified package.
#[derive(Debug, Clone)]
pub struct Fetched {
    /// The package.
    pub package: Package,
    /// Its summary.
    pub summary: PackageSummary,
    /// Archive bytes (hash verified).
    pub archive: Vec<u8>,
    /// Source: server name or `cache`.
    pub source: String,
    /// Signature verification.
    pub verification: Verification,
    /// Whether the archive is (now) in the cache.
    pub cached: bool,
    /// References evicted from the cache to make room.
    pub evicted: Vec<String>,
    /// Problems met with other sources before success (server, message).
    pub failures: Vec<(String, String)>,
    /// Non-fatal remark (e.g. archive too large for the cache).
    pub note: Option<String>,
}

struct Remote {
    config: ServerConfig,
    backend: Arc<dyn Backend>,
    timeout: Duration,
}

/// The library client.
pub struct Client {
    config: ClientConfig,
    options: ClientOptions,
    remotes: Vec<Remote>,
    cache: Cache,
    limits: Limits,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("servers", &self.remotes.len())
            .field("offline", &self.is_offline())
            .finish_non_exhaustive()
    }
}

/// Runs `call` on every remote concurrently; waits at most each remote's timeout (plus
/// a small grace period). Results keep the order of `remotes`.
fn fan_out<T, F>(remotes: &[Remote], call: F) -> Vec<(BackendResult<T>, Duration)>
where
    T: Send + 'static,
    F: Fn(&dyn Backend) -> BackendResult<T> + Send + Sync + 'static,
{
    let call = Arc::new(call);
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    for (i, r) in remotes.iter().enumerate() {
        let tx = tx.clone();
        let backend = Arc::clone(&r.backend);
        let call = Arc::clone(&call);
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let res = call(backend.as_ref());
            let _ = tx.send((i, res, t0.elapsed()));
        });
    }
    drop(tx);
    let grace = Duration::from_millis(250);
    let deadlines: Vec<Instant> = remotes.iter().map(|r| start + r.timeout + grace).collect();
    let mut out: Vec<Option<(BackendResult<T>, Duration)>> = remotes.iter().map(|_| None).collect();
    let mut pending = remotes.len();
    while pending > 0 {
        let now = Instant::now();
        let latest = deadlines
            .iter()
            .zip(&out)
            .filter(|(_, o)| o.is_none())
            .map(|(d, _)| *d)
            .max()
            .unwrap_or(now);
        if now >= latest {
            break;
        }
        match rx.recv_timeout(latest - now) {
            Ok((i, res, elapsed)) => {
                if out[i].is_none() {
                    // A late answer beyond this server's own deadline counts as a timeout.
                    let res = if elapsed > remotes[i].timeout + grace {
                        Err(BackendError::Timeout)
                    } else {
                        res
                    };
                    out[i] = Some((res, elapsed));
                    pending -= 1;
                }
            }
            Err(_) => break,
        }
    }
    out.into_iter()
        .zip(remotes)
        .map(|(o, r)| o.unwrap_or((Err(BackendError::Timeout), r.timeout)))
        .collect()
}

fn outcome<T>(
    server: &str,
    res: &BackendResult<T>,
    elapsed: Duration,
    count: usize,
) -> ServerOutcome {
    let (status, error) = match res {
        Ok(_) => (OutcomeStatus::Ok, None),
        Err(BackendError::Timeout) => (OutcomeStatus::Timeout, Some("timed out".to_owned())),
        Err(e) => (OutcomeStatus::Error, Some(e.to_string())),
    };
    ServerOutcome {
        server: server.to_owned(),
        status,
        count,
        elapsed_ms: elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
        error,
    }
}

impl Client {
    /// Builds a client from a configuration (no network access happens here).
    pub fn new(config: ClientConfig, options: ClientOptions) -> Result<Self> {
        config.validate()?;
        let cache = Cache::open(config.cache_dir()?, config.cache.max_size)?;
        let download = options.download_timeout.unwrap_or(DEFAULT_DOWNLOAD_TIMEOUT);
        let mut remotes = Vec::new();
        for s in config.servers.iter().filter(|s| s.enabled) {
            let timeout = config.timeout_of(s);
            let backend: Arc<dyn Backend> = Arc::from(backend::open(s, timeout, download)?);
            remotes.push(Remote {
                config: s.clone(),
                backend,
                timeout,
            });
        }
        remotes.sort_by_key(|r| std::cmp::Reverse(r.config.priority));
        Ok(Self {
            config,
            options,
            remotes,
            cache,
            limits: Limits::default(),
        })
    }

    /// Whether only the cache is used.
    pub fn is_offline(&self) -> bool {
        self.options.offline || self.config.offline
    }

    /// The configuration.
    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    /// The cache.
    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// Mutable access to the cache.
    pub fn cache_mut(&mut self) -> &mut Cache {
        &mut self.cache
    }

    /// Federated search: the cache plus every enabled server, concurrently.
    ///
    /// With `latest_only`, only the newest version of each package is kept. At most
    /// `query.per_page` hits are returned.
    pub fn search(&self, query: &SearchQuery, latest_only: bool) -> SearchResults {
        let t0 = Instant::now();
        let cached = self.cache.search(query);
        let mut servers = vec![ServerOutcome {
            server: CACHE_SOURCE.to_owned(),
            status: OutcomeStatus::Ok,
            count: cached.len(),
            elapsed_ms: t0.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            error: None,
        }];
        let mut per_server = vec![(CACHE_SOURCE.to_owned(), 0, cached)];
        let offline = self.is_offline();
        if offline {
            servers.extend(self.remotes.iter().map(|r| ServerOutcome {
                server: r.config.name.clone(),
                status: OutcomeStatus::Skipped,
                count: 0,
                elapsed_ms: 0,
                error: None,
            }));
        } else {
            let mut q = query.clone();
            q.page = 1;
            let results = fan_out(&self.remotes, move |b| b.search(&q));
            for (r, (res, elapsed)) in self.remotes.iter().zip(results) {
                let count = res.as_ref().map_or(0, |s| s.results.len());
                servers.push(outcome(&r.config.name, &res, elapsed, count));
                if let Ok(resp) = res {
                    per_server.push((r.config.name.clone(), r.config.priority, resp.results));
                }
            }
        }
        let mut hits = merge(per_server, query, latest_only);
        hits.truncate(query.per_page.clamp(1, 100) as usize);
        SearchResults {
            hits,
            servers,
            offline,
        }
    }

    /// Builds the trust policy: local keys and revocations, the last key lists stored in
    /// the cache and, online, fresh key lists from every server (saved unless dry-run).
    pub fn trust_policy(&self) -> Result<(TrustPolicy, Vec<ServerOutcome>)> {
        let mut policy = TrustPolicy::from_config(&self.config)?;
        if self.options.allow_unsigned {
            policy.set_require_signature(false);
        }
        for (k, label) in &self.options.extra_keys {
            policy.add_key(*k, label);
        }
        let mut outcomes = Vec::new();
        let fresh = if self.is_offline() {
            self.remotes.iter().map(|_| None).collect::<Vec<_>>()
        } else {
            fan_out(&self.remotes, |b| b.keys())
                .into_iter()
                .zip(&self.remotes)
                .map(|((res, elapsed), r)| {
                    outcomes.push(outcome(&r.config.name, &res, elapsed, 0));
                    res.ok()
                })
                .collect()
        };
        for (r, fresh) in self.remotes.iter().zip(fresh) {
            let list = match fresh {
                Some(list) => {
                    if !self.options.dry_run {
                        self.cache.save_key_list(&r.config.name, &list)?;
                    }
                    Some(list)
                }
                None => self.cache.key_list(&r.config.name),
            };
            if let Some(list) = list {
                policy.apply_server_list(&r.config.name, &list, r.config.trust_keys);
            }
        }
        Ok((policy, outcomes))
    }

    /// Resolves the newest version of `id`: from the servers online, from the cache
    /// offline.
    pub fn resolve_latest(&self, id: &PackageId) -> Result<PackageRef> {
        if self.is_offline() {
            return self
                .cache
                .latest(id)
                .map(|e| e.summary.package_ref())
                .ok_or_else(|| Error::NotCached(id.to_string()));
        }
        let id2 = id.clone();
        let mut best: Option<semver::Version> = None;
        for (res, _) in fan_out(&self.remotes, move |b| b.package(&id2)) {
            let v = res.ok().and_then(|info| info.latest);
            if v.as_ref()
                .is_some_and(|v| best.as_ref().is_none_or(|b| v > b))
            {
                best = v;
            }
        }
        let cached = self.cache.latest(id).map(|e| e.summary.version.clone());
        if cached
            .as_ref()
            .is_some_and(|v| best.as_ref().is_none_or(|b| v > b))
        {
            best = cached;
        }
        best.map(|v| PackageRef::new(id.clone(), v))
            .ok_or_else(|| Error::NotFound(id.to_string()))
    }

    fn open_archive(
        &self,
        r: &PackageRef,
        bytes: &[u8],
        policy: &TrustPolicy,
    ) -> Result<(Package, Verification)> {
        let package = Package::from_zip_bytes_with_limits(bytes, &self.limits).map_err(|e| {
            Error::Refused {
                package: r.to_string(),
                reason: format!("invalid archive: {e}"),
            }
        })?;
        let got = package.manifest().package_ref();
        if got != *r {
            return Err(Error::Refused {
                package: r.to_string(),
                reason: format!("archive contains `{got}` instead"),
            });
        }
        let verification = policy.verify(&package)?;
        Ok((package, verification))
    }

    /// Fetches `r`: from the cache if present and intact, otherwise from the servers by
    /// priority. Every archive is hash-checked, identity-checked, integrity-checked and
    /// signature-checked (with revocations) before being returned or cached.
    pub fn fetch(&mut self, r: &PackageRef) -> Result<Fetched> {
        let (policy, _) = self.trust_policy()?;
        let mut failures = Vec::new();
        match self.cache.read(r) {
            Ok(Some(bytes)) => {
                let summary = self
                    .cache
                    .entry(r)
                    .map(|e| e.summary.clone())
                    .ok_or_else(|| Error::Cache("entry vanished".into()))?;
                if !self.options.dry_run {
                    self.cache.save()?;
                }
                let (package, verification) = self.open_archive(r, &bytes, &policy)?;
                return Ok(Fetched {
                    package,
                    summary,
                    archive: bytes,
                    source: CACHE_SOURCE.to_owned(),
                    verification,
                    cached: true,
                    evicted: vec![],
                    failures,
                    note: None,
                });
            }
            Ok(None) => {}
            Err(e) => {
                // Corrupted cache entry: already dropped from the index; download again.
                if !self.options.dry_run {
                    self.cache.save()?;
                }
                failures.push((CACHE_SOURCE.to_owned(), e.to_string()));
            }
        }
        if self.is_offline() {
            return Err(Error::NotCached(r.to_string()));
        }
        let id = r.id.clone();
        let infos = fan_out(&self.remotes, move |b| b.package(&id));
        let mut candidates = Vec::new();
        for (remote, (res, _)) in self.remotes.iter().zip(infos) {
            match res {
                Ok(info) => {
                    if let Some(s) = info.versions.into_iter().find(|v| v.version == r.version) {
                        candidates.push((remote, s));
                    }
                }
                Err(BackendError::NotFound(_)) => {}
                Err(e) => failures.push((remote.config.name.clone(), e.to_string())),
            }
        }
        if candidates.is_empty() {
            return Err(Error::NotFound(r.to_string()));
        }
        let mut first_refusal: Option<Error> = None;
        for (remote, summary) in candidates {
            let name = remote.config.name.clone();
            if summary.archive.size > self.limits.max_archive_size {
                failures.push((name, "archive larger than the allowed limit".into()));
                continue;
            }
            let bytes = match remote
                .backend
                .blob(&summary.archive.hash, self.limits.max_archive_size)
            {
                Ok(b) => b,
                Err(e) => {
                    failures.push((name, e.to_string()));
                    continue;
                }
            };
            let actual = cuvpkg::FileHash::of(&bytes);
            if actual != summary.archive.hash {
                let err = Error::HashMismatch {
                    what: format!("archive of {r} from `{name}`"),
                    expected: summary.archive.hash.to_string(),
                    actual: actual.to_string(),
                };
                failures.push((name, err.to_string()));
                first_refusal.get_or_insert(err);
                continue;
            }
            let (package, verification) = match self.open_archive(r, &bytes, &policy) {
                Ok(v) => v,
                Err(e) => {
                    failures.push((name, e.to_string()));
                    if e.is_refusal() {
                        first_refusal.get_or_insert(e);
                    }
                    continue;
                }
            };
            let mut summary = summary;
            summary.archive.size = bytes.len() as u64;
            let (cached, evicted, note) = if self.options.dry_run {
                (
                    false,
                    vec![],
                    Some("dry run: not stored in the cache".to_owned()),
                )
            } else {
                match self.cache.insert(summary.clone(), &name, &bytes) {
                    Ok(ev) => (true, ev, None),
                    Err(Error::Cache(msg)) => (false, vec![], Some(msg)),
                    Err(e) => return Err(e),
                }
            };
            return Ok(Fetched {
                package,
                summary,
                archive: bytes,
                source: name,
                verification,
                cached,
                evicted,
                failures,
                note,
            });
        }
        Err(first_refusal.unwrap_or_else(|| Error::Refused {
            package: r.to_string(),
            reason: failures
                .iter()
                .map(|(s, m)| format!("{s}: {m}"))
                .collect::<Vec<_>>()
                .join("; "),
        }))
    }

    /// Reads the change feed of one server (for mirrors).
    pub fn changes(&self, server: &str, since: Option<&str>, limit: u32) -> Result<ChangeFeed> {
        if self.is_offline() {
            return Err(Error::Config(
                "offline mode: change feeds need a server".into(),
            ));
        }
        let remote = self
            .remotes
            .iter()
            .find(|r| r.config.name == server)
            .ok_or_else(|| Error::Config(format!("no enabled server named `{server}`")))?;
        remote
            .backend
            .changes(since, limit)
            .map_err(|source| Error::Backend {
                server: server.to_owned(),
                source,
            })
    }
}
