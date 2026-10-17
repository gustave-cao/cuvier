//! Matching, merging and ranking of search results.
//!
//! The same matching rules are used by the folder backend (which searches its
//! `index.json` locally) and by the local cache; federated results from several servers
//! are merged by `id@version` and re-ranked client-side, because server scores are not
//! comparable with each other.

use std::collections::BTreeMap;

use cuvpkg::PackageRef;
use cuvpkg::manifest::Tier;
use serde::Serialize;

use crate::protocol::{Archive, PackageSummary, SearchQuery};

/// Lower-cases and strips the most common Latin diacritics, so that `equerre` finds
/// `Équerre`.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            other => out.push(other),
        }
    }
    out
}

/// Query words (folded, split on whitespace).
pub fn terms(text: &str) -> Vec<String> {
    fold(text).split_whitespace().map(str::to_owned).collect()
}

/// Whether `summary` passes the query's filters, and its text relevance (> 0) if so.
///
/// Every word must appear somewhere (id, names, tags, classification, manufacturer).
/// Weights: whole word of the package name or a localised name 3, prefix 2, tag or
/// classification 1.5, any substring 1. An empty text matches with relevance 1.
pub fn relevance(summary: &PackageSummary, query: &SearchQuery) -> Option<f64> {
    if summary.yanked {
        return None;
    }
    if query.kind.is_some_and(|k| k != summary.kind) {
        return None;
    }
    if query
        .license
        .as_ref()
        .is_some_and(|l| *l != summary.license)
    {
        return None;
    }
    if query.min_tier.is_some_and(|min| summary.tier < min) {
        return None;
    }
    if let Some(prefix) = &query.class {
        let ok = summary
            .classification
            .iter()
            .any(|c| c == prefix || c.starts_with(&format!("{}/", prefix.trim_end_matches('/'))));
        if !ok {
            return None;
        }
    }
    let words = terms(&query.text);
    if words.is_empty() {
        return Some(1.0);
    }
    let mut strong: Vec<String> = summary.name.values().map(|n| fold(n)).collect();
    strong.push(fold(summary.id.name()));
    let medium: Vec<String> = summary
        .tags
        .iter()
        .chain(&summary.classification)
        .map(|t| fold(t))
        .collect();
    let mut weak = vec![fold(&summary.id.to_string())];
    if let Some(m) = &summary.manufacturer {
        weak.push(fold(&m.name));
        weak.push(fold(&m.part_number));
    }
    let mut total = 0.0;
    for w in &words {
        let word_hit = |s: &String| {
            s.split(|c: char| !c.is_alphanumeric())
                .any(|tok| tok == w.as_str())
        };
        let prefix_hit = |s: &String| {
            s.split(|c: char| !c.is_alphanumeric())
                .any(|tok| tok.starts_with(w.as_str()))
        };
        let score = if strong.iter().any(word_hit) {
            3.0
        } else if strong.iter().any(prefix_hit) {
            2.0
        } else if medium.iter().any(|s| s.contains(w.as_str())) {
            1.5
        } else if strong.iter().chain(&weak).any(|s| s.contains(w.as_str())) {
            1.0
        } else {
            return None;
        };
        total += score;
    }
    Some(total / words.len() as f64)
}

/// Filters and orders `summaries` by relevance, then returns one page.
pub fn search_local(
    summaries: &[PackageSummary],
    query: &SearchQuery,
) -> (u64, Vec<PackageSummary>) {
    let mut hits: Vec<(f64, &PackageSummary)> = summaries
        .iter()
        .filter_map(|s| relevance(s, query).map(|r| (r, s)))
        .collect();
    hits.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.id.cmp(&b.1.id))
            .then_with(|| b.1.version.cmp(&a.1.version))
    });
    let total = hits.len() as u64;
    let per_page = query.per_page.clamp(1, 100) as usize;
    let start = (query.page.max(1) as usize - 1).saturating_mul(per_page);
    let page = hits
        .into_iter()
        .skip(start)
        .take(per_page)
        .map(|(r, s)| {
            let mut s = s.clone();
            s.score = Some(r);
            s
        })
        .collect();
    (total, page)
}

