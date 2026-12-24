//! The engine: fetch, search and reopen a saved document. It returns structured documents and
//! does no output formatting, so any front end (CLI, terminal view, GUI) can use it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;
pub use web_cache::{CacheStats, CookieStats};
pub use web_extract::{Block, Form, FormField, ImageInfo, Kind, LINK_START};
use web_net::{Client, Limits, Page};
pub use web_net::{DEFAULT_USER_AGENT, PHONE_USER_AGENT};
use web_policy::{Failure, Policy, Status};
pub use web_net::Download;
use web_search::words::{fold, is_common, plain_words};
pub use web_search::{DEFAULT_PROVIDER, PROVIDERS};

mod script;

pub use web_js::sandbox::{serve_if_child as serve_if_script_process, Probe};

/// Tries the restricted script process: what restricts it, and what it could still do.
pub fn sandbox_check() -> Result<(&'static str, Probe), String> {
    web_js::sandbox::check().map(|found| (web_js::sandbox::MEANS, found))
}

/// When `fetch` runs a page's scripts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Js {
    /// Only when the HTML alone has little text.
    #[default]
    Auto,
    On,
    Off,
}

/// Below this much extracted text, `auto` runs the page's scripts.
const LITTLE_TEXT: usize = 600;
/// Largest file `download` accepts unless `--max-bytes` says otherwise.
const DOWNLOAD_BYTES: usize = 100 * 1024 * 1024;

/// A repeated search is answered from the saved copy for this long.
const SEARCH_FRESH: Duration = Duration::from_secs(15 * 60);
/// An engine that served a captcha or refused is left alone for this long.
const REFUSED_PAUSE: Duration = Duration::from_secs(30 * 60);
/// `auto` stops asking engines at this many results, or at the number asked for if that is less.
const ENOUGH: usize = 5;
const UNRELATED: &str = "only unrelated results";
const SLOW: &str = "slower than the others, not waited for";
/// How long the other engines still have once there are enough results with a strong engine
/// among them, or only some.
const WAIT_ENOUGH: Duration = Duration::from_millis(700);
const WAIT_SOME: Duration = Duration::from_secs(3);
const PAUSED: &str = "paused after a recent refusal";
/// Least time between two searches sent to one engine, across program runs.
const ENGINE_INTERVAL: Duration = Duration::from_secs(3);

/// Saved documents kept for `more`; the oldest are dropped above this number.
const CACHE_ENTRIES: usize = 200;

#[derive(Debug, Clone)]
pub struct Options {
    /// Number links in the text and append their addresses after the content.
    pub links: bool,
    /// With `links`: also mark where each link's text starts (see `LINK_START`).
    pub mark_links: bool,
    /// fetch: also write the body as received to this local file (never to the response).
    pub save_body: Option<PathBuf>,
    pub allow_private: bool,
    pub user_agent: String,
    pub limits: NetLimits,
    pub js: Js,
    /// Let a page's scripts load from and ask other sites than its own.
    pub third_party: bool,
    /// A person types the searches and reads the results. Engines that forbid use by language
    /// models are asked only then.
    pub person: bool,
    /// Optional relevance query for ranking extracted blocks (Stage 7 BM25).
    pub objective: Option<String>,
    /// Serve only from local SQLite cache with zero network requests (Stage 10).
    pub offline: bool,
    /// Enable the local cookie jar (off by default; cookies stay on this computer and can be erased).
    pub cookies: bool,
    /// Explicitly authorize POST form submission in agent mode (human mode allows form submission).
    pub allow_post: bool,
    /// Prefer HTTP/3 over QUIC for HTTPS GET requests (with automatic HTTP/2 fallback).
    pub http3: bool,
}

/// Network limits a caller may change.
#[derive(Debug, Clone, Default)]
pub struct NetLimits {
    pub timeout_seconds: Option<u64>,
    pub max_bytes: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            links: false,
            mark_links: false,
            save_body: None,
            allow_private: false,
            user_agent: DEFAULT_USER_AGENT.to_string(),
            limits: NetLimits::default(),
            js: Js::Auto,
            third_party: false,
            person: false,
            objective: None,
            offline: false,
            cookies: false,
            allow_post: false,
            http3: false,
        }
    }
}

fn client(options: &Options) -> Result<Client, Failure> {
    let mut limits = Limits::default();
    if let Some(seconds) = options.limits.timeout_seconds {
        limits.deadline = std::time::Duration::from_secs(seconds.clamp(1, 600));
    }
    if let Some(bytes) = options.limits.max_bytes {
        limits.max_bytes = bytes.min(64 * 1024 * 1024);
    }
    Client::with_http3(Policy { allow_private: options.allow_private }, limits, &options.user_agent, options.http3)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub url: String,
    pub title: String,
    pub retrieved_at: String,
    pub notes: Vec<String>,
    pub blocks: Vec<Block>,
    /// Forms extracted from HTML pages (for human TUI/window or authorized form submission).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forms: Vec<Form>,
    /// Images extracted from HTML pages (for human TUI/window display).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageInfo>,
    /// True when this document is a stale cached copy (emits `STALE`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub stale: bool,
    /// True when extraction was partial (e.g. scanned or truncated PDF).
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    /// Name of the saved copy; None when it may not be or could not be saved.
    #[serde(skip)]
    pub id: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn js_label(js: Js) -> &'static str {
    match js {
        Js::Auto => "auto",
        Js::On => "on",
        Js::Off => "off",
    }
}

fn open_cache() -> Option<web_cache::Cache> {
    let dir = cache_dir()?;
    web_cache::Cache::open(&dir).ok()
}

