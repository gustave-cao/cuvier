//! Redistribution guard: a package marked `redistributable = false` (or downloaded by a
//! client connector) never leaves the user's machine.
//!
//! Conception (français) : toute sortie qui remet des paquets à un tiers — dépôt de
//! bibliothèque (`FolderRepository::add_package`, `cuvier repo add`), futur « pack projet »
//! (doc 06 §5), `.gustave` partagé qui embarque ses composants — appelle
//! [`check_redistributable`] sur **tous** les paquets avant d'écrire quoi que ce soit.
//! Envoyer un fichier à un collègue revient à redistribuer (rapport « Bibliothèque Cuvier à
//! grande échelle », doc 05 §3) : l'export est **refusé**, pas seulement signalé. L'erreur
//! porte un code stable (ADR-0021) et la liste des paquets en cause avec leur provenance,
//! pour que l'interface dise lesquels retirer ou remplacer. Sortie propre prévue mais pas
//! encore implémentée : exporter le composant comme référence externe (`id@version` et
//! source), que le destinataire récupère avec son propre compte.

use cuvpkg::Manifest;
use serde::Serialize;

use crate::error::{Error, Result};

/// Stable code of [`Error::NotRedistributable`] (ADR-0021). Parameters: `packages`
/// (`id@version` of each refused package, in input order) and `sources` (provenance of
/// each, same order: `connector:<id>`, `contributed`…).
pub const NOT_REDISTRIBUTABLE: &str = "library.not_redistributable";

/// A package that may not be redistributed, with where it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blocked {
    /// Package reference (`id@version`).
    pub package: String,
    /// Provenance (`[provenance] source`, e.g. `connector:vendor-portal`).
    pub source: String,
    /// SPDX licence expression of the package.
    pub license: String,
}

/// Whether a package may leave the user's machine: `redistributable = true` and an origin
/// that is not a client connector.
pub fn is_redistributable(manifest: &Manifest) -> bool {
    manifest.license.redistributable && manifest.provenance.source.is_publishable()
}

/// Checks that every package may be redistributed; otherwise returns
/// [`Error::NotRedistributable`] listing all the offending packages (not only the first).
pub fn check_redistributable<'a>(manifests: impl IntoIterator<Item = &'a Manifest>) -> Result<()> {
    let blocked: Vec<Blocked> = manifests
        .into_iter()
        .filter(|m| !is_redistributable(m))
        .map(|m| Blocked {
            package: m.package_ref().to_string(),
            source: m.provenance.source.to_string(),
            license: m.license.spdx.clone(),
        })
        .collect();
    if blocked.is_empty() {
        Ok(())
    } else {
        Err(Error::NotRedistributable { blocked })
    }
}
