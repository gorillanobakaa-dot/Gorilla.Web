//! Deterministic local relevance ranking (BM25 with field boosts), exact/SimHash deduplication,
//! and conflict/version preservation across blocks and sources.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use web_extract::{Block, Kind};

/// Fixed algorithm identifier and seed so identical inputs produce identical output.
pub const ALGORITHM_VERSION: &str = "bm25-simhash-v1";
const SEED_A: u64 = 0x9e37_79b9_7f4a_7c15;
const SEED_B: u64 = 0xbf58_476d_1ce4_e5b9;
const NEAR_DUP_HAMMING: u32 = 14;

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "by", "can", "did", "do", "does",
    "for", "from", "had", "has", "have", "how", "in", "into", "is", "it", "its", "of", "on",
    "or", "that", "the", "their", "them", "there", "these", "they", "this", "to", "was", "we",
    "were", "what", "when", "where", "which", "who", "why", "will", "with", "you", "your",
];

const QUALIFIERS: &[&str] = &[
    "not", "never", "no", "none", "without", "unless", "except", "deprecated", "removed",
    "required", "optional", "must", "only", "false", "true", "disabled", "enabled", "stale",
    "broken", "fixed", "before", "after", "warning", "caution", "danger",
];

/// A semantic block enriched with its heading ancestry and neighbor indices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotatedBlock {
    pub index: usize,
    pub block: Block,
    pub heading_path: Vec<String>,
    pub prev: Option<usize>,
    pub next: Option<usize>,
}

/// Result of in-page deduplication.
#[derive(Debug, Clone, Default)]
pub struct DedupResult {
    pub blocks: Vec<Block>,
    pub removed: usize,
    pub conflict_notes: Vec<String>,
}

/// Optional metadata guiding secondary ranking factors.
#[derive(Debug, Clone, Default)]
pub struct RankOptions {
    pub title: String,
    pub url: String,
    pub retrieved_at: String,
    /// Explicit bounded secondary factor in [0.0, 1.0].
    pub source_quality: f64,
    /// Explicit bounded secondary factor in [0.0, 1.0].
    pub recency: f64,
}

/// Result of relevance ranking on a page's blocks.
#[derive(Debug, Clone)]
pub struct RankResult {
    pub blocks: Vec<Block>,
    pub algorithm: &'static str,
    pub matched_blocks: usize,
}

/// A cross-source item for mirror/conflict checking.
#[derive(Debug, Clone)]
pub struct SourceItem {
    pub url: String,
    pub title: String,
    pub text: String,
}

/// Cross-source duplicate and conflict summary.
#[derive(Debug, Clone, Default)]
pub struct SourceCheck {
    pub duplicate_groups: usize,
    pub conflicts: Vec<String>,
}

fn fold_char(c: char) -> char {
    match c.to_ascii_lowercase() {
        'ă' | 'â' | 'á' | 'à' | 'ä' | 'ã' => 'a',
        'î' | 'í' => 'i',
        'ș' | 'ş' => 's',
        'ț' | 'ţ' => 't',
        'é' | 'è' => 'e',
        'ó' | 'ö' | 'õ' => 'o',
        'ú' | 'ü' => 'u',
        other => other,
    }
}

