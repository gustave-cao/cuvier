# cuvier

Format `cuvpkg`, client multi-serveurs, pipeline QC, serveur fédéré, moissonneurs, connecteurs client.

- Licence prévue : Apache-2.0 (client, cuvpkg, qc) / AGPL-3.0 envisagé (serveur)
- Spécification : voir `docs/06-BIBLIOTHEQUE-COMPOSANTS.md`
- Statut : format `cuvpkg`, pipeline QC, client de bibliothèque (`library-client`) et CLI implémentés (v0.1) ;
  serveur (ADR-0006 en attente), moissonneurs et panneau UI à venir
- Protocole : `gustave-spec/library/protocol.md` + `protocol-v0.1.openapi.yaml` (**brouillon à valider par un humain**)

## Contenu du workspace (v0.1)

| Crate | Rôle |
|---|---|
| `cuvpkg` | Format de paquet : manifeste `cuvpkg.toml` (serde/TOML), paquet en dossier ou archive zip **déterministe**, extraction sûre (chemins, liens symboliques, doublons, bombes zip, extensions autorisées par dossier), intégrité BLAKE3 (`[files]`), signatures ed25519 (`SIGNATURE`, magasin de confiance), identifiants `serveur/espace/nom@version`, table SPDX intégrée. |
| `cuvier-qc` | Pipeline de contrôle qualité partagé client/serveur (doc 06 §6) : trait `Check` enfichable, contrôles sans noyau CAO, score et niveau (`bronze`/`silver`/`gold`), rapport JSON + texte, `Policy` configurable, fonction de décision de publication (machine à états). |
| `library-client` | Client de bibliothèque fédérée : configuration multi-serveurs (TOML), cache local adressé par contenu (BLAKE3, limite de taille avec éviction LRU, intégrité vérifiée à chaque lecture), recherche fédérée (tous les serveurs en parallèle, délai par serveur, fusion par `id@version`, classement pertinence × qualité × priorité), téléchargement vérifié (hash de l'archive, identité, `[files]`, signature ed25519, révocations), mode hors ligne, mandataires (`HTTPS_PROXY`, `NO_PROXY`…). Transports : HTTP(S) (ureq + rustls/ring, racines du système, sans OpenSSL) et dossier statique (`file://`). |
| `cuvier-cli` | Binaire `cuvier` : `init`, `pack`, `unpack`, `hash`, `check`, `keygen`, `sign`, `verify` ; bibliothèque : `search`, `fetch`, `cache ls/clear`, `servers add/list/remove`, `repo add/key/revoke`. |

### Exemple

```sh
cuvier init equerre --kind part --id local/moi/equerre --name-fr "Équerre" --name-en "Bracket" --license CC-BY-4.0 --author @moi
cp model.step equerre/geometry/model.step
cuvier hash equerre            # remplit [files] (les commentaires du manifeste sont conservés)
cuvier check equerre           # code de sortie 1 si un contrôle bloquant échoue ; --json pour la machine
cuvier pack equerre -o equerre.cuvpkg
cuvier keygen -o moi && cuvier sign equerre.cuvpkg --key moi.key
cuvier verify equerre.cuvpkg --trust moi.pub
```

### Bibliothèque : serveurs, recherche, téléchargement

```sh
cuvier repo add ./ma-biblio equerre.cuvpkg      # dossier servi en file:// (créé si besoin)
cuvier repo key ./ma-biblio moi.pub --label moi # liste la clé dans v1/keys.json
cuvier servers add perso ./ma-biblio --priority 80
cuvier servers add communaute https://library.example.org --trust-keys
cuvier search équerre --json                    # cache + tous les serveurs, en parallèle
cuvier fetch local/moi/equerre --trust moi.pub -o equerre.cuvpkg
cuvier fetch local/moi/equerre@0.1.0 --offline  # cache seul
cuvier cache ls ; cuvier cache clear --dry-run
```

- Configuration : `--config`, sinon `$CUVIER_CONFIG`, sinon `~/.config/cuvier/client.toml`
  (`%APPDATA%\cuvier\client.toml`) ; cache : `[cache] dir`, `$CUVIER_CACHE_DIR` ou
  `~/.cache/cuvier`. Format détaillé dans la rustdoc de `library_client::config`.
- Confiance : clés locales (`[[trust.keys]]`, `--trust`) ; clés listées par un serveur
  seulement avec `--trust-keys` (et dans leurs `namespaces`) ; révocations de **tous** les
  serveurs configurés appliquées, y compris aux paquets déjà en cache et hors ligne
  (dernière liste reçue conservée). Paquets non signés refusés sauf `--allow-unsigned`.
- `--dry-run` (`fetch`, `cache clear`, `servers add/remove`, `repo add`) : rien n'est écrit.
- Codes de sortie : `0` succès ; `1` paquet refusé (hash, signature, révocation, identité),
  introuvable, absent du cache hors ligne, ou aucun serveur n'a répondu ; `2` usage,
  configuration ou E/S (mêmes conventions que `gustave`).

Dépendances ajoutées (licences vérifiées par `cargo deny check licenses`) : `ureq` 3
(MIT/Apache-2.0) sans fonctionnalités par défaut, `rustls` 0.23 avec `ring`
(Apache-2.0 AND ISC), `rustls-native-certs` (Apache-2.0/ISC/MIT ; `openssl-probe` ne fait
que chercher les chemins des certificats, pas de lien avec OpenSSL) ; en test seulement,
`tiny_http` 0.12 (MIT/Apache-2.0, déjà utilisé par `gustave-mcp`) pour le serveur HTTP
simulé. `rustls-platform-verifier` est évité : il tire `webpki-root-certs`
(CDLA-Permissive-2.0, absente de `deny.toml`).

### Conventions de disposition

Dossiers et extensions autorisés : `geometry/` (step, stp, glb, gltf, bin, stl, 3mf, gustave),
`electrical/` (toml, json, ksym, csym, svg), `drawings/` (dxf, svg), `docs/` (pdf, md, txt),
`thumbnails/` (webp, png), `family/` (wasm, toml, csv, json), `tool/` (toml, json),
`human/` (toml, json, csv), `material/` (toml, json). À la racine : `cuvpkg.toml`,
`SIGNATURE`, `README.md`, `LICENSE*`, `NOTICE*`, `CHANGELOG.md`.

Fichiers requis par type : `part`/`assembly` → `geometry/model.step` ; `electrical-device` →
`electrical/terminals.toml` + `electrical/symbol.*` ; `tool` → géométrie + enveloppe
(`tool/envelope.toml` ou `geometry/envelope.*`) ; `human-model` → `human/model.toml` ;
`material` → `material/properties.toml` (détails dans la rustdoc de `cuvier-qc`).

### Limites connues

- Le contrôle STEP est purement textuel (enveloppe ISO 10303-21) : la validité géométrique,
  les conventions d'orientation et le hash géométrique nécessitent le noyau CAO.
- Les expressions SPDX sont simples (`OR` ou `AND`, `WITH` ; pas de parenthèses).
- Archives zip64 refusées (inutile aux tailles autorisées).
- Client de bibliothèque : pas de serveur réel (ADR-0006) ; le protocole v0.1 et l'ajout
  « révocation de clés / `namespaces` » (v0.2 proposé) restent à valider ; le cache est
  prévu pour un seul processus à la fois (pas de verrou) ; les filtres paramétriques
  (`param[d]=M6`) sont transmis aux serveurs HTTP mais ignorés par le dossier statique et
  le cache ; pas de reprise de téléchargement interrompu ; pas d'épinglage de composants
  ni de « pack projet » ; dédoublonnage par `id@version` (pas encore par hash géométrique
  ni référence fabricant) ; la liste de clés d'un serveur n'est pas signée.