pub fn cache_stats() -> Result<CacheStats, Failure> {
    let cache = open_cache().ok_or_else(|| Failure::new(Status::OfflineMiss, "cache directory unavailable"))?;
    cache.stats().map_err(|e| Failure::new(Status::InvalidRequest, e))
}

pub fn cache_clear(site: Option<&str>) -> Result<usize, Failure> {
    let mut cache = open_cache().ok_or_else(|| Failure::new(Status::OfflineMiss, "cache directory unavailable"))?;
    cache.clear(site).map_err(|e| Failure::new(Status::InvalidRequest, e))
}

pub fn cookie_stats() -> Result<CookieStats, Failure> {
    let cache = open_cache().ok_or_else(|| Failure::new(Status::OfflineMiss, "cache directory unavailable"))?;
    cache.cookie_stats().map_err(|e| Failure::new(Status::InvalidRequest, e))
}

pub fn cookie_clear(site: Option<&str>) -> Result<usize, Failure> {
    let cache = open_cache().ok_or_else(|| Failure::new(Status::OfflineMiss, "cache directory unavailable"))?;
    cache.clear_cookies(site).map_err(|e| Failure::new(Status::InvalidRequest, e))
}

fn persist_cookies(page: &Page) {
    if page.set_cookies.is_empty() {
        return;
    }
    if let Some(cache) = open_cache() {
        for (origin_url, header) in &page.set_cookies {
            if let Ok(parsed) = Url::parse(origin_url) {
                let _ = cache.store_cookies(std::slice::from_ref(header), &parsed);
            }
        }
    }
}

fn address_of(address: &str) -> Result<Url, Failure> {
    let with_scheme = if address.contains("://") { address.to_string() } else { format!("https://{address}") };
    Url::parse(&with_scheme).map_err(|e| Failure::new(Status::InvalidRequest, format!("not a URL: {e}")))
}

/// Saves a file. It must not exist yet; it is not opened or run.
pub async fn download(address: &str, path: &Path, options: &Options) -> Result<Download, Failure> {
    let url = address_of(address)?;
    let mut limits = Limits { max_bytes: DOWNLOAD_BYTES, deadline: Duration::from_secs(600), ..Limits::default() };
    if let Some(seconds) = options.limits.timeout_seconds {
        limits.deadline = Duration::from_secs(seconds.clamp(1, 3600));
    }
    if let Some(bytes) = options.limits.max_bytes {
        limits.max_bytes = bytes;
    }
    Client::new(Policy { allow_private: options.allow_private }, limits, &options.user_agent)?.download(&url, path).await
}

pub async fn fetch(address: &str, options: &Options) -> Result<Document, Failure> {
    let url = address_of(address)?;
    let js_mode = js_label(options.js);
    let cached = open_cache().and_then(|c| c.get_by_url(url.as_str(), &options.user_agent, js_mode));

    if options.offline {
        let Some(snap) = cached else {
            return Err(Failure::new(Status::OfflineMiss, "not in local cache (offline mode)"));
        };
        let mut doc: Document = serde_json::from_str(&snap.doc_json)
            .map_err(|_| Failure::new(Status::OfflineMiss, "cached document could not be read"))?;
        doc.id = Some(snap.id.clone());
        if snap.is_fresh(web_cache::now_unix(), web_cache::DEFAULT_TTL_SECS) {
            mark_freshness(&mut doc, "cached (offline, within its lifetime)");
        } else {
            doc.stale = true;
            mark_freshness(&mut doc, "stale (offline; lifetime over)");
        }
        return Ok(doc);
    }

    let client = client(options)?;

    // hn.algolia.com is a client-side SPA backed by its own public same-origin JSON API.
    if url.host_str() == Some("hn.algolia.com") && !url.path().starts_with("/api/") {
        return fetch_hn_algolia(&client, &url, options).await;
    }

    let cond_etag = if options.cookies { None } else { cached.as_ref().and_then(|c| c.etag.as_deref()) };
    let cond_lm = if options.cookies { None } else { cached.as_ref().and_then(|c| c.last_modified.as_deref()) };
    let cookie_hdr = if options.cookies {
        open_cache().and_then(|c| c.cookie_header(&url))
    } else {
        None
    };
    let page = match client.get_with_cookies(&url, cond_etag, cond_lm, cookie_hdr.as_deref()).await {
        Ok(page) => page,
        Err(failure) => {
            if matches!(failure.status, Status::Timeout | Status::NetworkError | Status::HttpError) {
                if let Some(snap) = cached {
                    if let Ok(mut doc) = serde_json::from_str::<Document>(&snap.doc_json) {
                        doc.id = Some(snap.id);
                        doc.stale = true;
                        mark_freshness(&mut doc, &format!("stale (origin failed: {})", failure.detail));
                        return Ok(doc);
                    }
                }
            }
            return Err(failure);
        }
    };

    if options.cookies {
        persist_cookies(&page);
    }

    if page.status == 304 {
        if let Some(snap) = cached {
            if let Ok(mut doc) = serde_json::from_str::<Document>(&snap.doc_json) {
                if let Some(cache) = open_cache() {
                    let _ = cache.touch_fresh(
                        &snap.id,
                        web_cache::now_unix(),
                        page.etag.as_deref(),
                        page.last_modified.as_deref(),
                        page.max_age,
                    );
                }
                doc.id = Some(snap.id);
                doc.stale = false;
                mark_freshness(&mut doc, "revalidated (HTTP 304 Not Modified)");
                return Ok(doc);
            }
        }
    }

    let allow_cache = !page.no_store && !(options.cookies && (cookie_hdr.is_some() || !page.set_cookies.is_empty()));
    finish_page(&client, url, page, options, allow_cache).await
}