fn fold(text: &str) -> String {
    text.to_lowercase().chars().map(fold_char).collect()
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn hash64(seed: u64, text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    mix64(h)
}

fn hash128(text: &str) -> u128 {
    (u128::from(hash64(SEED_A, text)) << 64) | u128::from(hash64(SEED_B, text))
}

fn heading_level(text: &str) -> usize {
    let hashes = text.bytes().take_while(|b| *b == b'#').count();
    hashes.clamp(1, 6)
}

fn heading_title(text: &str) -> String {
    text.trim_start_matches('#').trim().to_string()
}

/// Segment document blocks with their heading ancestry and neighbor indices.
pub fn annotate(blocks: &[Block]) -> Vec<AnnotatedBlock> {
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut out = Vec::with_capacity(blocks.len());
    for (i, block) in blocks.iter().enumerate() {
        if block.kind == Kind::Heading {
            let level = heading_level(&block.text);
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            let title = heading_title(&block.text);
            if !title.is_empty() {
                stack.push((level, title));
            }
        }
        let heading_path = stack.iter().map(|(_, t)| t.clone()).collect();
        out.push(AnnotatedBlock {
            index: i,
            block: block.clone(),
            heading_path,
            prev: i.checked_sub(1),
            next: (i + 1 < blocks.len()).then_some(i + 1),
        });
    }
    out
}

/// Deterministic 64-bit SimHash over unigrams (short blocks) or word 3-shingles (longer blocks).
pub fn simhash64(text: &str) -> u64 {
    let words: Vec<String> = fold(text)
        .split(|c: char| !c.is_alphanumeric() && c != '.')
        .map(|w| w.trim_matches('.'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return 0;
    }
    let mut weights = [0i64; 64];
    let add_shingle = |weights: &mut [i64; 64], shingle: &str| {
        let h = hash64(SEED_A, shingle);
        for (bit, w) in weights.iter_mut().enumerate() {
            if (h >> bit) & 1 == 1 {
                *w += 1;
            } else {
                *w -= 1;
            }
        }
    };
    if words.len() < 32 {
        for w in &words {
            add_shingle(&mut weights, w);
        }
    } else {
        for win in words.windows(3) {
            let shingle = format!("{} {} {}", win[0], win[1], win[2]);
            add_shingle(&mut weights, &shingle);
        }
    }
    let mut fp = 0u64;
    for (bit, w) in weights.iter().enumerate() {
        if *w >= 0 {
            fp |= 1u64 << bit;
        }
    }
    fp
}

/// Extract numeric/version/qualifier signature tokens that must never be collapsed when differing.
fn signature_tokens(kind: Kind, text: &str) -> BTreeSet<String> {
    let mut sig = BTreeSet::new();
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'')) {
        let tok = raw.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?'));
        if tok.is_empty() {
            continue;
        }
        let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
        let lower = tok.to_ascii_lowercase();
        let is_qualifier = QUALIFIERS.contains(&lower.as_str());
        if has_digit || is_qualifier {
            sig.insert(lower);
        } else if kind == Kind::Code {
            sig.insert(tok.to_string());
        }
    }
    sig
}

fn word_set(text: &str) -> HashSet<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn overlap_ratio(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.union(b).count();
    inter as f64 / union.max(1) as f64
}

fn diff_summary(a: &BTreeSet<String>, b: &BTreeSet<String>) -> String {
    let only_a: Vec<&str> = a.difference(b).take(3).map(String::as_str).collect();
    let only_b: Vec<&str> = b.difference(a).take(3).map(String::as_str).collect();
    format!("[{}] vs [{}]", only_a.join(", "), only_b.join(", "))
}

/// Remove exact and near-duplicate blocks inside a page while strictly preserving differing
/// numbers, version identifiers, qualifiers, and distinct code blocks.
pub fn deduplicate(blocks: &[Block]) -> DedupResult {
    struct Kept {
        simhash: u64,
        len: usize,
        words: HashSet<String>,
        sig: BTreeSet<String>,
    }

    let mut seen_exact: HashSet<u128> = HashSet::new();
    let mut kept_sim: Vec<Kept> = Vec::new();
    let mut out = Vec::with_capacity(blocks.len());
    let mut removed = 0usize;
    let mut conflict_notes = Vec::new();

    for block in blocks {
        if block.kind == Kind::Heading {
            out.push(block.clone());
            continue;
        }
        let norm = collapse_ws(&block.text);
        if norm.len() >= 24 {
            let exact = hash128(&norm);
            if !seen_exact.insert(exact) {
                removed += 1;
                continue;
            }
        }
        if block.kind != Kind::Code && norm.len() >= 60 {
            let words = word_set(&norm);
            if words.len() >= 8 {
                let fp = simhash64(&norm);
                let sig = signature_tokens(block.kind, &norm);
                let mut duplicate = false;
                for prev in &kept_sim {
                    let max_len = prev.len.max(norm.len());
                    let min_len = prev.len.min(norm.len());
                    if min_len * 2 < max_len {
                        continue;
                    }
                    let dist = (fp ^ prev.simhash).count_ones();
                    if dist <= NEAR_DUP_HAMMING && overlap_ratio(&words, &prev.words) >= 0.70 {
                        if sig == prev.sig {
                            duplicate = true;
                            break;
                        } else if conflict_notes.len() < 4 {
                            conflict_notes.push(format!(
                                "kept near-similar passage with differing values: {}",
                                diff_summary(&prev.sig, &sig)
                            ));
                        }
                    }
                }
                if duplicate {
                    removed += 1;
                    continue;
                }
                kept_sim.push(Kept { simhash: fp, len: norm.len(), words, sig });
            }
        }
        out.push(block.clone());
    }

    DedupResult { blocks: out, removed, conflict_notes }
}

