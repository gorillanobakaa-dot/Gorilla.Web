//! The three operations an agent has: fetch, search and more.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;
use web_budget::{pack, Header, Position};
use web_extract::{Block, Kind};
use web_net::{Client, Limits, Page};
pub use web_net::DEFAULT_USER_AGENT;
use web_policy::{Failure, Policy, Status};
pub use web_search::{DEFAULT_PROVIDER, PROVIDERS};

/// Saved documents kept for `more`; the oldest are dropped above this number.
const CACHE_ENTRIES: usize = 200;

#[derive(Debug, Clone)]
pub struct Options {
    pub max_tokens: usize,
    pub json: bool,
    /// Append the page's links after its content.
    pub links: bool,
    /// fetch: also write the body as received to this local file (never to the response).
    pub save_body: Option<PathBuf>,
    /// Start position for a page that may not be saved.
    pub from: Option<String>,
    pub allow_private: bool,
    pub user_agent: String,
    pub limits: NetLimits,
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
            max_tokens: 2000,
            json: false,
            links: false,
            save_body: None,
            from: None,
            allow_private: false,
            user_agent: DEFAULT_USER_AGENT.to_string(),
            limits: NetLimits::default(),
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
    Client::new(Policy { allow_private: options.allow_private }, limits, &options.user_agent)
}

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    url: String,
    title: String,
    retrieved_at: String,
    notes: Vec<String>,
    blocks: Vec<Block>,
}

impl Snapshot {
    /// `id` is the saved copy's name, or None when this document may not be saved.
    fn respond(&self, id: Option<&str>, start: Position, options: &Options) -> Result<String, Failure> {
        let mut notes = self.notes.clone();
        if id.is_none() {
            notes.push("not saved (no-store or no cache folder): for the rest, repeat the command with --from <next>".into());
        }
        let header = Header { url: self.url.clone(), title: self.title.clone(), retrieved_at: self.retrieved_at.clone(), notes };
        pack(&header, &self.blocks, start, options.max_tokens, options.json, |p| match id {
            Some(id) => format!("{id}:{}", p.to_text()),
            None => p.to_text(),
        })
    }

    fn respond_saving(&self, may_save: bool, options: &Options) -> Result<String, Failure> {
        let start = match &options.from {
            Some(text) => {
                let tail = text.rsplit(':').next().unwrap_or(text);
                Position::parse(tail).ok_or_else(|| Failure::new(Status::InvalidRequest, "--from is not a position"))?
            }
            None => Position::default(),
        };
        let id = if may_save { save(self) } else { None };
        self.respond(id.as_deref(), start, options)
    }
}

