//! Library commands: `search`, `fetch`, `cache`, `servers`, `repo`.
//!
//! Exit codes follow the rest of the tool (and gustave-cli): `0` success, `1` refused
//! content, not found, or no source answered, `2` usage, configuration or I/O error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::{Args, Subcommand};
use cuvpkg::{Limits, Package, PackageId, PackageRef, PublicKey};
use library_client::backend::FolderRepository;
use library_client::config::{ClientConfig, ServerConfig, default_config_path};
use library_client::protocol::{SearchQuery, parse_tier};
use library_client::{Cache, Client, ClientOptions, OutcomeStatus};
use serde_json::json;

/// Options shared by the library commands.
#[derive(Args, Clone)]
pub struct LibraryOpts {
    /// Client configuration file (default: `$CUVIER_CONFIG` or the user configuration
    /// directory, `cuvier/client.toml`).
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,
}

#[derive(Args)]
pub struct SearchArgs {
    /// Search words (all must match).
    pub query: Vec<String>,
    /// Kind filter (`part`, `electrical-device`…).
    #[arg(long)]
    pub kind: Option<String>,
    /// Classification prefix (`mechanical/fasteners`).
    #[arg(long)]
    pub class: Option<String>,
    /// Exact SPDX licence expression.
    #[arg(long)]
    pub license: Option<String>,
    /// Minimum quality tier (`bronze`, `silver`, `gold`).
    #[arg(long)]
    pub tier: Option<String>,
    /// Maximum number of results.
    #[arg(long, default_value_t = 20)]
    pub limit: u32,
    /// Show every version, not only the newest of each package.
    #[arg(long)]
    pub all_versions: bool,
    /// Use the local cache only.
    #[arg(long)]
    pub offline: bool,
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct FetchArgs {
    /// `server/namespace/name[@version]` (newest version if omitted).
    pub package: String,
    /// Also copy the verified archive to this file.
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Use the local cache only.
    #[arg(long)]
    pub offline: bool,
    /// Download and verify, but write nothing (no cache, no output file).
    #[arg(long)]
    pub dry_run: bool,
    /// Additional trusted public key file (repeatable).
    #[arg(long = "trust")]
    pub trust: Vec<PathBuf>,
    /// Accept unsigned packages.
    #[arg(long)]
    pub allow_unsigned: bool,
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum CacheCommand {
    /// List cached packages.
    Ls {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove every cached package.
    Clear {
        /// Only report what would be removed.
        #[arg(long)]
        dry_run: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum ServersCommand {
    /// Add a server (`https://…`, `http://…`, `file://…` or a local folder path).
    Add {
        /// Short name (`[a-z0-9][a-z0-9_-]*`).
        name: String,
        /// URL or folder path.
        url: String,
        /// Priority 0..=100 (higher first).
        #[arg(long, default_value_t = library_client::config::DEFAULT_PRIORITY)]
        priority: i32,
        /// Trust the signing keys listed by this server.
        #[arg(long)]
        trust_keys: bool,
        /// Environment variable holding a bearer token.
        #[arg(long)]
        token_env: Option<String>,
        /// Add the server disabled.
        #[arg(long)]
        disabled: bool,
        /// Show the resulting configuration without writing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// List configured servers.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove a server.
    Remove {
        /// Server name.
        name: String,
        /// Do not write the configuration.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum RepoCommand {
    /// Publish package archives or directories into a folder repository (created if
    /// needed); serve it with a `file://` URL.
    Add {
        /// Repository directory.
        dir: PathBuf,
        /// Packages (directories or `.cuvpkg` archives).
        #[arg(required = true)]
        packages: Vec<PathBuf>,
        /// Server name written in the discovery document of a new repository.
        #[arg(long, default_value = "local")]
        name: String,
        /// Only report what would be published.
        #[arg(long)]
        dry_run: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// List a signing key in the repository's `keys.json`.
    Key {
        /// Repository directory.
        dir: PathBuf,
        /// Public key file.
        key: PathBuf,
        /// Label.
        #[arg(long, default_value = "")]
        label: String,
        /// Restrict the key to this package id prefix (repeatable; proposed v0.2).
        #[arg(long = "namespace")]
        namespaces: Vec<String>,
    },
    /// Revoke a signing key (proposed v0.2).
    Revoke {
        /// Repository directory.
        dir: PathBuf,
        /// Key id (16 hex digits).
        key_id: String,
        /// `compromised`, `superseded`, `retired` or `other`.
        #[arg(long, default_value = "other")]
        reason: String,
        /// Free comment.
        #[arg(long, default_value = "")]
        comment: String,
    },
}

/// Maps a library error to the exit code convention.
pub fn exit_code_for(e: &anyhow::Error) -> Option<u8> {
    let le = e.downcast_ref::<library_client::Error>()?;
    match le {
        library_client::Error::NotFound(_)
        | library_client::Error::NotCached(_)
        | library_client::Error::NotRedistributable { .. } => Some(1),
        other if other.is_refusal() => Some(1),
        _ => None,
    }
}

fn config_path(opts: &LibraryOpts) -> Result<PathBuf> {
    match &opts.config {
        Some(p) => Ok(p.clone()),
        None => {
            default_config_path().context("cannot determine the configuration file; pass --config")
        }
    }
}

fn load_config(opts: &LibraryOpts) -> Result<(PathBuf, ClientConfig)> {
    let path = config_path(opts)?;
    let config = ClientConfig::load(&path)?;
    Ok((path, config))
}

fn print_json(v: &serde_json::Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

pub fn search(opts: &LibraryOpts, a: SearchArgs) -> Result<ExitCode> {
    let (_, config) = load_config(opts)?;
    let mut q = SearchQuery::text(a.query.join(" "));
    q.kind = a
        .kind
        .as_deref()
        .map(str::parse)
        .transpose()
        .context("invalid --kind")?;
    q.class = a.class;
    q.license = a.license;
    q.min_tier = match a.tier.as_deref() {
        Some(t) => Some(parse_tier(t).with_context(|| format!("invalid --tier `{t}`"))?),
        None => None,
    };
    q.per_page = a.limit.clamp(1, 100);
    let client = Client::new(
        config,
        ClientOptions {
            offline: a.offline,
            ..Default::default()
        },
    )?;
    let res = client.search(&q, !a.all_versions);
    let all_failed = !res
        .servers
        .iter()
        .skip(1)
        .any(|s| s.status == OutcomeStatus::Ok)
        && res.servers.len() > 1
        && !res.offline;
    if a.json {
        print_json(&serde_json::to_value(&res)?)?;
    } else {
        for h in &res.hits {
            let s = &h.summary;
            let servers: Vec<&str> = h.sources.iter().map(|x| x.server.as_str()).collect();
            println!(
                "{}@{}  {}  [{}, {}, {}]  ({})",
                s.id,
                s.version,
                s.display_name("fr"),
                s.kind,
                s.license,
                s.tier,
                servers.join(", ")
            );
            if h.conflict {
                println!("  warning: sources disagree on the content of this version");
            }
        }
        if res.hits.is_empty() {
            println!("no result");
        }
        for s in &res.servers {
            match s.status {
                OutcomeStatus::Ok | OutcomeStatus::Skipped => {}
                _ => eprintln!(
                    "warning: server `{}`: {}",
                    s.server,
                    s.error.as_deref().unwrap_or("failed")
                ),
            }
        }
        if res.offline {
            eprintln!("note: offline mode, local cache only");
        }
    }
    Ok(if all_failed && res.hits.is_empty() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn parse_target(s: &str) -> Result<(PackageId, Option<semver::Version>)> {
    if s.contains('@') {
        let r = PackageRef::parse(s)?;
        Ok((r.id, Some(r.version)))
    } else {
        Ok((PackageId::parse(s)?, None))
    }
}

pub fn fetch(opts: &LibraryOpts, a: FetchArgs) -> Result<ExitCode> {
    let (_, config) = load_config(opts)?;
    let mut extra_keys = Vec::new();
    for f in &a.trust {
        let text =
            std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        let key =
            PublicKey::from_text(&text).with_context(|| format!("parsing {}", f.display()))?;
        extra_keys.push((key, f.display().to_string()));
    }
    let mut client = Client::new(
        config,
        ClientOptions {
            offline: a.offline,
            dry_run: a.dry_run,
            allow_unsigned: a.allow_unsigned,
            extra_keys,
            download_timeout: None,
        },
    )?;
    let (id, version) = parse_target(&a.package)?;
    let r = match version {
        Some(v) => PackageRef::new(id, v),
        None => client.resolve_latest(&id)?,
    };
    let f = client.fetch(&r)?;
    let cache_path = f
        .cached
        .then(|| client.cache().blob_path(&f.summary.archive.hash));
    let mut written = None;
    if let Some(out) = &a.output {
        if a.dry_run {
            written = None;
        } else {
            std::fs::write(out, &f.archive)
                .with_context(|| format!("writing {}", out.display()))?;
            written = Some(out.clone());
        }
    }
    if a.json {
        print_json(&json!({
            "package": r.to_string(),
            "source": f.source,
            "archive": f.summary.archive,
            "content_hash": f.summary.content_hash,
            "license": f.summary.license,
            "redistributable": f.summary.redistributable,
            "verification": f.verification,
            "cached": f.cached,
            "cache_path": cache_path,
            "output": written,
            "evicted": f.evicted,
            "failures": f.failures.iter().map(|(s, m)| json!({"server": s, "error": m})).collect::<Vec<_>>(),
            "note": f.note,
            "dry_run": a.dry_run,
        }))?;
    } else {
        for (s, m) in &f.failures {
            eprintln!("warning: {s}: {m}");
        }
        let sig = match (&f.verification.key_id, &f.verification.label) {
            (Some(k), Some(l)) => format!("signed by {k} ({l})"),
            _ => "UNSIGNED (accepted with --allow-unsigned)".to_owned(),
        };
        println!("fetched {r} from {} — {sig}", f.source);
        if let Some(p) = &cache_path {
            println!("cache: {}", p.display());
        }
        if let Some(p) = &written {
            println!("written: {}", p.display());
        }
        for e in &f.evicted {
            println!("evicted from cache: {e}");
        }
        if let Some(n) = &f.note {
            println!("note: {n}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn open_cache(config: &ClientConfig) -> Result<Cache> {
    Ok(Cache::open(config.cache_dir()?, config.cache.max_size)?)
}

pub fn cache(opts: &LibraryOpts, cmd: CacheCommand) -> Result<ExitCode> {
    let (_, config) = load_config(opts)?;
    let mut cache = open_cache(&config)?;
    match cmd {
        CacheCommand::Ls { json } => {
            if json {
                let entries: Vec<_> = cache
                    .entries()
                    .map(|e| {
                        json!({
                            "package": e.summary.package_ref().to_string(),
                            "kind": e.summary.kind,
                            "license": e.summary.license,
                            "archive": e.archive,
                            "server": e.server,
                            "fetched": e.fetched,
                            "path": cache.blob_path(&e.archive.hash),
                        })
                    })
                    .collect();
                print_json(&json!({
                    "dir": cache.dir(),
                    "max_size": cache.max_size(),
                    "total_size": cache.total_size(),
                    "entries": entries,
                }))?;
            } else {
                for e in cache.entries() {
                    println!(
                        "{}  {} bytes  from {}  ({})",
                        e.summary.package_ref(),
                        e.archive.size,
                        e.server,
                        e.fetched
                    );
                }
                println!(
                    "{} package(s), {} / {} bytes in {}",
                    cache.len(),
                    cache.total_size(),
                    cache.max_size(),
                    cache.dir().display()
                );
            }
        }
        CacheCommand::Clear { dry_run, json } => {
            let (n, bytes) = cache.clear(dry_run)?;
            if json {
                print_json(&json!({"removed": n, "bytes": bytes, "dry_run": dry_run}))?;
            } else if dry_run {
                println!("would remove {n} package(s), {bytes} bytes");
            } else {
                println!("removed {n} package(s), {bytes} bytes");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn normalize_url(url: &str) -> Result<String> {
    if url.contains("://") {
        return Ok(url.to_owned());
    }
    let p = Path::new(url);
    let abs = std::fs::canonicalize(p)
        .with_context(|| format!("`{url}` is neither a URL nor an existing folder"))?;
    Ok(library_client::folder_url(&abs))
}

pub fn servers(opts: &LibraryOpts, cmd: ServersCommand) -> Result<ExitCode> {
    let (path, mut config) = load_config(opts)?;
    match cmd {
        ServersCommand::Add {
            name,
            url,
            priority,
            trust_keys,
            token_env,
            disabled,
            dry_run,
        } => {
            let mut s = ServerConfig::new(name.clone(), normalize_url(&url)?);
            s.priority = priority;
            s.trust_keys = trust_keys;
            s.token_env = token_env;
            s.enabled = !disabled;
            let shown = s.url.clone();
            config.add_server(s)?;
            if dry_run {
                println!("would add server `{name}` ({shown}) to {}", path.display());
            } else {
                config.save(&path)?;
                println!("added server `{name}` ({shown}) to {}", path.display());
            }
        }
        ServersCommand::List { json } => {
            if json {
                print_json(&json!({
                    "config": path,
                    "offline": config.offline,
                    "servers": config.servers,
                }))?;
            } else {
                if config.servers.is_empty() {
                    println!("no server configured ({})", path.display());
                }
                let mut servers = config.servers.clone();
                servers.sort_by_key(|s| std::cmp::Reverse(s.priority));
                for s in servers {
                    println!(
                        "{}  {}  priority {}{}{}",
                        s.name,
                        s.url,
                        s.priority,
                        if s.trust_keys {
                            ", trusts its keys"
                        } else {
                            ""
                        },
                        if s.enabled { "" } else { ", disabled" }
                    );
                }
            }
        }
        ServersCommand::Remove { name, dry_run } => {
            let removed = config.remove_server(&name)?;
            if dry_run {
                println!("would remove server `{name}` ({})", removed.url);
            } else {
                config.save(&path)?;
                println!("removed server `{name}` ({})", removed.url);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn repo(cmd: RepoCommand) -> Result<ExitCode> {
    match cmd {
        RepoCommand::Add {
            dir,
            packages,
            name,
            dry_run,
            json,
        } => {
            let mut read = Vec::new();
            for p in &packages {
                let pkg = Package::read_path(p, &Limits::default())
                    .with_context(|| format!("reading {}", p.display()))?;
                if !pkg.verify_integrity().is_ok() {
                    bail!(
                        "{}: [files] does not match the content; run `cuvier hash` first",
                        p.display()
                    );
                }
                read.push(pkg);
            }
            // Tous les paquets sont vérifiés avant d'écrire quoi que ce soit : un seul
            // paquet non redistribuable refuse toute la commande (doc 06 §8).
            library_client::redistribution::check_redistributable(
                read.iter().map(|p| p.manifest()),
            )?;
            let repo = FolderRepository::create(&dir, &name, dry_run)?;
            let mut out = Vec::new();
            for pkg in &read {
                let (status, summary) = repo.add_package(pkg, dry_run)?;
                out.push((status, summary));
            }
            if json {
                let v: Vec<_> = out
                    .iter()
                    .map(|(st, s)| {
                        json!({"package": s.package_ref().to_string(), "status": st, "archive": s.archive})
                    })
                    .collect();
                print_json(&json!({"repository": dir, "dry_run": dry_run, "packages": v}))?;
            } else {
                for (st, s) in &out {
                    let verb = match (st, dry_run) {
                        (library_client::backend::AddStatus::AlreadyPresent, _) => {
                            "already present"
                        }
                        (_, true) => "would publish",
                        (_, false) => "published",
                    };
                    println!("{verb}: {} ({})", s.package_ref(), s.archive.hash);
                }
                if !dry_run {
                    println!(
                        "serve it with: cuvier servers add <name> {}",
                        library_client::folder_url(&std::fs::canonicalize(&dir)?)
                    );
                }
            }
        }
        RepoCommand::Key {
            dir,
            key,
            label,
            namespaces,
        } => {
            let repo = open_repo(&dir)?;
            let text = std::fs::read_to_string(&key)
                .with_context(|| format!("reading {}", key.display()))?;
            let k = PublicKey::from_text(&text)?;
            repo.add_key(&k, &label, namespaces)?;
            println!("listed key {} in {}", k.key_id(), dir.display());
        }
        RepoCommand::Revoke {
            dir,
            key_id,
            reason,
            comment,
        } => {
            if key_id.len() != 16 || !key_id.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("key id must be 16 hexadecimal digits");
            }
            if !["compromised", "superseded", "retired", "other"].contains(&reason.as_str()) {
                bail!("reason must be compromised, superseded, retired or other");
            }
            let repo = open_repo(&dir)?;
            repo.revoke_key(&key_id.to_ascii_lowercase(), &reason, &comment)?;
            println!("revoked key {key_id} in {}", dir.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn open_repo(dir: &Path) -> Result<FolderRepository> {
    if !dir.join(".well-known/cuvier.json").exists() {
        bail!(
            "{} is not a folder repository (run `cuvier repo add` first)",
            dir.display()
        );
    }
    Ok(FolderRepository::create(dir, "local", true)?)
}