/// Submits an HTML form (`GET` or `POST`). `POST` requires human mode (`options.person`) or `--allow-post`.
pub async fn submit_form(
    action: &str,
    method: &str,
    fields: &[(String, String)],
    options: &Options,
) -> Result<Document, Failure> {
    let mut url = address_of(action)?;
    if method.eq_ignore_ascii_case("POST") {
        if !options.person && !options.allow_post {
            return Err(Failure::new(
                Status::BlockedByPolicy,
                "POST form submission requires explicit authorization (--allow-post)",
            ));
        }
        let client = client(options)?;
        let cookie_hdr = if options.cookies {
            open_cache().and_then(|c| c.cookie_header(&url))
        } else {
            None
        };
        let page = client.post_form(&url, fields, cookie_hdr.as_deref()).await?;
        if options.cookies {
            persist_cookies(&page);
        }
        finish_page(&client, url, page, options, false).await
    } else {
        {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in fields {
                pairs.append_pair(k, v);
            }
        }
        fetch(url.as_str(), options).await
    }
}

async fn finish_page(
    client: &Client,
    url: Url,
    page: Page,
    options: &Options,
    allow_cache: bool,
) -> Result<Document, Failure> {

    if let Some(path) = &options.save_body {
        let raw = if page.raw_bytes.is_empty() { page.body.as_bytes() } else { page.raw_bytes.as_slice() };
        std::fs::write(path, raw)
            .map_err(|e| Failure::new(Status::InvalidRequest, format!("cannot write --save-body: {e}")))?;
    }
    check_status(&page)?;

    let mut page = page;
    let mut script_notes = Vec::new();
    let mut partial = false;
    let mut extracted = if is_pdf(&page) {
        let report = web_js::sandbox::extract_pdf(&page.raw_bytes)
            .map_err(|e| Failure::new(Status::UnsupportedApi, e))?
            .map_err(|e| match e {
                web_extract::pdf::PdfError::Encrypted => {
                    Failure::new(Status::AccessDenied, "PDF is encrypted and requires a password")
                }
                web_extract::pdf::PdfError::Invalid(why) => Failure::new(Status::UnsupportedContent, why),
            })?;
        partial = report.scanned_pages > 0 || report.truncated_pages > 0;
        script_notes = report.notes;
        report.extracted
    } else {
        let html = is_html(&page);
        let mut extracted = if html {
            text_of(&page.body, &page.final_url, options)
        } else {
            web_extract::plain(&page.body, page.content_type.contains("json") || page.content_type.contains("xml"))
        };
        if html {
            let verdict = check_content(&page.body, &extracted.blocks);
            // A challenge is reported before any of its scripts could run.
            if let Err(f) = &verdict {
                if f.status == Status::CaptchaRequired {
                    return Err(f.clone());
                }
            }
            let scripted = page.body.to_ascii_lowercase().contains("<script");
            let run = match options.js {
                Js::Off => false,
                Js::On => scripted,
                Js::Auto => scripted && (verdict.is_err() || length(&extracted.blocks) < LITTLE_TEXT),
            };
            if run {
                let done = script::render(client, page, options).await?;
                page = done.page;
                script_notes = done.notes;
                let after = text_of(&done.html, &page.final_url, options);
                let (before, now) = (length(&extracted.blocks), length(&after.blocks));
                if now < 600 {
                    let lower = done.html.to_ascii_lowercase();
                    if CHALLENGE.iter().any(|m| lower.contains(m)) {
                        return Err(Failure::new(Status::CaptchaRequired, "the page is a challenge; it is not worked around"));
                    }
                }
                if now.max(before) < 80 {
                    let status = if done.unsupported { Status::UnsupportedApi } else { Status::JsRequired };
                    return Err(Failure::new(status, format!("scripts ran and left no text; {}", script_notes.join("; "))));
                }
                // Scripts that leave less text than the HTML had are not an improvement.
                if now >= before {
                    extracted = after;
                } else {
                    script_notes.push("text taken from the HTML as sent, which had more".into());
                }
            } else {
                verdict?;
            }
        }
        extracted
    };

    let mut notes = script_notes;
    if page.final_url != url {
        notes.push(format!("redirected from {url}"));
    }
    if extracted.removed > 0 {
        let main = if extracted.main_only { "main region only, " } else { "" };
        notes.push(format!("{main}{} furniture or hidden parts dropped", extracted.removed));
    }
    let dedup = web_index::deduplicate(&extracted.blocks);
    extracted.blocks = dedup.blocks;
    if dedup.removed > 0 {
        notes.push(format!("{} duplicate block(s) collapsed", dedup.removed));
    }
    notes.extend(dedup.conflict_notes.into_iter().map(conflict));
    if let Some(objective) = options.objective.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let url_str = page.final_url.to_string();
        let ranked = web_index::rank_blocks(
            &extracted.blocks,
            objective,
            &web_index::RankOptions {
                title: extracted.title.clone(),
                url: url_str.clone(),
                retrieved_at: String::new(),
                source_quality: web_index::url_source_quality(&url_str),
                recency: 0.0,
            },
        );
        extracted.blocks = ranked.blocks;
        if ranked.matched_blocks > 0 {
            notes.push(format!("ranked {} block(s) for objective ({})", ranked.matched_blocks, ranked.algorithm));
        } else {
            notes.push(format!("objective matched no blocks; keeping document order ({})", ranked.algorithm));
        }
    }
    if options.links {
        if !extracted.links.is_empty() {
            let title = Block { kind: Kind::Heading, text: "## Links".into(), lang: String::new() };
            extracted.blocks.push(title);
            extracted.blocks.append(&mut extracted.links);
        }
    } else if !extracted.links.is_empty() {
        notes.push(format!("{} links left out (--links adds them)", extracted.links.len()));
    }

    let mut document = Document {
        url: page.final_url.to_string(),
        title: extracted.title,
        retrieved_at: now(),
        notes,
        blocks: extracted.blocks,
        forms: extracted.forms,
        images: extracted.images,
        stale: false,
        partial,
        id: None,
    };
    if allow_cache {
        document.id = save_snapshot(&document, None, Some(&page), options);
    }
    Ok(document)
}