/// Where a merged hit is available.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HitSource {
    /// Server name (`cache` for the local cache).
    pub server: String,
    /// Server priority (0..=100).
    pub priority: i32,
    /// Archive announced by this server.
    pub archive: Archive,
}

/// A search result merged across servers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MergedHit {
    /// Metadata from the highest-priority source.
    pub summary: PackageSummary,
    /// All sources, highest priority first.
    pub sources: Vec<HitSource>,
    /// Client-side text relevance.
    pub relevance: f64,
    /// Final rank (relevance × quality × priority); higher is better.
    pub rank: f64,
    /// Sources disagree on the content hash of this `id@version` (suspicious: versions
    /// are immutable).
    pub conflict: bool,
}

impl MergedHit {
    /// `id@version` reference.
    pub fn package_ref(&self) -> PackageRef {
        self.summary.package_ref()
    }
}

/// Quality factor used in the rank.
pub fn quality_factor(tier: Tier) -> f64 {
    match tier {
        Tier::Unrated => 0.6,
        Tier::Bronze => 0.8,
        Tier::Silver => 0.9,
        Tier::Gold => 1.0,
    }
}

/// Priority factor used in the rank: 0.5 (priority 0) to 1.0 (priority 100).
pub fn priority_factor(priority: i32) -> f64 {
    0.5 + f64::from(priority.clamp(0, 100)) / 200.0
}

