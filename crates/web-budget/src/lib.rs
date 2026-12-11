//! Fit a document into a token limit. No model tokenizer is bundled, so every count here
//! is an estimate and is labeled as one. The count covers the whole response.

use serde::Serialize;
use web_extract::{Block, Kind};
use web_policy::{Failure, Status};

pub const TOKENIZER: &str = "estimate-v1";

/// Deliberately high for ordinary text: a word costs one token per 3 characters, each
/// punctuation mark and non-ASCII character one, spaces one per 4.
pub fn estimate(text: &str) -> usize {
    let (mut total, mut word, mut space) = (0usize, 0usize, 0usize);
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            word += 1;
        } else {
            total += word.div_ceil(3);
            word = 0;
        }
        if c == ' ' {
            space += 1;
        } else {
            // A single space joins the following word; longer runs (indentation) cost.
            if space > 1 {
                total += space.div_ceil(4);
            }
            space = 0;
            if !c.is_ascii_alphanumeric() {
                total += 1;
            }
        }
    }
    total + word.div_ceil(3) + space.div_ceil(4)
}

/// Where the next call starts: a block and a byte offset inside it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Position {
    pub block: usize,
    pub offset: usize,
}

impl Position {
    pub fn parse(text: &str) -> Option<Position> {
        let (block, offset) = text.split_once('.').unwrap_or((text, "0"));
        Some(Position { block: block.parse().ok()?, offset: offset.parse().ok()? })
    }

    pub fn to_text(self) -> String {
        format!("{}.{}", self.block, self.offset)
    }
}

/// Everything in a response except its blocks.
#[derive(Debug, Clone, Default)]
pub struct Header {
    pub url: String,
    pub title: String,
    pub retrieved_at: String,
    /// Short facts the agent needs, such as how many links were left out.
    pub notes: Vec<String>,
    /// True when the document is a stale cached copy (emits `STALE`).
    pub stale: bool,
    /// True when extraction was partial (e.g. scanned or truncated PDF).
    pub partial: bool,
}

#[derive(Serialize)]
struct Json<'a> {
    status: &'a str,
    url: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    title: &'a str,
    retrieved_at: &'a str,
    /// `live`, `cached`, `revalidated` or `stale`.
    freshness: &'a str,
    /// Where passages or sources disagree; neither side was dropped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    conflicts: Vec<&'a str>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    notes: &'a [String],
    tokens_estimate: usize,
    tokenizer: &'a str,
    blocks: &'a [Block],
    next: Option<&'a str>,
}

fn render_block(block: &Block) -> String {
    match block.kind {
        Kind::Code => format!("```{}\n{}\n```", block.lang, block.text),
        _ => block.text.clone(),
    }
}

/// The first word of the `freshness:` note; without one the page was downloaded by this call.
fn freshness(header: &Header) -> &str {
    if header.stale {
        return "stale";
    }
    header.notes.iter().find_map(|n| n.strip_prefix("freshness: ")).and_then(|l| l.split_whitespace().next()).unwrap_or("live")
}

fn render(header: &Header, blocks: &[Block], next: Option<&str>, json: bool) -> (String, usize) {
    let status = if header.stale {
        Status::Stale
    } else if header.partial || next.is_some() {
        Status::Partial
    } else {
        Status::Ok
    };
    let build = |tokens: usize| -> String {
        if json {
            serde_json::to_string(&Json {
                status: status.code(),
                url: &header.url,
                title: &header.title,
                retrieved_at: &header.retrieved_at,
                freshness: freshness(header),
                conflicts: header.notes.iter().filter_map(|n| n.strip_prefix("conflict: ")).collect(),
                notes: &header.notes,
                tokens_estimate: tokens,
                tokenizer: TOKENIZER,
                blocks,
                next,
            })
            .expect("response is serializable")
        } else {
            let mut out = format!("{} {}\n", status.code(), header.url);
            if !header.title.is_empty() {
                out.push_str(&format!("title: {}\n", header.title));
            }
            out.push_str(&format!("retrieved: {}  tokens: ~{tokens} (estimate)\n", header.retrieved_at));
            for note in &header.notes {
                out.push_str(&format!("note: {note}\n"));
            }
            for block in blocks {
                out.push('\n');
                out.push_str(&render_block(block));
                out.push('\n');
            }
            if let Some(next) = next {
                out.push_str(&format!("\nnext: {next}\n"));
            }
            out
        }
    };
    // The count is part of the payload it counts: size it with a wide placeholder first.
    let tokens = estimate(&build(99_999));
    (build(tokens), tokens)
}