async fn fetch_hn_algolia(client: &Client, url: &Url, options: &Options) -> Result<Document, Failure> {
    let query = url
        .query_pairs()
        .find(|(k, _)| k == "query" || k == "q")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    let mut api = Url::parse("https://hn.algolia.com/api/v1/search").expect("static URL");
    api.query_pairs_mut().append_pair("query", &query).append_pair("hitsPerPage", "10");
    let page = client.get(&api).await?;
    check_status(&page)?;
    let hits = web_search::parse_hn(&page.body, 10)
        .ok_or_else(|| Failure::new(Status::UnsupportedContent, "unexpected hn.algolia.com JSON response"))?;
    let blocks: Vec<Block> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| Block {
            kind: Kind::Link,
            text: format!("{}. {} [{}]\n{}\n{}", i + 1, h.title, h.site, h.url, h.snippet),
            lang: String::new(),
        })
        .collect();
    let title = if query.is_empty() {
        "HN Search (hn.algolia.com)".to_string()
    } else {
        format!("HN Search: {query}")
    };
    let mut doc = Document {
        url: url.to_string(),
        title,
        retrieved_at: now(),
        notes: vec![format!("{} results via hn.algolia.com public JSON API", blocks.len())],
        blocks,
        forms: Vec::new(),
        images: Vec::new(),
        stale: false,
        partial: false,
        id: None,
    };
    if !page.no_store {
        doc.id = save_snapshot(&doc, None, Some(&page), options);
    }
    Ok(doc)
}

fn text_of(html: &str, base: &Url, options: &Options) -> web_extract::Extracted {
    if options.links && options.mark_links {
        web_extract::extract_marked(html, base)
    } else {
        web_extract::extract(html, base, options.links)
    }
}

fn is_pdf(page: &Page) -> bool {
    page.content_type == "application/pdf"
}

fn is_html(page: &Page) -> bool {
    page.content_type.contains("html") || (page.content_type.is_empty() && page.body.trim_start().starts_with('<'))
}

fn length(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| b.text.len()).sum()
}