/// Merges per-server results (`server`, `priority`, hits) into ranked hits.
///
/// Hits are deduplicated by `id@version`; relevance is recomputed client-side for every
/// hit with the query. With `latest_only`, only the newest version of each id is kept.
pub fn merge(
    per_server: Vec<(String, i32, Vec<PackageSummary>)>,
    query: &SearchQuery,
    latest_only: bool,
) -> Vec<MergedHit> {
    let mut by_ref: BTreeMap<PackageRef, MergedHit> = BTreeMap::new();
    for (server, priority, hits) in per_server {
        for s in hits {
            let Some(rel) = relevance(&s, query) else {
                continue;
            };
            let source = HitSource {
                server: server.clone(),
                priority,
                archive: s.archive,
            };
            match by_ref.get_mut(&s.package_ref()) {
                Some(m) => {
                    if m.summary.content_hash != s.content_hash {
                        m.conflict = true;
                    }
                    let first_priority = m.sources.first().map_or(i32::MIN, |f| f.priority);
                    if priority > first_priority {
                        m.summary = s;
                        m.relevance = rel;
                    }
                    m.sources.push(source);
                }
                None => {
                    by_ref.insert(
                        s.package_ref(),
                        MergedHit {
                            summary: s,
                            sources: vec![source],
                            relevance: rel,
                            rank: 0.0,
                            conflict: false,
                        },
                    );
                }
            }
        }
    }
    let mut hits: Vec<MergedHit> = by_ref.into_values().collect();
    for h in &mut hits {
        h.sources
            .sort_by(|a, b| b.priority.cmp(&a.priority).then(a.server.cmp(&b.server)));
        let best = h.sources.first().map_or(0, |s| s.priority);
        let rel = h.relevance / (h.relevance + 1.0);
        h.rank = rel * quality_factor(h.summary.tier) * priority_factor(best);
    }
    if latest_only {
        let mut newest: BTreeMap<String, MergedHit> = BTreeMap::new();
        for h in hits {
            let key = h.summary.id.to_string();
            match newest.get(&key) {
                Some(existing) if existing.summary.version >= h.summary.version => {}
                _ => {
                    newest.insert(key, h);
                }
            }
        }
        hits = newest.into_values().collect();
    }
    hits.sort_by(|a, b| {
        b.rank
            .total_cmp(&a.rank)
            .then_with(|| a.summary.id.cmp(&b.summary.id))
            .then_with(|| b.summary.version.cmp(&a.summary.version))
    });
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use cuvpkg::{FileHash, Kind, PackageId};

    pub(crate) fn summary(id: &str, version: &str, name_fr: &str, tier: Tier) -> PackageSummary {
        PackageSummary {
            id: PackageId::parse(id).expect("id"),
            version: semver::Version::parse(version).expect("version"),
            kind: Kind::Part,
            name: [("fr".to_owned(), name_fr.to_owned())].into(),
            classification: vec!["mechanical/fasteners/screws".into()],
            tags: vec!["vis".into()],
            license: "CC0-1.0".into(),
            redistributable: true,
            tier,
            quality_score: None,
            manufacturer: None,
            archive: Archive {
                hash: FileHash::of(format!("{id}@{version}").as_bytes()),
                size: 10,
            },
            content_hash: FileHash::of(id.as_bytes()),
            signed_by: None,
            published: None,
            yanked: false,
            score: None,
        }
    }

    #[test]
    fn folding_and_matching() {
        assert_eq!(fold("Équerre ŒIL"), "equerre oeil");
        let s = summary("srv/a/equerre", "1.0.0", "Équerre 40", Tier::Bronze);
        assert!(relevance(&s, &SearchQuery::text("equerre")).is_some());
        assert!(relevance(&s, &SearchQuery::text("equ 40")).is_some());
        assert!(relevance(&s, &SearchQuery::text("equerre roulement")).is_none());
        assert!(relevance(&s, &SearchQuery::text("screws")).is_some());
        let exact = relevance(&s, &SearchQuery::text("equerre")).unwrap_or(0.0);
        let prefix = relevance(&s, &SearchQuery::text("equ")).unwrap_or(0.0);
        assert!(exact > prefix);
        let mut q = SearchQuery::text("");
        q.min_tier = Some(Tier::Silver);
        assert!(relevance(&s, &q).is_none());
        q.min_tier = None;
        q.class = Some("mechanical/fasteners".into());
        assert!(relevance(&s, &q).is_some());
        q.class = Some("mechanical/fast".into());
        assert!(relevance(&s, &q).is_none());
    }

    #[test]
    fn merge_dedupes_and_ranks() {
        let a = summary("srv/a/vis", "1.0.0", "Vis", Tier::Bronze);
        let b = summary("srv/a/vis-bis", "1.0.0", "Vis", Tier::Gold);
        let mut a_conflict = a.clone();
        a_conflict.content_hash = FileHash::of(b"other");
        let hits = merge(
            vec![
                ("low".into(), 10, vec![a.clone()]),
                ("high".into(), 90, vec![a_conflict, b]),
            ],
            &SearchQuery::text("vis"),
            false,
        );
        assert_eq!(hits.len(), 2);
        let vis = hits
            .iter()
            .find(|h| h.summary.id.name() == "vis")
            .expect("merged");
        assert_eq!(vis.sources.len(), 2);
        assert_eq!(vis.sources[0].server, "high");
        assert!(vis.conflict);
        // Gold beats bronze at equal relevance and priority.
        assert_eq!(hits[0].summary.id.name(), "vis-bis");
    }

    #[test]
    fn latest_only_keeps_newest() {
        let v1 = summary("srv/a/vis", "1.0.0", "Vis", Tier::Bronze);
        let v2 = summary("srv/a/vis", "1.1.0", "Vis", Tier::Bronze);
        let hits = merge(
            vec![("s".into(), 50, vec![v1, v2])],
            &SearchQuery::text("vis"),
            true,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].summary.version, semver::Version::new(1, 1, 0));
    }

    #[test]
    fn local_search_pages() {
        let all: Vec<_> = (0..25)
            .map(|i| summary(&format!("srv/a/vis-{i}"), "1.0.0", "Vis", Tier::Bronze))
            .collect();
        let mut q = SearchQuery::text("vis");
        q.page = 2;
        let (total, page) = search_local(&all, &q);
        assert_eq!(total, 25);
        assert_eq!(page.len(), 5);
    }
}