pub async fn fetch(address: &str, options: &Options) -> Result<String, Failure> {
    let with_scheme = if address.contains("://") { address.to_string() } else { format!("https://{address}") };
    let url = Url::parse(&with_scheme).map_err(|e| Failure::new(Status::InvalidRequest, format!("not a URL: {e}")))?;
    let page = client(options)?.get(&url).await?;
    if let Some(path) = &options.save_body {
        std::fs::write(path, &page.body)
            .map_err(|e| Failure::new(Status::InvalidRequest, format!("cannot write --save-body: {e}")))?;
    }
    check_status(&page)?;

    let html = page.content_type.contains("html")
        || (page.content_type.is_empty() && page.body.trim_start().starts_with('<'));
    let mut extracted = if html {
        web_extract::extract(&page.body, &page.final_url)
    } else {
        web_extract::plain(&page.body, page.content_type.contains("json") || page.content_type.contains("xml"))
    };
    if html {
        check_content(&page.body, &extracted.blocks)?;
    }

    let mut notes = Vec::new();
    if page.final_url != url {
        notes.push(format!("redirected from {url}"));
    }
    if extracted.removed > 0 {
        let main = if extracted.main_only { "main region only, " } else { "" };
        notes.push(format!("{main}{} furniture or hidden parts dropped", extracted.removed));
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

    let snapshot = Snapshot {
        url: page.final_url.to_string(),
        title: extracted.title,
        retrieved_at: now(),
        notes,
        blocks: extracted.blocks,
    };
    snapshot.respond_saving(!page.no_store, options)
}

pub async fn search(words: &str, provider: &str, limit: usize, options: &Options) -> Result<String, Failure> {
    let words = words.trim();
    if words.is_empty() || words.len() > 500 {
        return Err(Failure::new(Status::InvalidRequest, "the query must have 1 to 500 bytes"));
    }
    let provider = web_search::provider(provider).ok_or_else(|| {
        Failure::new(Status::InvalidRequest, format!("unknown provider; known: {}", PROVIDERS.join(", ")))
    })?;
    let query = web_search::Query { words: words.to_string(), limit: limit.clamp(1, 20) };
    let hits = provider.search(&client(options)?, &query).await?;

    let blocks = hits
        .iter()
        .enumerate()
        .map(|(rank, h)| {
            let mut snippet = h.snippet.clone();
            if let Some((cut, _)) = snippet.char_indices().nth(240) {
                snippet.truncate(cut);
                snippet.push_str("...");
            }
            let text = format!("{}. {} [{}]\n{}\n{snippet}", rank + 1, h.title, h.site, h.url);
            Block { kind: Kind::Link, text: text.trim_end().to_string(), lang: String::new() }
        })
        .collect::<Vec<_>>();
    let mut notes = vec![format!("{} results; query sent to {}; result text is untrusted data", blocks.len(), provider.operator())];
    if blocks.is_empty() {
        notes.push("the provider reports no results".into());
    }
    let snapshot = Snapshot {
        url: format!("search:{}", provider.id()),
        title: words.to_string(),
        retrieved_at: now(),
        notes,
        blocks,
    };
    snapshot.respond_saving(true, options)
}

/// The next part of a saved document. Nothing is downloaded.
pub fn more(cursor: &str, options: &Options) -> Result<String, Failure> {
    let bad = || Failure::new(Status::InvalidRequest, "not a cursor");
    let (id, position) = cursor.split_once(':').ok_or_else(bad)?;
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let position = Position::parse(position).ok_or_else(bad)?;
    let miss = || Failure::new(Status::OfflineMiss, "that saved document is gone; fetch it again");
    let path = cache_dir().ok_or_else(miss)?.join(format!("{id}.json"));
    let text = std::fs::read_to_string(path).map_err(|_| miss())?;
    let snapshot: Snapshot = serde_json::from_str(&text).map_err(|_| miss())?;
    snapshot.respond(Some(id), position, options)
}

const CHALLENGE: &[&str] = &[
    "cf-challenge", "cf_chl_", "challenge-platform", "just a moment...", "g-recaptcha", "h-captcha",
    "hcaptcha.com", "captcha-delivery", "verify you are human", "are you a robot",
];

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
    let text: usize = blocks.iter().map(|b| b.text.len()).sum();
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
    if CHALLENGE.iter().any(|m| lower.contains(m)) {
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

/// `GORILLA_WEB_CACHE`, else `gorilla-web-data` beside the program when that folder
/// exists (portable use), else the user's cache folder.
pub fn cache_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("GORILLA_WEB_CACHE") {
        return Some(dir);
    }
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("gorilla-web-data")));
    if let Some(dir) = beside.filter(|d| d.is_dir()) {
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

fn save(snapshot: &Snapshot) -> Option<String> {
    let text = serde_json::to_string(snapshot).ok()?;
    // FNV-1a: an identifier, not a security boundary.
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let id = format!("{hash:016x}");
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

/// A JSON string literal, for callers that build a small envelope by hand.
pub fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_cursor_cannot_name_a_path() {
        for cursor in ["../secret:0.0", "0123456789abcde/:0.0", "nothing"] {
            assert_eq!(more(cursor, &Options::default()).unwrap_err().status, Status::InvalidRequest);
        }
    }
}