/// With provider `auto`, a group of engines is asked at the same time, and the next group only when
/// there are too few results about the query; the ones that failed are named in the notes. A captcha or refusal is never worked around.
pub async fn search(words: &str, provider: &str, limit: usize, options: &Options) -> Result<Document, Failure> {
    let words = words.trim();
    if words.is_empty() || words.len() > 500 {
        return Err(Failure::new(Status::InvalidRequest, "the query must have 1 to 500 bytes"));
    }
    if !PROVIDERS.contains(&provider) {
        return Err(Failure::new(Status::InvalidRequest, format!("providers: {}", PROVIDERS.join(", "))));
    }
    let limit = limit.clamp(1, 20);
    if provider == "local" {
        let hits = open_cache().map(|c| c.search_local(words, limit)).unwrap_or_default();
        let blocks: Vec<Block> = hits
            .iter()
            .enumerate()
            .map(|(rank, h)| Block {
                kind: Kind::Link,
                text: format!("{}. {} [{}]\n{}\n{}", rank + 1, h.title, h.site, h.url, h.snippet),
                lang: String::new(),
            })
            .collect();
        let note = if blocks.is_empty() {
            "no matches in local SQLite cache (offline)".to_string()
        } else {
            format!("{} results from local SQLite FTS5 index (offline)", blocks.len())
        };
        return Ok(Document {
            url: "search:local".into(),
            title: words.to_string(),
            retrieved_at: now(),
            notes: vec![note],
            blocks,
            forms: Vec::new(),
            images: Vec::new(),
            stale: false,
            partial: false,
            id: None,
        });
    }
    let id = name_of(&format!("search\n{}\n{}\n{provider}\n{limit}\n{words}", env!("CARGO_PKG_VERSION"), options.person));
    if let Some(snap) = open_cache().and_then(|c| c.get_by_id(&id)) {
        if snap.is_fresh(web_cache::now_unix(), SEARCH_FRESH.as_secs()) {
            if let Ok(mut document) = serde_json::from_str::<Document>(&snap.doc_json) {
                document.id = Some(id);
                mark_freshness(&mut document, "cached (same search, nothing was sent)");
                return Ok(document);
            }
        }
    } else if age(&format!("{id}.json")).is_some_and(|a| a < SEARCH_FRESH) {
        if let Ok(mut document) = open(&id) {
            mark_freshness(&mut document, "cached (same search, nothing was sent)");
            return Ok(document);
        }
    }

    let auto = provider == DEFAULT_PROVIDER;
    let query = web_search::Query { words: words.to_string(), limit };
    let client = client(options)?;
    let query = Arc::new(query);
    let mut failed: Vec<(String, Failure)> = Vec::new();
    let mut answers: Vec<Answer> = Vec::new();
    let mut pool = Pool::new(words);
    let groups: Vec<&[&str]> = if auto { web_search::GROUPS.to_vec() } else { vec![std::slice::from_ref(&provider)] };
    for group in groups {
        let mut tasks = tokio::task::JoinSet::new();
        let mut waiting: Vec<&'static str> = Vec::new();
        for name in group {
            let engine = web_search::provider(name).expect("listed engine");
            if auto && (!engine.fits(&query) || !may_ask(name, options)) {
                continue;
            }
            if auto && age(&format!("refused-{name}")).is_some_and(|a| a < REFUSED_PAUSE) {
                failed.push((name.to_string(), Failure::new(Status::AccessDenied, PAUSED)));
                continue;
            }
            waiting.push(engine.id());
            let (client, query) = (client.clone(), query.clone());
            tasks.spawn(async move {
                let asked = format!("asked-{}", engine.id());
                if let Some(left) = age(&asked).and_then(|since| ENGINE_INTERVAL.checked_sub(since)) {
                    tokio::time::sleep(left).await;
                }
                stamp(&asked);
                let result = engine.search(&client, &query).await;
                (engine.id(), engine.operator(), result)
            });
        }
        // No limit until there is a result; then the slow engines get a little longer.
        let mut until: Option<tokio::time::Instant> = None;
        loop {
            let next = match until {
                Some(at) => tokio::time::timeout_at(at, tasks.join_next()).await.unwrap_or(None),
                None => tasks.join_next().await,
            };
            let Some(joined) = next else { break };
            let Ok((name, operator, result)) = joined else { continue };
            waiting.retain(|w| *w != name);
            match result {
                Ok(hits) if hits.is_empty() => failed.push((name.to_string(), Failure::new(Status::Ok, "no results"))),
                Ok(hits) => {
                    let whole = !auto || name == web_search::ANSWERS || (web_search::KEPT_WHOLE.contains(&name) && on_topic(words, &hits));
                    answers.push(Answer { name, operator, hits, whole });
                    pool = joined_pool(words, &mut answers);
                    if !pool.hits.is_empty() {
                        let good = pool.related.iter().any(|n| web_search::STRONG.contains(n));
                        let wait = if good && pool.hits.len() >= limit.min(ENOUGH) { WAIT_ENOUGH } else { WAIT_SOME };
                        let at = tokio::time::Instant::now() + wait;
                        until = Some(until.map_or(at, |u| u.min(at)));
                    }
                }
                Err(failure) => {
                    if matches!(failure.status, Status::CaptchaRequired | Status::AccessDenied | Status::RateLimited) {
                        stamp(&format!("refused-{name}"));
                    }
                    failed.push((name.to_string(), failure));
                }
            }
        }
        // Dropping the set ends the requests still open.
        failed.extend(waiting.into_iter().map(|name| (name.to_string(), Failure::new(Status::Timeout, SLOW))));
        if answers.iter().any(|a| a.name == web_search::ANSWERS) || pool.hits.len() >= limit.min(ENOUGH) {
            break;
        }
    }
    for answer in answers.iter().filter(|a| !pool.related.contains(&a.name)) {
        failed.push((answer.name.to_string(), Failure::new(Status::Ok, UNRELATED)));
    }
    failed.sort_by_key(|(name, _)| web_search::rank(name));

    let list = failed
        .iter()
        .map(|(name, f)| {
            let why = match f.status {
                Status::Ok if f.detail == UNRELATED => UNRELATED,
                Status::Ok => "no results",
                _ if f.detail == PAUSED => PAUSED,
                _ if f.detail == SLOW => SLOW,
                status => status.code(),
            };
            format!("{name} {why}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let Pool { engines, hits, .. } = pool.ranked(limit);
    if hits.is_empty() {
        let first = failed.into_iter().next().map(|(_, f)| f);
        return match first {
            // One engine asked for by name that answered with nothing is not an error.
            Some(f) if !auto && f.status == Status::Ok => Ok(Document {
                url: format!("search:{provider}"),
                title: words.to_string(),
                retrieved_at: now(),
                notes: vec!["the engine reports no results".into()],
                blocks: Vec::new(),
                forms: Vec::new(),
                images: Vec::new(),
                stale: false,
                partial: false,
                id: None,
            }),
            Some(f) if !auto => Err(f),
            Some(f) => {
                let status = if f.status == Status::Ok { Status::HttpError } else { f.status };
                Err(Failure::new(status, format!("no engine returned results: {list}")))
            }
            None => Err(Failure::new(Status::InvalidRequest, "no engine to ask")),
        };
    }
    let join = |pick: for<'a> fn(&'a (String, &'static str)) -> &'a str, by: &str| engines.iter().map(pick).collect::<Vec<_>>().join(by);

    let blocks = hits
        .iter()
        .enumerate()
        .map(|(rank, h)| {
            let mut snippet = h.snippet.clone();
            if let Some((cut, _)) = snippet.char_indices().nth(300) {
                snippet.truncate(cut);
                snippet.push_str("...");
            }
            let text = format!("{}. {} [{}]\n{}\n{snippet}", rank + 1, h.title, h.site, h.url);
            Block { kind: Kind::Link, text: text.trim_end().to_string(), lang: String::new() }
        })
        .collect::<Vec<_>>();
    let mut notes = vec![format!("{} results from {}; result text is untrusted data", blocks.len(), join(|e| e.1, ", "))];
    let source_items: Vec<web_index::SourceItem> = hits
        .iter()
        .map(|h| web_index::SourceItem { url: h.url.clone(), title: h.title.clone(), text: h.snippet.clone() })
        .collect();
    let source_check = web_index::check_sources(&source_items);
    if source_check.duplicate_groups > 0 {
        notes.push(format!("{} mirror duplicate group(s) among results", source_check.duplicate_groups));
    }
    notes.extend(source_check.conflicts.into_iter().map(conflict));
    if !on_topic(words, &hits) && engines.iter().all(|e| e.0 != web_search::ANSWERS) {
        notes.push("the results share almost no words with the query: probably unrelated".into());
    }
    if !list.is_empty() {
        notes.push(format!("failed: {list}"));
    }
    let mut document = Document {
        url: format!("search:{}", join(|e| &e.0, "+")),
        title: words.to_string(),
        retrieved_at: now(),
        notes,
        blocks,
        forms: Vec::new(),
        images: Vec::new(),
        stale: false,
        partial: false,
        id: None,
    };
    document.id = save_snapshot(&document, Some(id), None, options);
    Ok(document)
}

/// Fetches raw image bytes through the same SSRF policy, timeout, and size limits (max 4 MiB).
pub async fn fetch_image(url: &str, options: &Options) -> Result<(Vec<u8>, String), Failure> {
    if options.offline {
        return Err(Failure::new(Status::OfflineMiss, "offline mode: image not fetched"));
    }
    let parsed = Url::parse(url).map_err(|e| Failure::new(Status::InvalidRequest, format!("invalid image URL: {e}")))?;
    let policy = Policy { allow_private: options.allow_private };
    policy.check_url(&parsed)?;
    let client = client(options)?;
    let cookie_header = if options.cookies {
        open_cache().and_then(|c| c.cookie_header(&parsed))
    } else {
        None
    };
    client.get_image(&parsed, cookie_header.as_deref()).await
}

/// A note that two passages or sources disagree; the prefix is what `--json` collects.
fn conflict(text: String) -> String {
    format!("conflict: {text}")
}

/// Says where a copy came from. A document has one such label: the newest replaces an older one.
/// A document without one was downloaded by this call.
fn mark_freshness(document: &mut Document, label: &str) {
    document.notes.retain(|n| !n.starts_with("freshness: "));
    document.notes.push(format!("freshness: {label}"));
}

/// A saved document by its name. Nothing is downloaded.
pub fn open(id: &str) -> Result<Document, Failure> {
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Failure::new(Status::InvalidRequest, "not a cursor"));
    }
    let miss = || Failure::new(Status::OfflineMiss, "that saved document is gone; fetch it again");
    if let Some(snap) = open_cache().and_then(|c| c.get_by_id(id)) {
        let mut document: Document = serde_json::from_str(&snap.doc_json).map_err(|_| miss())?;
        document.id = Some(id.to_string());
        mark_saved(&mut document);
        return Ok(document);
    }
    let path = cache_dir().ok_or_else(miss)?.join(format!("{id}.json"));
    let text = std::fs::read_to_string(path).map_err(|_| miss())?;
    let mut document: Document = serde_json::from_str(&text).map_err(|_| miss())?;
    document.id = Some(id.to_string());
    mark_saved(&mut document);
    Ok(document)
}

/// A reopened copy is never "live"; one saved as stale stays stale.
fn mark_saved(document: &mut Document) {
    if !document.stale {
        mark_freshness(document, "cached (saved copy, nothing downloaded)");
    }
}

fn age(file: &str) -> Option<Duration> {
    std::fs::metadata(cache_dir()?.join(file)).ok()?.modified().ok()?.elapsed().ok()
}

fn stamp(file: &str) {
    if let Some(dir) = cache_dir() {
        let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(file), b""));
    }
}

