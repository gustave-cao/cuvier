# Provenance des tables de dimensions de `cuvier-gen`

> Licence de ce document : CC-BY-4.0. Statut : **tables compilées avec l'aide d'un agent IA,
> revue humaine à faire** (d'où `provenance.ai_assisted = true` dans les paquets générés).

## Règles suivies (doc 05 §3, doc 06 §7)

- Les dimensions normalisées sont des **faits** ; nous ne reproduisons ni le texte, ni les
  tableaux, ni les figures des normes ISO/DIN/EN (documents payants), ni la mise en page
  d'un catalogue.
- Chaque table est **constituée par nos soins** : uniquement les quelques colonnes
  nécessaires au modèle simplifié, pour les tailles préférentielles M3–M24 (ou 6000–6010),
  à partir de pages publiques consultées ponctuellement (pas d'extraction en masse d'une
  base tierce).
- Chaque valeur est **recoupée entre au moins deux sources publiques** ; les écarts sont
  consignés ci-dessous et dans le champ `note` de la ligne concernée.
- Chaque fichier `data/*.toml` porte ses sources (`[[sources]]`, URL citable, date de
  consultation, colonnes établies) et chaque ligne la liste des sources qui la confirment
  (`source = [...]`). Les paquets générés recopient ces informations dans
  `family/generator.toml` et `[provenance] upstream_url`.
- Toute modification d'une valeur incrémente `revision` dans la table **et** la version du
  crate (la version des paquets en dérive ; les versions publiées sont immuables).

Date de consultation de toutes les sources : 2026-10-17.

## Tables

### `data/iso4762.toml` — vis CHC, style ISO 4762 / DIN 912

Colonnes : `d`, `pitch` (pas gros), `dk` (diamètre de tête max, tête lisse), `k` (hauteur
de tête max), `s` (six pans creux nominal), `t` (profondeur mini). Tailles : M3, M4, M5,
M6, M8, M10, M12, M16, M20, M24 (M14 non préférentielle, omise).

| Source | URL | Colonnes |
|---|---|---|
| fasten.it, fiche DIN EN ISO 4762 | <https://fasten.it/norms/norm/din_en_iso_4762> | pitch, dk, k, s, t |
| torqbolt.com, DIN 912 | <https://torqbolt.com/din-912-socket-cap-screws-with-serration-dimensions-standards-specifications> | pitch, dk, k, s, t |
| Engineers Edge, ISO 4762 | <https://engineersedge.com/iso_socket_head_screw.htm> | pitch, dk, k |

Recoupement : les trois sources concordent sur toutes les valeurs retenues. Engineers Edge
donne la largeur du six pans en valeur **max** (ex. 5,14 pour M6) et pas `t` ; cohérent
avec `s` nominal.

### `data/iso4017.toml` — vis à tête hexagonale, style ISO 4017

Colonnes : `d`, `pitch`, `s` (surplat nominal), `k` (hauteur de tête nominale).

| Source | URL | Colonnes |
|---|---|---|
| fasten.it, fiche DIN EN ISO 4017 | <https://fasten.it/norms/norm/din_en_iso_4017> | pitch, s, k |
| Engineers Edge, ISO 4014/4017 | <https://engineersedge.com/iso_hex_head_screw.htm> | pitch, s |
| Wikipedia (en), « ISO metric screw thread » | <https://en.wikipedia.org/wiki/ISO_metric_screw_thread> | pitch, s (M3–M16) |

Écarts : Engineers Edge donne `k` **max** (2,125 ; 2,925 ; 3,65 ; 4,15 ; 5,45 ; 6,58 ;
7,68 ; 10,18 ; 12,715 ; 15,215) = `k` nominal + tolérance : cohérent, non utilisé. Le
tableau Wikipedia est mal structuré pour M20/M24 : non utilisé pour ces tailles. Rappel :
`s` vaut 16 / 18 pour M10 / M12 en ISO, 17 / 19 dans l'ancienne DIN 933.

### `data/iso4032.toml` — écrou hexagonal, style ISO 4032

Colonnes : `d`, `pitch`, `s` (surplat nominal), `m` (hauteur max).

| Source | URL | Colonnes |
|---|---|---|
| torqbolt.com, ISO 4032 | <https://torqbolt.com/iso-4032-hexagon-nuts-dimensions-standards-specifications> | s, m |
| Engineers Edge, BS EN ISO 4032:2001 | <https://www.engineersedge.com/hardware/bs_en_iso_4032_hexagon_nuts__14571.htm> | s, m |
| fasten.it, fiche DIN EN ISO 4032 | <https://fasten.it/norms/norm/din_en_iso_4032> | pitch, s, m |

**Écarts signalés** : fasten.it (présentée comme édition 04-2013) donne `m` max = 5 pour
M6 et 19 pour M24 ; torqbolt et Engineers Edge donnent 5,2 et 21,5. Valeurs retenues :
**5,2 et 21,5** (deux sources concordantes). À trancher par une revue humaine sur la norme
en vigueur.

### `data/iso7089.toml` — rondelle plate, style ISO 7089

Colonnes : `d` (vis associée), `d1` (intérieur mini), `d2` (extérieur max), `h` (épaisseur
nominale).

| Source | URL | Colonnes |
|---|---|---|
| fasten.it, fiche DIN EN ISO 7089 | <https://fasten.it/norms/norm/din_en_iso_7089> | d1, d2, h |
| torqbolt.com, ISO 7089 200HV | <https://torqbolt.com/iso-7089-flat-washers-200hv-dimensions-standards-specifications> | d1, d2, h |

Recoupement : concordance totale. Ne pas confondre avec ISO 4320 / ISO 7090 (autres
valeurs).

### `data/en60715.toml` — rail chapeau 35 × 7,5, style EN 60715 (non perforé)

Colonnes : `w` = 35 (largeur totale), `wh` = 27 (largeur extérieure de la partie en
chapeau), `h` = 7,5, `t` = 1 (épaisseur).

| Source | URL | Colonnes |
|---|---|---|
| American Electrical, fiche « DIN Rail Steel » (dessin coté) | <https://www.americanelectrical.com/Asset/DIN%20Rail%20specs.pdf> | w, wh, h |
| VIOX, rail TH35-7.5 inox | <https://viox.com/lo/ສິນຄ້າ/th-35-7-5mm-top-hat-stainless-steel-din-rail/> | w, h, t |
| PayaPress, « TS35 DIN Rail Explained » | <https://payapress.com/ts35-din-rail-explained/> | w, wh, h, t |
| Wikipedia (en), « DIN rail » | <https://en.wikipedia.org/wiki/DIN_rail> | w, h |

**Doutes** : l'épaisseur n'est pas une valeur unique (PayaPress : 1,0 alu / 1,5 acier ;
VIOX : 1,0 acier inox ; le dessin American Electrical est illisible sur ce point) ; 1,0 est
retenu comme valeur courante. La cote 27 est lue sur le dessin American Electrical
(largeur sur la partie en chapeau) et décrite par PayaPress comme « 27 mm between inner
flange edges », ce que nous interprétons comme la même cote ; la largeur intérieure (25)
en découle. Rayons de pliage (R 0,8 sur le dessin) et perforations non modélisés.

### `data/bearing6000.toml` — roulement rigide à billes, série 60, enveloppe

Colonnes : `d` (alésage), `D` (diamètre extérieur), `B` (largeur). Tailles 6000–6010.

| Source | URL | Colonnes |
|---|---|---|
| MRO Supply, « Ball bearings size chart » | <https://mrosupply.com/blog/ball-bearings-size-chart> | d, D, B |
| Partmatch, « 6000 Series » | <https://partmatch.io/bearings/6000> | d, D, B |
| NSK, fiche 6000 | <https://www.nsk.com/engineering/6000-dgbb-sr.html> | d, D, B (6000 seulement) |

Recoupement : concordance totale. Seules les dimensions d'encombrement (plan de
dimensions ISO 15, publiques chez tous les fabricants) sont utilisées ; aucune capacité de
charge ni donnée de catalogue n'est reprise. Désignation numérique générique (pas de nom
de fabricant).

