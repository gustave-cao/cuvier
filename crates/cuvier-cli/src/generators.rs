//! `cuvier gen`: standard-part generators (`cuvier-gen`).
//!
//! Conception (français) : `cuvier gen list` décrit les familles ; `cuvier gen <famille>`
//! génère une taille (`--size`, `--length`) ou tout le catalogue (`--all`, filtrable par
//! `--size` / `--length`), contrôle chaque paquet avec le pipeline QC, le signe
//! éventuellement (`--key`) puis l'écrit en archives dans `-o DOSSIER` et/ou le publie dans
//! un dépôt dossier (`--repo`, servi en `file://`). `--dry-run` génère et contrôle en
//! mémoire sans rien écrire.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::Args;
use cuvier_gen::{Family, FamilyId, GenOptions, LengthKind, Request, generate, num_mm};
use cuvier_qc::{Pipeline, Policy, QcInput};
use cuvpkg::{Limits, Package, SigningKey, TrustStore};
use library_client::backend::{AddStatus, FolderRepository};
use serde_json::json;

/// Arguments of `cuvier gen`.
#[derive(Args)]
pub struct GenArgs {
    /// Family id (see `cuvier gen list`), or `list`.
    pub family: String,
    /// Size designation (`M6`, `6204`, `TH35-7.5`); with `--all`, a filter.
    #[arg(long)]
    pub size: Option<String>,
    /// Length in mm (screws, rails); with `--all`, a filter.
    #[arg(long)]
    pub length: Option<f64>,
    /// Generate the whole catalogue of the family (every size × catalogue length).
    #[arg(long)]
    pub all: bool,
    /// Write the packages into this directory (archives `<family>-<name>.cuvpkg`).
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// With `-o`: write unpacked package directories instead of archives.
    #[arg(long)]
    pub unpacked: bool,
    /// Publish the packages into this folder repository (created if needed).
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// Server name written in the discovery document of a new repository.
    #[arg(long, default_value = "local")]
    pub repo_name: String,
    /// Secret key file used to sign every package.
    #[arg(long)]
    pub key: Option<PathBuf>,
    /// SPDX licence of the packages (default per ADR-0004).
    #[arg(long, default_value = cuvier_gen::DEFAULT_LICENSE)]
    pub license: String,
    /// Server (authority) part of the package ids.
    #[arg(long, default_value = "gustave-cad.org")]
    pub server: String,
    /// Chordal tolerance of curved faces (mm).
    #[arg(long, default_value_t = cuvier_gen::geometry::DEFAULT_CHORDAL_TOLERANCE)]
    pub tolerance: f64,
    /// Generate and check only: nothing is written.
    #[arg(long)]
    pub dry_run: bool,
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

/// Runs `cuvier gen`.
pub fn run(a: GenArgs) -> Result<ExitCode> {
    if a.family == "list" {
        return list(a.json);
    }
    let family = cuvier_gen::family(&a.family)?;
    let requests = requests(&family, &a)?;
    if !a.dry_run && a.output.is_none() && a.repo.is_none() {
        bail!("nothing to do: give `-o DIR` and/or `--repo DIR` (or `--dry-run`)");
    }
    if a.unpacked && a.output.is_none() {
        bail!("`--unpacked` needs `-o DIR`");
    }
    let key = match &a.key {
        Some(path) => Some(SigningKey::from_text(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?,
        )?),
        None => None,
    };
    let mut trust = TrustStore::new();
    if let Some(k) = &key {
        trust.add(k.public_key(), "generator key");
    }
    let opts = GenOptions {
        server: a.server.clone(),
        license: a.license.clone(),
        chordal_tolerance: a.tolerance,
        ..GenOptions::default()
    };
    let repo = match &a.repo {
        Some(dir) => Some(FolderRepository::create(dir, &a.repo_name, a.dry_run)?),
        None => None,
    };
    if let (Some(dir), false) = (&a.output, a.dry_run) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let pipeline = Pipeline::new(Policy::default());
    let mut rows = Vec::new();
    let mut refused = 0usize;
    for r in &requests {
        let mut g = generate(&family, r, &opts)
            .with_context(|| format!("{} {}", family.id(), describe(r)))?;
        if let Some(k) = &key {
            g.package.sign(k)?;
        }
        let mut input = QcInput::from_package(g.package.clone());
        if key.is_some() {
            input = input.with_trust(trust.clone());
        }
        let report = pipeline.run(&input);
        let pref = g.package.manifest().package_ref().to_string();
        if report.blocked {
            refused += 1;
            eprintln!("refused by QC: {pref}\n{}", report.to_text());
            rows.push(json!({"package": pref, "status": "refused", "tier": report.tier.to_string(), "score": report.score}));
            continue;
        }
        let mut written = None;
        if let Some(dir) = &a.output {
            let path = if a.unpacked {
                dir.join(g.file_name().trim_end_matches(".cuvpkg"))
            } else {
                dir.join(g.file_name())
            };
            if !a.dry_run {
                write_package(&g.package, &path, a.unpacked)?;
            }
            written = Some(path);
        }
        let mut published = None;
        if let Some(repo) = &repo {
            let (status, _summary) = repo.add_package(&g.package, a.dry_run)?;
            published = Some(match status {
                AddStatus::AlreadyPresent => "already present",
                _ if a.dry_run => "would publish",
                _ => "published",
            });
        }
        rows.push(json!({
            "package": pref,
            "status": if a.dry_run { "dry-run" } else { "generated" },
            "file": written.as_ref().map(|p| p.display().to_string()),
            "repository": published,
            "tier": report.tier.to_string(),
            "score": report.score,
            "signed": key.is_some(),
            "volume_mm3": (g.part.solid.mesh().volume() * 1000.0).round() / 1000.0,
            "step_faces": g.step.faces,
        }));
        if !a.json {
            let what = match (&written, a.dry_run) {
                (Some(p), true) => format!(" -> {} (dry run)", p.display()),
                (Some(p), false) => format!(" -> {}", p.display()),
                (None, _) => String::new(),
            };
            let repo_note = published
                .map(|s| format!(" [repo: {s}]"))
                .unwrap_or_default();
            println!(
                "{pref}{what}{repo_note} (QC {} {}{})",
                report.tier,
                report.score,
                if key.is_some() { ", signed" } else { "" }
            );
        }
    }
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "family": family.id().as_str(),
                "dry_run": a.dry_run,
                "count": rows.len(),
                "refused": refused,
                "packages": rows,
            }))?
        );
    } else {
        println!(
            "{} package(s){}{}",
            requests.len() - refused,
            if a.dry_run {
                " checked (dry run, nothing written)"
            } else {
                " generated"
            },
            if refused > 0 {
                format!(", {refused} refused by QC")
            } else {
                String::new()
            }
        );
        if let (Some(dir), false) = (&a.repo, a.dry_run) {
            if let Some(kf) = &a.key {
                println!(
                    "list the public key with: cuvier repo key {} {}",
                    dir.display(),
                    kf.with_extension("pub").display()
                );
            }
        }
    }
    Ok(if refused > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn describe(r: &Request) -> String {
    match r.length {
        Some(l) => format!("{} L={} mm", r.size, num_mm(l)),
        None => r.size.clone(),
    }
}

fn requests(family: &Family, a: &GenArgs) -> Result<Vec<Request>> {
    if a.all {
        let all = family.catalogue()?;
        let out: Vec<Request> = all
            .into_iter()
            .filter(|r| {
                a.size
                    .as_ref()
                    .is_none_or(|s| r.size.eq_ignore_ascii_case(s))
            })
            .filter(|r| {
                a.length
                    .is_none_or(|l| r.length.is_some_and(|x| (x - l).abs() < 1e-9))
            })
            .collect();
        if out.is_empty() {
            bail!(
                "no catalogue entry of `{}` matches the filters",
                family.id()
            );
        }
        return Ok(out);
    }
    let Some(size) = &a.size else {
        bail!(
            "give `--size` (or `--all`); sizes: {}",
            family.table().sizes().join(", ")
        );
    };
    Ok(vec![Request {
        size: size.clone(),
        length: a.length,
    }])
}

fn write_package(p: &Package, path: &Path, unpacked: bool) -> Result<()> {
    if !unpacked {
        return p
            .write_zip(path)
            .with_context(|| format!("writing {}", path.display()));
    }
    if path.exists() {
        // Deterministic output: an identical existing directory is left as is.
        let existing = Package::read_dir_with_limits(path, &Limits::default())
            .with_context(|| format!("reading {}", path.display()))?;
        if existing.to_zip_bytes()? == p.to_zip_bytes()? {
            return Ok(());
        }
        bail!("{} exists with different content", path.display());
    }
    p.write_dir(path)
        .with_context(|| format!("writing {}", path.display()))
}

fn list(as_json: bool) -> Result<ExitCode> {
    let mut out = Vec::new();
    for id in FamilyId::ALL {
        let f = Family::load(id)?;
        let t = &f.table().table;
        let length = match id.length_kind() {
            LengthKind::None => "none",
            LengthKind::Screw => "screw length under head (mm)",
            LengthKind::Rail => "rail length (mm)",
        };
        out.push(json!({
            "family": id.as_str(),
            "title": id.title_en(),
            "sizes": f.table().sizes(),
            "length": length,
            "catalogue": f.catalogue()?.len(),
            "table_revision": t.revision,
            "sources": f.table().sources.iter().map(|s| s.url.clone()).collect::<Vec<_>>(),
        }));
        if !as_json {
            println!("{:<12} {}", id.as_str(), id.title_en());
            println!("             sizes: {}", f.table().sizes().join(", "));
            println!(
                "             length: {length}; catalogue (--all): {} package(s); table rev. {}, {} source(s)",
                f.catalogue()?.len(),
                t.revision,
                f.table().sources.len()
            );
        }
    }
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "families": out }))?
        );
    }
    Ok(ExitCode::SUCCESS)
}