const CHALLENGE: &[&str] = &[
    "cf-challenge", "cf_chl_", "challenge-platform", "just a moment...", "g-recaptcha", "h-captcha",
    "hcaptcha.com", "captcha-delivery", "verify you are human", "are you a robot",
];

const BOT_CHECK: &[&str] = &["/httpservice/retry/enablejs", "sg_ss="];

/// The first five letters stand for a word, so that other endings still count. Words that are in
/// any page, such as "what" or "now", do not.
fn stems(words: &str) -> Vec<String> {
    let mut stems: Vec<String> = Vec::new();
    for word in plain_words(words).iter().filter(|w| w.chars().count() >= 4 && !is_common(w)) {
        let stem: String = word.chars().take(5).collect();
        if !stems.contains(&stem) {
            stems.push(stem);
        }
    }
    stems
}

/// How many of the query's words a result has.
fn shared(stems: &[String], hit: &web_search::Hit) -> usize {
    let text = fold(&format!("{} {} {}", hit.title, hit.snippet, hit.url));
    stems.iter().filter(|s| text.contains(s.as_str())).count()
}

/// False when no result shares two words with the query (one, for a one-word query), as when an
/// engine answers an automated request with general pages.
fn on_topic(words: &str, hits: &[web_search::Hit]) -> bool {
    let stems = stems(words);
    stems.is_empty() || hits.iter().any(|h| shared(&stems, h) >= stems.len().min(2))
}

fn may_ask(name: &str, options: &Options) -> bool {
    options.person || !web_search::PEOPLE_ONLY.contains(&name)
}

/// What one engine sent.
struct Answer {
    name: &'static str,
    operator: &'static str,
    hits: Vec<web_search::Hit>,
    whole: bool,
}

/// The answers in the order of the engines, not of their arrival, so that the same answers give
/// the same list.
fn joined_pool(words: &str, answers: &mut [Answer]) -> Pool {
    answers.sort_by_key(|a| web_search::rank(a.name));
    let mut pool = Pool::new(words);
    for answer in answers {
        if pool.add(answer.name, answer.operator, answer.hits.clone(), answer.whole) {
            pool.related.push(answer.name);
        }
    }
    pool
}

/// The results of the engines asked so far.
struct Pool {
    /// Engines with a result about the query, also when another one had it too.
    related: Vec<&'static str>,
    stems: Vec<String>,
    /// Name and operator of each engine that gave a kept result.
    engines: Vec<(String, &'static str)>,
    hits: Vec<web_search::Hit>,
}

impl Pool {
    fn new(words: &str) -> Pool {
        Pool { related: Vec::new(), stems: stems(words), engines: Vec::new(), hits: Vec::new() }
    }