/// Largest prefix of `text` of at most `limit` bytes, ending on a line, else a sentence,
/// else a word, else a character.
fn cut(text: &str, limit: usize) -> usize {
    if limit >= text.len() {
        return text.len();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = &text[..end];
    ["\n", ". ", " "]
        .iter()
        .find_map(|sep| head.rfind(sep).map(|i| i + sep.len()).filter(|i| *i > end / 3))
        .unwrap_or(end)
}

/// Packs whole blocks from `start`; a block is split only when otherwise little would be
/// returned. `cursor` turns a position into the text the caller sends back.
pub fn pack(
    header: &Header,
    blocks: &[Block],
    start: Position,
    max_tokens: usize,
    json: bool,
    cursor: impl Fn(Position) -> String,
) -> Result<String, Failure> {
    let too_small = || Failure::new(Status::BudgetTooSmall, format!("{max_tokens} tokens cannot hold the next part of this response"));
    if start.block > blocks.len() {
        return Err(Failure::new(Status::InvalidRequest, "position is past the end of the document"));
    }
    let rest = |i: usize| -> Option<Block> {
        let block = blocks.get(i)?;
        let offset = if i == start.block { start.offset } else { 0 };
        let text = block.text.get(offset..)?;
        Some(Block { text: text.to_string(), ..block.clone() })
    };

    let mut accepted: Vec<Block> = Vec::new();
    let mut at = start.block;
    let attempt = |accepted: &[Block], next: Option<Position>| {
        let next = next.map(&cursor);
        render(header, accepted, next.as_deref(), json)
    };

    let mut best: Option<(String, usize)> = None;
    while let Some(block) = rest(at) {
        accepted.push(block);
        let next = (at + 1 < blocks.len()).then_some(Position { block: at + 1, offset: 0 });
        let candidate = attempt(&accepted, next);
        if candidate.1 > max_tokens {
            accepted.pop();
            break;
        }
        best = Some(candidate);
        at += 1;
    }
    if at >= blocks.len() {
        let done = best.unwrap_or_else(|| attempt(&[], None));
        return if done.1 <= max_tokens { Ok(done.0) } else { Err(too_small()) };
    }

    // Something did not fit. Split it if the response would otherwise be under half full.
    if best.as_ref().is_none_or(|b| b.1 * 2 < max_tokens) {
        let block = rest(at).expect("block exists");
        let base = if at == start.block { start.offset } else { 0 };
        let (mut low, mut high) = (1usize, block.text.len().saturating_sub(1));
        let mut split: Option<String> = None;
        while low <= high {
            let middle = low + (high - low) / 2;
            let end = cut(&block.text, middle);
            if end == 0 {
                low = middle + 1;
                continue;
            }
            let mut text = block.text[..end].trim_end_matches('\n').to_string();
            text.push_str("\n[block continues]");
            let mut trial = accepted.clone();
            trial.push(Block { text, ..block.clone() });
            let candidate = attempt(&trial, Some(Position { block: at, offset: base + end }));
            if candidate.1 <= max_tokens {
                split = Some(candidate.0);
                low = middle + 1;
            } else if middle == 0 {
                break;
            } else {
                high = middle - 1;
            }
        }
        if let Some(split) = split {
            return Ok(split);
        }
    }
    best.map(|b| b.0).ok_or_else(too_small)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header { url: "https://example.com/".into(), title: "T \"q\"".into(), retrieved_at: "2026-12-08T00:00:00Z".into(), notes: vec![], stale: false, partial: false }
    }

    fn blocks() -> Vec<Block> {
        let make = |kind, text: &str| Block { kind, text: text.into(), lang: String::new() };
        vec![
            make(Kind::Heading, "# Title"),
            make(Kind::Code, &"    let x = \"\\\\ \u{15f}\";\n".repeat(60)),
            make(Kind::Text, &"A sentence with words. ".repeat(80)),
            make(Kind::Text, "End."),
        ]
    }

    /// Follows the cursor to the end and checks that every call stays within the limit,
    /// moves forward, and that nothing is lost.
    #[test]
    fn every_page_fits_and_the_cursor_reaches_the_end() {
        let blocks = blocks();
        for json in [false, true] {
            // The JSON around the text costs over 100 by itself.
            for max in [if json { 200 } else { 90usize }, 400, 5000] {
                let mut position = Position::default();
                let mut seen = String::new();
                for _ in 0..1000 {
                    let out = match pack(&header(), &blocks, position, max, json, |p| p.to_text()) {
                        Ok(out) => out,
                        Err(f) => panic!("{max}: {f:?}"),
                    };
                    assert!(estimate(&out) <= max, "{max} {json}: {}", estimate(&out));
                    let next = if json {
                        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
                        for block in value["blocks"].as_array().unwrap() {
                            seen.push_str(block["text"].as_str().unwrap());
                        }
                        value["next"].as_str().map(str::to_string)
                    } else {
                        seen.push_str(&out);
                        out.lines().find_map(|l| l.strip_prefix("next: ")).map(str::to_string)
                    };
                    let Some(next) = next else { break };
                    let next = Position::parse(&next).unwrap();
                    assert!((next.block, next.offset) > (position.block, position.offset));
                    position = next;
                }
                assert!(seen.contains("End."), "{max} {json}");
            }
        }
    }

    #[test]
    fn freshness_and_conflicts_are_labeled() {
        let value = |header: &Header| -> serde_json::Value {
            serde_json::from_str(&pack(header, &blocks(), Position::default(), 5000, true, |p| p.to_text()).unwrap()).unwrap()
        };
        let live = value(&header());
        assert_eq!(live["freshness"], "live");
        assert!(live.get("conflicts").is_none());
        let notes = vec!["freshness: cached (saved copy)".to_string(), "conflict: [2.4] vs [2.1]".to_string()];
        let cached = value(&Header { notes, ..header() });
        assert_eq!(cached["freshness"], "cached");
        assert_eq!(cached["conflicts"][0], "[2.4] vs [2.1]");
        assert_eq!(value(&Header { stale: true, ..header() })["freshness"], "stale");
    }

    /// Speed: the ceiling is far above what any of the three systems needs, so only a large
    /// slowdown (such as a quadratic loop) fails. The time is printed in the CI log.
    #[test]
    fn speed_pack() {
        let many: Vec<Block> = (0..2000)
            .map(|i| Block { kind: Kind::Text, text: format!("Paragraph {i}: {}", "some ordinary words here. ".repeat(8)), lang: String::new() })
            .collect();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            pack(&header(), &many, Position::default(), 2000, false, |p| p.to_text()).unwrap();
        }
        let took = started.elapsed();
        println!("speed_pack: 20 packs of 2000 blocks in {took:?}");
        assert!(took.as_secs() < 30, "{took:?}");
    }

    #[test]
    fn impossible_budget_is_an_error() {
        let failure = pack(&header(), &blocks(), Position::default(), 5, false, |p| p.to_text()).unwrap_err();
        assert_eq!(failure.status, Status::BudgetTooSmall);
        let failure = pack(&header(), &blocks(), Position::default(), 90, true, |p| p.to_text()).unwrap_err();
        assert_eq!(failure.status, Status::BudgetTooSmall);
    }
}
