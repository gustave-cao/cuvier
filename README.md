# cuvier

Format `cuvpkg`, client multi-serveurs, pipeline QC, serveur fédéré, moissonneurs, connecteurs client.

- Licence prévue : Apache-2.0 (client, cuvpkg, qc) / AGPL-3.0 envisagé (serveur)
- Spécification : voir `docs/06-BIBLIOTHEQUE-COMPOSANTS.md`
- Statut : format `cuvpkg`, pipeline QC et CLI implémentés (v0.1) ; client, serveur, moissonneurs à venir

## Contenu du workspace (v0.1)

| Crate | Rôle |
|---|---|
| `cuvpkg` | Format de paquet : manifeste `cuvpkg.toml` (serde/TOML), paquet en dossier ou archive zip **déterministe**, extraction sûre (chemins, liens symboliques, doublons, bombes zip, extensions autorisées par dossier), intégrité BLAKE3 (`[files]`), signatures ed25519 (`SIGNATURE`, magasin de confiance), identifiants `serveur/espace/nom@version`, table SPDX intégrée. |
| `cuvier-qc` | Pipeline de contrôle qualité partagé client/serveur (doc 06 §6) : trait `Check` enfichable, contrôles sans noyau CAO, score et niveau (`bronze`/`silver`/`gold`), rapport JSON + texte, `Policy` configurable, fonction de décision de publication (machine à états). |
| `cuvier-cli` | Binaire `cuvier` : `init`, `pack`, `unpack`, `hash`, `check`, `keygen`, `sign`, `verify`. |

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
- Le format exact de `SIGNATURE` et le condensat signé doivent encore être consignés dans
  `gustave-spec/library/cuvpkg.md`.