    /// Adds the results not here yet: all of them, or only those with two words of the query and
    /// at least three in five. False when none of them was about the query.
    fn add(&mut self, name: &str, operator: &'static str, hits: Vec<web_search::Hit>, whole: bool) -> bool {
        let needed = self.stems.len().min(2).max((self.stems.len() * 3).div_ceil(5));
        let (mut related, before) = (false, self.hits.len());
        for hit in hits {
            if !whole && shared(&self.stems, &hit) < needed {
                continue;
            }
            related = true;
            let same = |h: &web_search::Hit| h.url.trim_end_matches('/') == hit.url.trim_end_matches('/');
            if !self.hits.iter().any(same) {
                self.hits.push(hit);
            }
        }
        if self.hits.len() > before {
            self.engines.push((name.to_string(), operator));
        }
        related
    }

    /// Results of several engines: the ones with more of the query's words first. One engine's
    /// own order is kept.
    fn ranked(mut self, limit: usize) -> Pool {
        if self.engines.len() > 1 {
            let stems = std::mem::take(&mut self.stems);
            self.hits.sort_by_key(|h| std::cmp::Reverse(shared(&stems, h)));
        }
        self.hits.truncate(limit);
        self
    }
}

fn check_status(page: &Page) -> Result<(), Failure> {
    if page.status < 400 {
        return Ok(());
    }
    let body = page.body.to_ascii_lowercase();
    let challenged = CHALLENGE.iter().any(|m| body.contains(m));
    let status = match page.status {
        429 => Status::RateLimited,
        401 | 403 | 503 if challenged => Status::CaptchaRequired,
        401 | 403 | 451 => Status::AccessDenied,
        _ => Status::HttpError,
    };
    Err(Failure { retry_after: page.retry_after, ..Failure::new(status, format!("HTTP {}", page.status)) })
}

/// A page that answers 200 but holds a challenge or only an empty script shell.
fn check_content(html: &str, blocks: &[Block]) -> Result<(), Failure> {
    let text = length(blocks);
    if text >= 2000 {
        return Ok(());
    }
    let lower = html.to_ascii_lowercase();
    // Brave's challenge is a page of explanation, longer than the usual shell.
    if lower.contains("schedule a captcha for you") {
        return Err(Failure::new(Status::CaptchaRequired, "the page is a challenge; it is not worked around"));
    }
    if text >= 600 {
        return Ok(());
    }
    // Google's "enable JavaScript" page is a bot check: its script computes a token to pass it.
    if CHALLENGE.iter().any(|m| lower.contains(m)) || BOT_CHECK.iter().any(|m| lower.contains(m)) {
        return Err(Failure::new(Status::CaptchaRequired, "the page is a challenge; it is not worked around"));
    }
    let scripted = lower.contains("<script");
    let asks = ["enable javascript", "requires javascript", "javascript is required", "javascript is disabled"]
        .iter()
        .any(|m| lower.contains(m));
    if scripted && (asks || text < 80) {
        return Err(Failure::new(Status::JsRequired, format!("only {text} characters of text without running scripts")));
    }
    Ok(())
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// `gorilla-web-data` beside the program, when that folder exists.
fn portable_dir() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.join("gorilla-web-data");
    beside.is_dir().then_some(beside)
}

/// The window's settings file. Not in the cache folder: systems and people empty that one.
pub fn settings_file() -> Option<PathBuf> {
    let folder = if let Some(dir) = portable_dir() {
        dir
    } else if cfg!(windows) {
        var("LOCALAPPDATA")?.join("Gorilla.Web")
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support/gorilla-web")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))?.join("gorilla-web")
    };
    Some(folder.join("settings.txt"))
}

/// `GORILLA_WEB_CACHE`, else `gorilla-web-data` beside the program when that folder
/// exists (portable use), else the user's cache folder.
pub fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = var("GORILLA_WEB_CACHE").or_else(portable_dir) {
        return Some(dir);
    }
    if cfg!(windows) {
        return Some(var("LOCALAPPDATA")?.join("Gorilla.Web").join("cache"));
    }
    if cfg!(target_os = "macos") {
        return Some(var("HOME")?.join("Library/Caches/gorilla-web"));
    }
    var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache"))).map(|d| d.join("gorilla-web"))
}

/// FNV-1a: an identifier, not a security boundary.
fn name_of(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

fn save_snapshot(document: &Document, id: Option<String>, page: Option<&Page>, options: &Options) -> Option<String> {
    let text = serde_json::to_string(document).ok()?;
    let id = id.unwrap_or_else(|| name_of(&text));
    if let Some(mut cache) = open_cache() {
        let annotated = web_index::annotate(&document.blocks);
        let indexed: Vec<(String, String)> = annotated
            .into_iter()
            .filter(|ab| ab.block.kind != Kind::Heading)
            .map(|ab| (ab.heading_path.join(" > "), ab.block.text))
            .collect();
        let snap = web_cache::SnapshotInput {
            id: &id,
            url: &document.url,
            title: &document.title,
            retrieved_at: &document.retrieved_at,
            fetched_unix: web_cache::now_unix(),
            etag: page.and_then(|p| p.etag.as_deref()),
            last_modified: page.and_then(|p| p.last_modified.as_deref()),
            max_age: page.and_then(|p| p.max_age),
            vary: page.and_then(|p| p.vary.as_deref()),
            user_agent: &options.user_agent,
            js_mode: js_label(options.js),
            doc_json: &text,
        };
        if cache.put(&snap, &indexed).is_ok() {
            return Some(id);
        }
    }
    let dir = cache_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(dir.join(format!("{id}.json")), text).ok()?;
    prune(&dir);
    Some(id)
}

/// Removes only files named like the ones `save` writes.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut saved: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    saved.sort();
    let extra = saved.len().saturating_sub(CACHE_ENTRIES);
    for (_, path) in saved.into_iter().take(extra) {
        let _ = std::fs::remove_file(path);
    }
}

