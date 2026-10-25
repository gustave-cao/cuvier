//! `cuvier` — command-line tool for Cuvier packages (`.cuvpkg`).
//!
//! Exit codes: `0` success, `1` check/verification failure (or refused download, package
//! not found, no library source answered), `2` usage, configuration or I/O error.

mod generators;
mod library;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use cuvier_qc::{AuthorTrust, Pipeline, Policy, QcInput, decide};
use cuvpkg::license::{LicenseExpr, Redistribution};
use cuvpkg::manifest::Source;
use cuvpkg::{Kind, Limits, Manifest, Package, PackageId, PublicKey, SigningKey, TrustStore};

#[derive(Parser)]
#[command(
    name = "cuvier",
    version,
    about = "Cuvier package tool: scaffold, pack, hash, check, sign, verify; library search, fetch, cache, servers; standard-part generators"
)]
struct Cli {
    #[command(flatten)]
    lib: library::LibraryOpts,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Part,
    ParametricFamily,
    Assembly,
    ElectricalDevice,
    Symbol,
    Material,
    Profile,
    Tool,
    HumanModel,
}

impl From<KindArg> for Kind {
    fn from(k: KindArg) -> Self {
        match k {
            KindArg::Part => Kind::Part,
            KindArg::ParametricFamily => Kind::ParametricFamily,
            KindArg::Assembly => Kind::Assembly,
            KindArg::ElectricalDevice => Kind::ElectricalDevice,
            KindArg::Symbol => Kind::Symbol,
            KindArg::Material => Kind::Material,
            KindArg::Profile => Kind::Profile,
            KindArg::Tool => Kind::Tool,
            KindArg::HumanModel => Kind::HumanModel,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum TrustArg {
    FirstPublication,
    Known,
    Trusted,
}

impl From<TrustArg> for AuthorTrust {
    fn from(t: TrustArg) -> Self {
        match t {
            TrustArg::FirstPublication => AuthorTrust::FirstPublication,
            TrustArg::Known => AuthorTrust::Known,
            TrustArg::Trusted => AuthorTrust::Trusted,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Create a new package directory with a manifest skeleton.
    Init {
        /// Target directory (must not exist or be empty).
        dir: PathBuf,
        /// Package kind.
        #[arg(long, value_enum)]
        kind: KindArg,
        /// Package id `server/namespace/name` (e.g. `local/me/bracket`).
        #[arg(long)]
        id: String,
        /// Semantic version.
        #[arg(long, default_value = "0.1.0")]
        version: String,
        /// French name.
        #[arg(long)]
        name_fr: Option<String>,
        /// English name.
        #[arg(long)]
        name_en: Option<String>,
        /// SPDX licence expression.
        #[arg(long, default_value = "CC0-1.0")]
        license: String,
        /// Author handle (repeatable).
        #[arg(long = "author")]
        authors: Vec<String>,
    },
    /// Pack a package directory into a deterministic archive.
    Pack {
        /// Package directory.
        dir: PathBuf,
        /// Output archive.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Extract an archive safely into a new directory.
    Unpack {
        /// Archive file.
        file: PathBuf,
        /// Output directory (must not exist or be empty).
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Compute BLAKE3 hashes of all files and write them to `[files]`.
    Hash {
        /// Package directory.
        dir: PathBuf,
    },
    /// Run the automatic quality-control pipeline.
    Check {
        /// Package directory or archive.
        path: PathBuf,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        /// Policy file (TOML); defaults to the built-in community policy.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Trusted public key file (repeatable), used to verify the signature.
        #[arg(long = "trust")]
        trust: Vec<PathBuf>,
        /// Record that a moderator reviewed the package (enables the gold tier).
        #[arg(long)]
        human_reviewed: bool,
        /// Also print the publication decision for an author of this trust level.
        #[arg(long, value_enum)]
        author_trust: Option<TrustArg>,
    },
    /// Generate an ed25519 key pair (`<prefix>.key` and `<prefix>.pub`).
    Keygen {
        /// Output prefix.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Sign a package directory or archive in place.
    Sign {
        /// Package directory or archive.
        path: PathBuf,
        /// Secret key file.
        #[arg(long)]
        key: PathBuf,
    },
    /// Verify integrity and signature of a package.
    Verify {
        /// Package directory or archive.
        path: PathBuf,
        /// Trusted public key file (repeatable).
        #[arg(long = "trust", required = true)]
        trust: Vec<PathBuf>,
    },
    /// Federated search over the cache and every configured library server.
    Search(library::SearchArgs),
    /// Download, verify (hash, integrity, signature, revocations) and cache a package.
    Fetch(library::FetchArgs),
    /// Inspect or clear the local package cache.
    Cache {
        #[command(subcommand)]
        command: library::CacheCommand,
    },
    /// Manage the configured library servers.
    Servers {
        #[command(subcommand)]
        command: library::ServersCommand,
    },
    /// Generate standard parts (`cuvier gen list`, `cuvier gen iso4762 --size M6 --length 20 -o out/`).
    Gen(generators::GenArgs),
    /// Maintain a folder repository (static library served by a `file://` URL).
    Repo {
        #[command(subcommand)]
        command: library::RepoCommand,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli.lib, cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            // Code stable et paramètres (ADR-0021) pour les scripts et l'interface.
            if let Some(le) = e.downcast_ref::<library_client::Error>()
                && le.code() != "generic"
            {
                eprintln!(
                    "code: {} {}",
                    le.code(),
                    serde_json::Value::Object(le.params())
                );
            }
            ExitCode::from(library::exit_code_for(&e).unwrap_or(2))
        }
    }
}

fn run(lib: &library::LibraryOpts, command: Command) -> Result<ExitCode> {
    match command {
        Command::Search(a) => library::search(lib, a),
        Command::Fetch(a) => library::fetch(lib, a),
        Command::Cache { command } => library::cache(lib, command),
        Command::Servers { command } => library::servers(lib, command),
        Command::Repo { command } => library::repo(command),
        Command::Gen(a) => generators::run(a),
        Command::Init {
            dir,
            kind,
            id,
            version,
            name_fr,
            name_en,
            license,
            authors,
        } => init(
            &dir,
            kind.into(),
            &id,
            &version,
            name_fr,
            name_en,
            &license,
            authors,
        ),
        Command::Pack { dir, output } => pack(&dir, &output),
        Command::Unpack { file, output } => {
            let p =
                Package::read_zip(&file).with_context(|| format!("reading {}", file.display()))?;
            p.write_dir(&output)?;
            println!(
                "unpacked {} into {}",
                p.manifest().package_ref(),
                output.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Hash { dir } => {
            let mut p =
                Package::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?;
            let had_signature = p.signature_text().is_some();
            let hashes = p.update_file_hashes()?;
            p.write_metadata_to_dir(&dir)?;
            println!("hashed {} file(s)", hashes.len());
            if had_signature {
                println!("note: the previous SIGNATURE was removed; sign again with `cuvier sign`");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Check {
            path,
            json,
            policy,
            trust,
            human_reviewed,
            author_trust,
        } => check(
            &path,
            json,
            policy.as_deref(),
            &trust,
            human_reviewed,
            author_trust,
        ),
        Command::Keygen { output } => keygen(&output),
        Command::Sign { path, key } => sign(&path, &key),
        Command::Verify { path, trust } => verify(&path, &trust),
    }
}

#[allow(clippy::too_many_arguments)]
fn init(
    dir: &Path,
    kind: Kind,
    id: &str,
    version: &str,
    name_fr: Option<String>,
    name_en: Option<String>,
    license: &str,
    authors: Vec<String>,
) -> Result<ExitCode> {
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        bail!("{} exists and is not empty", dir.display());
    }
    let id = PackageId::parse(id)?;
    let version = semver::Version::parse(version).context("invalid version")?;
    let expr = LicenseExpr::parse(license)?;
    let mut m = Manifest::new(id.clone(), version, kind);
    m.package
        .name
        .insert("fr".into(), name_fr.unwrap_or_else(|| id.name().to_owned()));
    m.package
        .name
        .insert("en".into(), name_en.unwrap_or_else(|| id.name().to_owned()));
    m.license.spdx = expr.to_string();
    m.license.redistributable = expr.redistribution() == Redistribution::Allowed;
    m.provenance.source = Source::Contributed;
    m.provenance.authors = authors;
    let folders: &[&str] = match kind {
        Kind::Part | Kind::Assembly | Kind::Profile => &["geometry", "thumbnails", "docs"],
        Kind::ParametricFamily => &["geometry", "family", "thumbnails", "docs"],
        Kind::ElectricalDevice => &["geometry", "electrical", "drawings", "thumbnails", "docs"],
        Kind::Symbol => &["electrical"],
        Kind::Material => &["material", "docs"],
        Kind::Tool => &["geometry", "tool", "thumbnails", "docs"],
        Kind::HumanModel => &["human", "docs"],
    };
    std::fs::create_dir_all(dir)?;
    for f in folders {
        std::fs::create_dir_all(dir.join(f))?;
    }
    let text = format!(
        "# Cuvier package manifest — see docs/06-BIBLIOTHEQUE-COMPOSANTS.md §3.\n\
         # Add classification paths, then run `cuvier hash` and `cuvier check`.\n{}",
        m.to_toml()?
    );
    std::fs::write(dir.join(cuvpkg::MANIFEST_FILE), text)?;
    println!(
        "created {} package {} in {}",
        kind,
        m.package_ref(),
        dir.display()
    );
    Ok(ExitCode::SUCCESS)
}

fn pack(dir: &Path, output: &Path) -> Result<ExitCode> {
    let p = Package::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    let integrity = p.verify_integrity();
    if !integrity.is_ok() {
        for problem in integrity.problems() {
            eprintln!("  {problem}");
        }
        bail!("[files] does not match the content; run `cuvier hash` first");
    }
    p.write_zip(output)?;
    println!(
        "packed {} → {} (content {})",
        p.manifest().package_ref(),
        output.display(),
        p.content_hash()?
    );
    Ok(ExitCode::SUCCESS)
}

fn load_trust(files: &[PathBuf]) -> Result<TrustStore> {
    let mut store = TrustStore::new();
    for f in files {
        let text =
            std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        let key =
            PublicKey::from_text(&text).with_context(|| format!("parsing {}", f.display()))?;
        store.add(key, f.display().to_string());
    }
    Ok(store)
}

fn check(
    path: &Path,
    json: bool,
    policy: Option<&Path>,
    trust: &[PathBuf],
    human_reviewed: bool,
    author_trust: Option<TrustArg>,
) -> Result<ExitCode> {
    let policy = match policy {
        Some(f) => Policy::from_toml(
            &std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?,
        )?,
        None => Policy::default(),
    };
    let mut input = QcInput::from_path(path, &policy.limits).with_human_review(human_reviewed);
    if !trust.is_empty() {
        input = input.with_trust(load_trust(trust)?);
    }
    let pipeline = Pipeline::new(policy);
    let report = pipeline.run(&input);
    let decision = author_trust.map(|t| decide(&report, t.into(), pipeline.policy()));
    if json {
        let mut value = serde_json::to_value(&report)?;
        if let (Some(d), Some(obj)) = (&decision, value.as_object_mut()) {
            obj.insert("decision".into(), serde_json::to_value(d)?);
        }
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print!("{}", report.to_text());
        if let Some(d) = &decision {
            println!("decision: {}", d.state);
            for r in &d.reasons {
                println!("  - {r}");
            }
        }
    }
    Ok(if report.blocked {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn keygen(prefix: &Path) -> Result<ExitCode> {
    let secret = prefix.with_extension("key");
    let public = prefix.with_extension("pub");
    for f in [&secret, &public] {
        if f.exists() {
            bail!("{} already exists", f.display());
        }
    }
    let key = SigningKey::generate()?;
    write_secret(&secret, &format!("{}\n", key.to_text()))?;
    std::fs::write(&public, format!("{}\n", key.public_key().to_text()))?;
    println!(
        "key id {}\nsecret: {}\npublic: {}",
        key.public_key().key_id(),
        secret.display(),
        public.display()
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(unix)]
fn write_secret(path: &Path, text: &str) -> Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(not(unix))]
fn write_secret(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text)?;
    Ok(())
}

fn sign(path: &Path, key_file: &Path) -> Result<ExitCode> {
    let key = SigningKey::from_text(
        &std::fs::read_to_string(key_file)
            .with_context(|| format!("reading {}", key_file.display()))?,
    )?;
    let mut p = Package::read_path(path, &Limits::default())
        .with_context(|| format!("reading {}", path.display()))?;
    if !p.verify_integrity().is_ok() {
        bail!("[files] does not match the content; run `cuvier hash` first");
    }
    let sig = p.sign(&key)?;
    if path.is_dir() {
        p.write_metadata_to_dir(path)?;
    } else {
        p.write_zip(path)?;
    }
    println!(
        "signed {} with key {}",
        p.manifest().package_ref(),
        sig.key_id
    );
    Ok(ExitCode::SUCCESS)
}

fn verify(path: &Path, trust: &[PathBuf]) -> Result<ExitCode> {
    let store = load_trust(trust)?;
    let p = Package::read_path(path, &Limits::default())
        .with_context(|| format!("reading {}", path.display()))?;
    let integrity = p.verify_integrity();
    let mut ok = true;
    if integrity.is_ok() {
        println!("integrity: ok ({} file(s))", p.files().len());
    } else {
        ok = false;
        println!("integrity: FAILED");
        for problem in integrity.problems() {
            println!("  {problem}");
        }
    }
    match store.verify_package(&p) {
        Ok(v) => println!("signature: ok (key {}, {})", v.key_id, v.label),
        Err(e) => {
            ok = false;
            println!("signature: FAILED ({e})");
        }
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