struct ParsedQuery {
    terms: Vec<String>,
    exact_tokens: Vec<String>,
    phrases: Vec<String>,
}

fn is_technical_token(tok: &str) -> bool {
    let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
    let has_sep = tok.contains("::") || tok.contains('_') || tok.contains('/') || tok.starts_with("--");
    let has_dot = tok.contains('.') && tok.len() >= 3;
    let mixed_case = tok.chars().any(|c| c.is_ascii_uppercase()) && tok.chars().skip(1).any(|c| c.is_ascii_uppercase());
    has_digit || has_sep || has_dot || mixed_case
}

fn parse_query(query: &str) -> ParsedQuery {
    let mut phrases = Vec::new();
    let mut rest = query;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('"') {
            let p = after[..end].trim();
            if p.len() >= 2 {
                phrases.push(p.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }

    let mut exact_tokens = Vec::new();
    for raw in query.split_whitespace() {
        let tok = raw.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '?' | '!'));
        if tok.len() >= 2 && is_technical_token(tok) && !exact_tokens.iter().any(|t| t == tok) {
            exact_tokens.push(tok.to_string());
        }
    }

    let raw_words: Vec<String> = fold(query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect();
    let non_stop: Vec<String> = raw_words
        .iter()
        .filter(|w| !STOP_WORDS.contains(&w.as_str()))
        .cloned()
        .collect();
    let mut terms = Vec::new();
    for w in if non_stop.is_empty() { raw_words } else { non_stop } {
        if !terms.contains(&w) {
            terms.push(w);
        }
    }
    ParsedQuery { terms, exact_tokens, phrases }
}

fn normalized_terms(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn term_counts(tokens: &[String]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for tok in tokens {
        *counts.entry(tok.clone()).or_insert(0) += 1;
    }
    counts
}

fn bm25_tf(tf: usize, dl: usize, avgdl: f64) -> f64 {
    const K1: f64 = 1.2;
    const B: f64 = 0.75;
    let tf = tf as f64;
    let norm = 1.0 - B + B * (dl as f64 / avgdl.max(1.0));
    (tf * (K1 + 1.0)) / (tf + K1 * norm)
}

/// Guess explicit bounded source quality [0.0..1.0] from URL for tie-breaking.
pub fn url_source_quality(url: &str) -> f64 {
    let lower = url.to_ascii_lowercase();
    if lower.contains("docs.rs/")
        || lower.contains("doc.rust-lang.org/")
        || lower.contains("developer.mozilla.org/")
        || lower.contains("learn.microsoft.com/")
        || lower.contains("github.com/")
        || lower.contains(".gov/")
        || lower.contains(".edu/")
    {
        1.0
    } else {
        0.0
    }
}

/// Rank a page's blocks against `objective` using BM25 with field boosts for title, heading
/// ancestry, exact case-sensitive identifiers/versions/errors, and code blocks.
/// Keeps heading ancestry above reordered blocks and uses deterministic stable sorting.
pub fn rank_blocks(blocks: &[Block], objective: &str, opts: &RankOptions) -> RankResult {
    let query = parse_query(objective);
    if query.terms.is_empty() && query.exact_tokens.is_empty() && query.phrases.is_empty() {
        return RankResult { blocks: blocks.to_vec(), algorithm: ALGORITHM_VERSION, matched_blocks: 0 };
    }

    let annotated = annotate(blocks);
    let content_indices: Vec<usize> = annotated
        .iter()
        .enumerate()
        .filter(|(_, ab)| ab.block.kind != Kind::Heading)
        .map(|(i, _)| i)
        .collect();
    if content_indices.is_empty() {
        return RankResult { blocks: blocks.to_vec(), algorithm: ALGORITHM_VERSION, matched_blocks: 0 };
    }

    let body_tokens: Vec<Vec<String>> = content_indices
        .iter()
        .map(|&i| normalized_terms(&annotated[i].block.text))
        .collect();
    let heading_tokens: Vec<Vec<String>> = content_indices
        .iter()
        .map(|&i| normalized_terms(&annotated[i].heading_path.join(" ")))
        .collect();
    let title_set: HashSet<String> = normalized_terms(&opts.title).into_iter().collect();

    let n_docs = content_indices.len() as f64;
    let total_len: usize = body_tokens.iter().map(Vec::len).sum();
    let avgdl = (total_len as f64 / n_docs).max(1.0);

    let mut df: HashMap<&str, usize> = HashMap::new();
    for term in &query.terms {
        let count = body_tokens
            .iter()
            .zip(heading_tokens.iter())
            .filter(|(b, h)| b.iter().any(|t| t == term) || h.iter().any(|t| t == term))
            .count();
        df.insert(term.as_str(), count);
    }

    let title_bonus: f64 = query
        .terms
        .iter()
        .filter(|t| title_set.contains(t.as_str()))
        .count() as f64
        * 0.25;
    let secondary = (opts.source_quality.clamp(0.0, 1.0) * 0.03) + (opts.recency.clamp(0.0, 1.0) * 0.02);

    let mut scored: Vec<(usize, f64)> = Vec::with_capacity(content_indices.len());
    for (pos, &idx) in content_indices.iter().enumerate() {
        let ab = &annotated[idx];
        let b_counts = term_counts(&body_tokens[pos]);
        let h_counts = term_counts(&heading_tokens[pos]);
        let dl = body_tokens[pos].len();
        let hdl = heading_tokens[pos].len();

        let mut score = 0.0f64;
        let mut matched = false;
        for term in &query.terms {
            let doc_freq = *df.get(term.as_str()).unwrap_or(&0) as f64;
            let idf = ((n_docs - doc_freq + 0.5) / (doc_freq + 0.5) + 1.0).ln();
            let b_tf = *b_counts.get(term).unwrap_or(&0);
            let h_tf = *h_counts.get(term).unwrap_or(&0);
            if b_tf > 0 {
                matched = true;
                score += idf * bm25_tf(b_tf, dl, avgdl);
            }
            if h_tf > 0 {
                matched = true;
                score += 2.0 * idf * bm25_tf(h_tf, hdl.max(1), 6.0);
            }
        }

        let heading_joined = ab.heading_path.join(" ");
        let mut exact_hits = 0usize;
        for tok in &query.exact_tokens {
            if ab.block.text.contains(tok.as_str()) {
                exact_hits += 1;
            }
            if heading_joined.contains(tok.as_str()) {
                exact_hits += 1;
            }
        }
        for phrase in &query.phrases {
            if ab.block.text.contains(phrase.as_str()) {
                exact_hits += 2;
            }
        }
        if exact_hits > 0 {
            matched = true;
            let code_mult = if ab.block.kind == Kind::Code { 1.4 } else { 1.0 };
            score += (exact_hits as f64) * 2.5 * code_mult;
        } else if matched && ab.block.kind == Kind::Code {
            score *= 1.15;
        }

        if matched {
            score += title_bonus + secondary;
        }
        scored.push((idx, score));
    }

    let matched_blocks = scored.iter().filter(|(_, s)| *s > 0.0).count();
    if matched_blocks == 0 {
        return RankResult { blocks: blocks.to_vec(), algorithm: ALGORITHM_VERSION, matched_blocks: 0 };
    }

    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut out = Vec::with_capacity(blocks.len());
    let mut last_heading_path: Option<Vec<String>> = None;
    for (idx, _score) in scored {
        let ab = &annotated[idx];
        if !ab.heading_path.is_empty() && last_heading_path.as_ref() != Some(&ab.heading_path) {
            let level = ab.heading_path.len().min(6);
            let breadcrumb = ab.heading_path.join(" > ");
            out.push(Block {
                kind: Kind::Heading,
                text: format!("{} {}", "#".repeat(level), breadcrumb),
                lang: String::new(),
            });
            last_heading_path = Some(ab.heading_path.clone());
        }
        out.push(ab.block.clone());
    }

    RankResult { blocks: out, algorithm: ALGORITHM_VERSION, matched_blocks }
}

/// Detect mirror duplicates and differing version/number conflicts across multiple sources.
pub fn check_sources(sources: &[SourceItem]) -> SourceCheck {
    struct Seen {
        url: String,
        simhash: u64,
        words: HashSet<String>,
        sig: BTreeSet<String>,
        exact: u128,
        grouped: bool,
    }

    let mut seen: Vec<Seen> = Vec::new();
    let mut out = SourceCheck::default();

    for src in sources {
        let norm = collapse_ws(&format!("{} {}", src.title, src.text));
        if norm.len() < 24 {
            continue;
        }
        let exact = hash128(&norm);
        let fp = simhash64(&norm);
        let words = word_set(&norm);
        let sig = signature_tokens(Kind::Text, &norm);

        let mut matched_mirror = false;
        for prev in &mut seen {
            if prev.exact == exact {
                if !prev.grouped {
                    prev.grouped = true;
                    out.duplicate_groups += 1;
                }
                matched_mirror = true;
                break;
            }
            if words.len() >= 6 && prev.words.len() >= 6 {
                let dist = (fp ^ prev.simhash).count_ones();
                if dist <= NEAR_DUP_HAMMING && overlap_ratio(&words, &prev.words) >= 0.65 {
                    if sig == prev.sig {
                        if !prev.grouped {
                            prev.grouped = true;
                            out.duplicate_groups += 1;
                        }
                        matched_mirror = true;
                        break;
                    } else if out.conflicts.len() < 5 {
                        out.conflicts.push(format!(
                            "conflicting values between {} and {}: {}",
                            prev.url,
                            src.url,
                            diff_summary(&prev.sig, &sig)
                        ));
                    }
                }
            }
        }
        if !matched_mirror {
            seen.push(Seen { url: src.url.clone(), simhash: fp, words, sig, exact, grouped: false });
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(kind: Kind, text: &str) -> Block {
        Block { kind, text: text.into(), lang: String::new() }
    }

    #[test]
    fn exact_and_simhash_dedup_collapse_mirrors_but_keep_differing_versions() {
        let blocks = vec![
            b(Kind::Heading, "# Release Notes"),
            b(Kind::Text, "Repeated boilerplate notice that appears in several sections on the page."),
            b(Kind::Text, "Repeated boilerplate notice that appears in several sections on the page."),
            b(Kind::Text, "Gorilla Web runtime supports streaming responses with bounded memory and deterministic cache behavior in version 1.2.0."),
            b(Kind::Text, "Gorilla Web runtime supports streaming responses with bounded memory and deterministic cache behavior in version 1.2.0."),
            // Near-duplicate mirror with identical numbers (minor phrasing difference)
            b(Kind::Text, "Gorilla Web runtime supports streaming responses with bounded memory and deterministic cache behavior for version 1.2.0."),
            // Differing version number MUST NOT be collapsed!
            b(Kind::Text, "Gorilla Web runtime supports streaming responses with bounded memory and deterministic cache behavior in version 1.3.0."),
        ];
        let res = deduplicate(&blocks);
        assert_eq!(res.removed, 3);
        let texts: Vec<&str> = res.blocks.iter().map(|x| x.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("1.2.0")));
        assert!(texts.iter().any(|t| t.contains("1.3.0")));
        assert!(!res.conflict_notes.is_empty());
    }

    #[test]
    fn similar_code_blocks_with_different_identifiers_are_never_collapsed() {
        let blocks = vec![
            Block { kind: Kind::Code, text: "let timeout = Duration::from_secs(10);\nclient.get(url).await".into(), lang: "rust".into() },
            Block { kind: Kind::Code, text: "let timeout = Duration::from_secs(30);\nclient.get(url).await".into(), lang: "rust".into() },
            Block { kind: Kind::Code, text: "let timeout = Duration::from_secs(30);\nclient.get(url).await".into(), lang: "rust".into() },
        ];
        let res = deduplicate(&blocks);
        assert_eq!(res.removed, 1);
        assert_eq!(res.blocks.len(), 2);
    }

    #[test]
    fn bm25_boosts_headings_exact_identifiers_and_surfaces_deep_evidence() {
        let mut blocks = vec![
            b(Kind::Heading, "# Overview"),
            b(Kind::Text, "This library provides general asynchronous utilities for network applications and servers."),
        ];
        for i in 0..20 {
            blocks.push(b(Kind::Text, &format!("Unrelated background paragraph number {i} discussing general programming concepts and setup.")));
        }
        blocks.push(b(Kind::Heading, "## Cancellation"));
        blocks.push(b(Kind::Heading, "### tokio::select caveats"));
        blocks.push(Block {
            kind: Kind::Code,
            text: "tokio::select! { _ = token.cancelled() => return Err(Status::Timeout) }".into(),
            lang: "rust".into(),
        });
        blocks.push(b(Kind::Text, "Always check CancellationToken and Status::Timeout when cancelling a tokio::select branch."));

        let ranked = rank_blocks(
            &blocks,
            "tokio::select CancellationToken Status::Timeout",
            &RankOptions {
                title: "Tokio Select Guide".into(),
                url: "https://docs.rs/tokio/latest".into(),
                source_quality: 1.0,
                ..Default::default()
            },
        );
        assert_eq!(ranked.algorithm, ALGORITHM_VERSION);
        assert!(ranked.matched_blocks >= 2);
        // The deep cancellation heading + blocks must rise to the very top of ranked output!
        assert_eq!(ranked.blocks[0].kind, Kind::Heading);
        assert!(ranked.blocks[0].text.contains("Cancellation"));
        assert!(ranked.blocks[1].text.contains("tokio::select"));
    }

    #[test]
    fn cross_source_check_groups_mirrors_and_flags_conflicting_versions() {
        let sources = vec![
            SourceItem {
                url: "https://upstream.example/docs".into(),
                title: "Install Guide".into(),
                text: "Install version 2.4.1 with the official binary package and verify the checksum before starting.".into(),
            },
            SourceItem {
                url: "https://mirror1.example/docs".into(),
                title: "Install Guide".into(),
                text: "Install version 2.4.1 with the official binary package and verify the checksum before starting.".into(),
            },
            SourceItem {
                url: "https://mirror2.example/docs".into(),
                title: "Install Guide".into(),
                text: "Install version 2.4.1 with the official binary package and verify the checksum before running.".into(),
            },
            SourceItem {
                url: "https://outdated.example/docs".into(),
                title: "Install Guide".into(),
                text: "Install version 2.1.0 with the official binary package and verify the checksum before starting.".into(),
            },
        ];
        let check = check_sources(&sources);
        assert_eq!(check.duplicate_groups, 1);
        assert_eq!(check.conflicts.len(), 1);
        assert!(check.conflicts[0].contains("2.4.1") && check.conflicts[0].contains("2.1.0"));
    }
}

#[cfg(test)]
mod speed {
    use super::*;

    /// Speed of duplicate removal; see `speed_pack` in web-budget for what the ceiling means.
    #[test]
    fn speed_deduplicate() {
        let many: Vec<Block> = (0..2000)
            .map(|i| Block {
                kind: Kind::Text,
                text: format!("Entry {i} describes release {i}.{} of the program and how a person installs it.", i % 7),
                lang: String::new(),
            })
            .collect();
        let started = std::time::Instant::now();
        let result = deduplicate(&many);
        let took = started.elapsed();
        println!("speed_deduplicate: 2000 blocks, {} kept, in {took:?}", result.blocks.len());
        assert!(took.as_secs() < 30, "{took:?}");
    }
}