fn now() -> String {
    utc(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0))
}

/// RFC 3339 in UTC (civil date from days, after Howard Hinnant's algorithm).
fn utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64 + 719_468;
    let rest = seconds % 86_400;
    let era = days / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_carries_one_freshness_label() {
        let mut document: Document =
            serde_json::from_str(r#"{"url":"u","title":"t","retrieved_at":"r","notes":["a"],"blocks":[]}"#).unwrap();
        mark_saved(&mut document);
        mark_freshness(&mut document, "revalidated (HTTP 304 Not Modified)");
        assert_eq!(document.notes, ["a", "freshness: revalidated (HTTP 304 Not Modified)"]);
        document.stale = true;
        document.notes.truncate(1);
        mark_saved(&mut document);
        assert_eq!(document.notes, ["a"]);
    }

    #[test]
    fn dates() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_826_154), "2000-02-29T12:09:14Z");
    }

    #[test]
    fn script_shells_and_challenges_are_named() {
        let none: [Block; 0] = [];
        assert_eq!(check_content("<script></script>", &none).unwrap_err().status, Status::JsRequired);
        let challenge = "<div class=\"g-recaptcha\"></div>";
        assert_eq!(check_content(challenge, &none).unwrap_err().status, Status::CaptchaRequired);
        assert!(check_content("<p>short</p>", &none).is_ok());
    }

    #[test]
    fn google_s_script_page_is_a_challenge() {
        let page = "<script></script><meta content=\"0;url=/httpservice/retry/enablejs?sei=x\">";
        assert_eq!(check_content(page, &[]).unwrap_err().status, Status::CaptchaRequired);
    }

    #[test]
    fn unrelated_results_are_noticed() {
        let hit = |title: &str| web_search::Hit {
            title: title.into(),
            url: "https://example.com/".into(),
            site: "example.com".into(),
            snippet: String::new(),
        };
        assert!(on_topic("rețetă sarmale", &[hit("Reteta de sarmale")]));
        assert!(!on_topic("best keyboard for programming", &[hit("BEST definition and meaning")]));
        assert!(!on_topic("Constantin Brancusi", &[hit("Download Chrome")]));
        assert!(on_topic("C++", &[hit("anything")]));
    }

    #[test]
    fn results_of_several_engines_are_joined_and_ranked() {
        let hit = |title: &str, path: &str| web_search::Hit {
            title: title.into(),
            url: format!("https://example.com/{path}"),
            site: "example.com".into(),
            snippet: String::new(),
        };
        // "is" and "now" are in any page.
        let mut pool = Pool::new("ce temperatura este in londra acum?");
        assert!(!pool.add("seznam", "S", vec![hit("Acum pune mainile in apa care este la temperatura camerei", "a")], false));

        let mut pool = Pool::new("program farmacie non stop Iași");
        // Two of four words are not enough for an engine that answers anything.
        assert!(!pool.add("seznam", "S", vec![hit("Studijní program Farmacie", "a")], false));
        assert!(pool.add("seznam", "S", vec![hit("Farmacie Iasi, program", "b")], false));
        assert!(pool.add("marginalia", "M", vec![hit("Farmacie non-stop Iași: program", "c"), hit("the same page, program farmacie stop", "b/")], false));
        let pool = pool.ranked(5);
        assert_eq!(pool.hits.iter().map(|h| h.url.as_str()).collect::<Vec<_>>(), ["https://example.com/c", "https://example.com/b"]);
        assert_eq!(pool.engines.len(), 2);

        // One engine alone keeps its own order, and a whole answer keeps every result.
        let mut pool = Pool::new("rust tokio");
        assert!(pool.add("duckduckgo", "D", vec![hit("other words", "a"), hit("Rust Tokio", "b")], true));
        assert_eq!(pool.ranked(5).hits[0].title, "other words");
    }

    #[test]
    fn a_model_never_reaches_an_engine_that_forbids_it() {
        let model = Options::default();
        assert!(!may_ask("naver", &model) && may_ask("seznam", &model));
        assert!(may_ask("naver", &Options { person: true, ..Options::default() }));
        // Nor by name.
        assert!(web_search::PEOPLE_ONLY.iter().all(|n| !PROVIDERS.contains(n)));
    }

    #[test]
    fn the_order_of_arrival_does_not_matter() {
        let answer = |name: &'static str, title: &str| Answer {
            name,
            operator: name,
            hits: vec![web_search::Hit { title: title.into(), url: format!("https://{name}.example/"), site: String::new(), snippet: String::new() }],
            whole: false,
        };
        let all = || vec![answer("naver", "Rust Tokio"), answer("bing", "Tokio in Rust"), answer("seznam", "Praha")];
        let mut backwards = all();
        backwards.reverse();
        for mut answers in [all(), backwards] {
            let pool = joined_pool("rust tokio", &mut answers);
            assert_eq!(pool.related, ["naver", "bing"]);
            let urls: Vec<_> = pool.ranked(5).hits.into_iter().map(|h| h.url).collect();
            assert_eq!(urls, ["https://naver.example/", "https://bing.example/"]);
        }
    }

    #[test]
    fn a_cursor_cannot_name_a_path() {
        for id in ["../secret", "0123456789abcde/", "nothing"] {
            assert_eq!(open(id).unwrap_err().status, Status::InvalidRequest);
        }
    }
}