### `data/lengths.toml` — règles de longueur (choix Gustave)

- Vis : série de longueurs nominales relevée dans les en-têtes de lignes des tableaux de
  masse de fasten.it (<https://fasten.it/norms/norm/din_en_iso_4762>) ; catalogue `--all` :
  longueurs de la série entre 2·d et 10·d ; longueur libre entre 1·d et 12·d. **Ce ne sont
  pas les plages normalisées par diamètre** (non reprises) : un utilisateur peut générer
  une vis M3×30 qui n'existe pas dans le commerce.
- Rail : barre de 2 m (American Electrical) ; coupes proposées 100, 250, 500, 1000,
  2000 mm ; longueur libre 10–2000 mm.

## Points à faire valider par un humain (doc 09 §6)

- [ ] Relecture des tables (et passage de `ai_assisted` à `false` après revue).
- [ ] Écart `m` M6 / M24 de l'écrou ISO 4032 (édition de la norme).
- [ ] Épaisseur de rail retenue (1,0 mm) et interprétation de la cote 27.
- [ ] Acceptabilité juridique des sources « sites de fournisseurs » (fasten.it, torqbolt,
      Engineers Edge, MRO Supply, Partmatch, VIOX, American Electrical) : consultation
      ponctuelle de quelques valeurs factuelles, recoupées, sans reprise de mise en page ;
      aucune de ces pages n'affiche de licence ouverte.
- [ ] Licence du dépôt `cuvier-content` (CC0-1.0 ou CC-BY-4.0) ; les paquets sont
      marqués CC0-1.0 selon ADR-0004 en attendant (`--license` pour changer).
