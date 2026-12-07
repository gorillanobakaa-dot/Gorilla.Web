//! Search engines, asked directly: ordinary requests to their public pages, no account, key or
//! service in between. Each is a separate implementation of `Provider`.

use std::future::Future;
use std::pin::Pin;

use scraper::{ElementRef, Html, Selector};
use url::Url;
use web_net::{Client, Page};
use web_policy::{Failure, Status};

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    /// Host of the real destination, never of the provider's redirect.
    pub site: String,
    pub snippet: String,
}

pub struct Query {
    pub words: String,
    pub limit: usize,
}

pub type SearchFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<Hit>, Failure>> + Send + 'a>>;

pub trait Provider: Send + Sync {
    fn id(&self) -> &'static str;
    /// Who receives the query.
    fn operator(&self) -> &'static str;
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a>;
}

pub const DEFAULT_PROVIDER: &str = "auto";
/// The order `auto` asks in. Bing is last: its results were weak when tried.
pub const ENGINES: &[&str] = &["duckduckgo", "brave", "google", "marginalia", "bing"];
pub const PROVIDERS: &[&str] = &["auto", "duckduckgo", "brave", "google", "marginalia", "bing", "stackoverflow"];

pub fn provider(id: &str) -> Option<Box<dyn Provider>> {
    Some(match id {
        "duckduckgo" => Box::new(DuckDuckGo),
        "brave" => Box::new(Brave),
        "marginalia" => Box::new(Marginalia),
        "stackoverflow" => Box::new(StackOverflow),
        "google" => Box::new(Google),
        "bing" => Box::new(Bing),
        _ => return None,
    })
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> Url {
    let mut url = Url::parse(base).expect("static URL");
    url.query_pairs_mut().extend_pairs(pairs);
    url
}

/// Markers of a captcha or challenge page. Specific on purpose: the bare word "captcha" also
/// sits in the scripts of good result pages.
const CHALLENGE: &[&str] = &[
    "schedule a captcha for you",
    "anomaly-modal",
    "id=\"challenge-form\"",
    "cf-challenge",
    "cf_chl_",
    "verify you are human",
    "our systems have detected unusual traffic",
];

/// Looked at before any result is read: a challenge page has links of its own and may arrive
/// with HTTP 200. A refusal or a challenge is never retried or worked around.
fn check(page: &Page) -> Result<(), Failure> {
    let body = page.body.to_ascii_lowercase();
    if CHALLENGE.iter().any(|m| body.contains(m)) || page.final_url.path().starts_with("/sorry/") {
        return Err(Failure::new(Status::CaptchaRequired, "the engine served a challenge page"));
    }
    Err(match page.status {
        200 => return Ok(()),
        429 => Failure { retry_after: page.retry_after, ..Failure::new(Status::RateLimited, "the engine is rate limiting") },
        202 => Failure::new(Status::CaptchaRequired, "the engine answered HTTP 202 instead of results"),
        401 | 403 => Failure::new(Status::AccessDenied, format!("the engine answered HTTP {}", page.status)),
        other => Failure::new(Status::HttpError, format!("the engine answered HTTP {other}")),
    })
}

/// Used when a page parses to nothing, to say why when the page itself shows it.
fn empty(page: &Page) -> Result<Vec<Hit>, Failure> {
    let body = page.body.to_ascii_lowercase();
    if body.contains("/httpservice/retry/enablejs") || body.contains("enable javascript") {
        return Err(Failure::new(Status::JsRequired, "the engine's page needs JavaScript"));
    }
    if body.contains("no results") || body.contains("no-results") {
        return Ok(Vec::new());
    }
    Err(Failure::new(
        Status::UnsupportedContent,
        format!("the engine answered {} bytes but no result was recognized in them; this is not proof that none exist", page.body.len()),
    ))
}

fn select<'a>(element: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    element.select(&Selector::parse(css).expect("static selector")).next()
}

fn text_of(element: Option<ElementRef>) -> String {
    element.map(|e| squeeze(&e.text().collect::<String>())).unwrap_or_default()
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn hit(title: String, url: &Url, snippet: String) -> Option<Hit> {
    let site = url.host_str()?.trim_start_matches("www.").to_string();
    (!title.is_empty() && matches!(url.scheme(), "http" | "https"))
        .then(|| Hit { title, url: url.to_string(), site, snippet })
}

fn dedup(hits: impl Iterator<Item = Hit>, limit: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::new();
    for h in hits {
        if out.len() < limit && !out.iter().any(|o| o.url == h.url) {
            out.push(h);
        }
    }
    out
}

pub struct DuckDuckGo;

/// Result links go through `/l/?uddg=<real address>`; the real address is taken out here,
/// without contacting the redirect.
pub fn parse_duckduckgo(html: &str, limit: usize) -> Vec<Hit> {
    let document = Html::parse_document(html);
    let results = Selector::parse("div.result:not(.result--ad)").expect("static selector");
    let base = Url::parse("https://html.duckduckgo.com/html/").expect("static URL");
    dedup(
        document.select(&results).filter_map(|result| {
            let link = select(result, "a.result__a")?;
            let mut url = base.join(link.value().attr("href")?).ok()?;
            if url.host_str().is_some_and(|h| h.ends_with("duckduckgo.com")) {
                let real = url.query_pairs().find(|(k, _)| k == "uddg")?.1.into_owned();
                url = Url::parse(&real).ok()?;
            }
            hit(text_of(Some(link)), &url, text_of(select(result, ".result__snippet")))
        }),
        limit,
    )
}

impl Provider for DuckDuckGo {
    fn id(&self) -> &'static str {
        "duckduckgo"
    }
    fn operator(&self) -> &'static str {
        "DuckDuckGo (html.duckduckgo.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let page = client.get(&with_query("https://html.duckduckgo.com/html/", &[("q", &query.words)])).await?;
            check(&page)?;
            let hits = parse_duckduckgo(&page.body, query.limit);
            if hits.is_empty() { empty(&page) } else { Ok(hits) }
        })
    }
}

pub struct Brave;

pub fn parse_brave(html: &str, limit: usize) -> Vec<Hit> {
    let document = Html::parse_document(html);
    let results = Selector::parse("div.snippet[data-type=web]").expect("static selector");
    dedup(
        document.select(&results).filter_map(|result| {
            let link = select(result, "a[href^=http]")?;
            let url = Url::parse(link.value().attr("href")?).ok()?;
            // A Brave redirect hides the destination: such a result has no real site to name.
            if url.host_str().is_some_and(|h| h.ends_with("brave.com")) && url.path().starts_with("/go/") {
                return None;
            }
            let title = text_of(select(result, ".title").or_else(|| select(result, ".search-snippet-title")));
            let snippet = text_of(
                select(result, ".snippet-description")
                    .or_else(|| select(result, ".generic-snippet .content"))
                    .or_else(|| select(result, ".snippet-content")),
            );
            hit(title, &url, snippet)
        }),
        limit,
    )
}

impl Provider for Brave {
    fn id(&self) -> &'static str {
        "brave"
    }
    fn operator(&self) -> &'static str {
        "Brave Software (search.brave.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let page = client.get(&with_query("https://search.brave.com/search", &[("q", &query.words)])).await?;
            check(&page)?;
            let hits = parse_brave(&page.body, query.limit);
            if hits.is_empty() { empty(&page) } else { Ok(hits) }
        })
    }
}

pub struct Marginalia;

pub fn parse_marginalia(html: &str, limit: usize) -> Vec<Hit> {
    let document = Html::parse_document(html);
    let titles = Selector::parse("h2 > a.title").expect("static selector");
    dedup(
        document.select(&titles).filter_map(|link| {
            let url = Url::parse(link.value().attr("href")?).ok()?;
            // The description sits in the same card as the heading.
            let mut around = link.ancestors().filter_map(ElementRef::wrap).take(3);
            let snippet = text_of(around.find_map(|c| select(c, "p.description, p")));
            hit(text_of(Some(link)), &url, snippet)
        }),
        limit,
    )
}

/// Seconds to wait (at most 5) and the link of an "are you in a hurry" page.
pub fn wait_page(html: &str) -> Option<(u64, String)> {
    let document = Html::parse_document(html);
    let root = document.root_element();
    let seconds: u64 = select(root, "#countdown[data-tr]")?.value().attr("data-tr")?.parse().ok()?;
    let link = select(root, ".infobox a[href]")?.value().attr("href")?.to_string();
    (seconds <= 5).then_some((seconds, link))
}

impl Provider for Marginalia {
    fn id(&self) -> &'static str {
        "marginalia"
    }
    fn operator(&self) -> &'static str {
        "Marginalia Search (old-search.marginalia.nu)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let url = with_query("https://old-search.marginalia.nu/search", &[("query", &query.words)]);
            let mut page = client.get(&url).await?;
            check(&page)?;
            // "Wait a moment" page: do what it asks, once. Wait, then follow its own link.
            if let Some((seconds, next)) = wait_page(&page.body) {
                let next = page.final_url.join(&next).ok().filter(|n| n.origin() == url.origin());
                let Some(next) = next else {
                    return Err(Failure::new(Status::UnsupportedContent, "the engine's wait page has no usable link"));
                };
                // The pause runs on a plain thread: the program does nothing else meanwhile.
                std::thread::sleep(std::time::Duration::from_secs(seconds));
                page = client.get(&next).await?;
                check(&page)?;
                if wait_page(&page.body).is_some() {
                    return Err(Failure::new(Status::RateLimited, "the engine asked to wait again"));
                }
            }
            let hits = parse_marginalia(&page.body, query.limit);
            if hits.is_empty() { empty(&page) } else { Ok(hits) }
        })
    }
}

/// The public Stack Exchange API: programming questions only.
pub struct StackOverflow;

pub fn parse_stackoverflow(json: &str, limit: usize) -> Option<Vec<Hit>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let items = value.get("items")?.as_array()?;
    Some(dedup(
        items.iter().filter_map(|item| {
            let url = Url::parse(item["link"].as_str()?).ok()?;
            // Titles arrive HTML-escaped.
            let title = Html::parse_fragment(item["title"].as_str()?).root_element().text().collect::<String>();
            let tags: Vec<&str> = item["tags"].as_array().map(|t| t.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
            let snippet = format!(
                "score {}, {} answers{}; tags: {}",
                item["score"],
                item["answer_count"],
                if item["accepted_answer_id"].is_null() { "" } else { " (one accepted)" },
                tags.join(" ")
            );
            hit(squeeze(&title), &url, snippet)
        }),
        limit,
    ))
}

impl Provider for StackOverflow {
    fn id(&self) -> &'static str {
        "stackoverflow"
    }
    fn operator(&self) -> &'static str {
        "Stack Exchange (api.stackexchange.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let size = query.limit.to_string();
            let url = with_query(
                "https://api.stackexchange.com/2.3/search/advanced",
                &[("q", &query.words), ("site", "stackoverflow"), ("sort", "relevance"), ("order", "desc"), ("pagesize", &size)],
            );
            let page = client.get(&url).await?;
            check(&page)?;
            parse_stackoverflow(&page.body, query.limit)
                .ok_or_else(|| Failure::new(Status::UnsupportedContent, "the provider's JSON has an unexpected shape"))
        })
    }
}

pub struct Google;

pub fn parse_google(html: &str, limit: usize) -> Vec<Hit> {
    let document = Html::parse_document(html);
    let links = Selector::parse("a[href]").expect("static selector");
    let base = Url::parse("https://www.google.com/").expect("static URL");
    dedup(
        document.select(&links).filter_map(|link| {
            let title = text_of(Some(select(link, "h3")?));
            let mut url = base.join(link.value().attr("href")?).ok()?;
            if url.host_str() == Some("www.google.com") {
                let real = url.query_pairs().find(|(k, _)| k == "q" || k == "url")?.1.into_owned();
                if url.path() != "/url" {
                    return None;
                }
                url = Url::parse(&real).ok()?;
            }
            hit(title, &url, String::new())
        }),
        limit,
    )
}

impl Provider for Google {
    fn id(&self) -> &'static str {
        "google"
    }
    fn operator(&self) -> &'static str {
        "Google (www.google.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let page = client.get(&with_query("https://www.google.com/search", &[("q", &query.words), ("hl", "en")])).await?;
            check(&page)?;
            let hits = parse_google(&page.body, query.limit);
            if hits.is_empty() { empty(&page) } else { Ok(hits) }
        })
    }
}

pub struct Bing;

/// URL-safe base64 without padding.
fn base64url(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut count) = (Vec::new(), 0u32, 0u32);
    for byte in text.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6 | u32::from(value)) & 0xff_ffff;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// Bing's `/ck/a` links carry the real address as `u=a1<base64url>`.
pub fn parse_bing(html: &str, limit: usize) -> Vec<Hit> {
    let document = Html::parse_document(html);
    let results = Selector::parse("li.b_algo").expect("static selector");
    dedup(
        document.select(&results).filter_map(|result| {
            let link = select(result, "h2 a[href]")?;
            let mut url = Url::parse(link.value().attr("href")?).ok()?;
            if url.path() == "/ck/a" {
                let packed = url.query_pairs().find(|(k, _)| k == "u")?.1.into_owned();
                let real = String::from_utf8(base64url(packed.strip_prefix("a1")?)?).ok()?;
                url = Url::parse(&real).ok()?;
            }
            hit(text_of(Some(link)), &url, text_of(select(result, ".b_caption p, p")))
        }),
        limit,
    )
}

impl Provider for Bing {
    fn id(&self) -> &'static str {
        "bing"
    }
    fn operator(&self) -> &'static str {
        "Microsoft Bing (www.bing.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let page = client.get(&with_query("https://www.bing.com/search", &[("q", &query.words)])).await?;
            check(&page)?;
            let hits = parse_bing(&page.body, query.limit);
            if hits.is_empty() { empty(&page) } else { Ok(hits) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckduckgo_names_the_real_site_and_skips_ads() {
        let hits = parse_duckduckgo(include_str!("../../../fixtures/duckduckgo.html"), 10);
        assert_eq!(
            hits,
            [Hit {
                title: "Weather - Example".into(),
                url: "https://www.example.org/forecast?city=a%20b".into(),
                site: "example.org".into(),
                snippet: "Seven day forecast.".into(),
            }]
        );
    }

    #[test]
    fn brave_skips_redirects_without_a_real_address() {
        let hits = parse_brave(include_str!("../../../fixtures/brave.html"), 10);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].site.as_str(), hits[0].title.as_str()), ("docs.example.net", "Cancellation"));
    }

    #[test]
    fn other_engines() {
        let wait = r#"<div class="infobox"><b id="countdown" data-tr="1">1</b><a href="/search?query=q&sst=S-1">this</a></div>"#;
        assert_eq!(wait_page(wait), Some((1, "/search?query=q&sst=S-1".to_string())));
        let hits = parse_marginalia(r#"<div><div><h2><a class="title" href="https://a.example/x">A</a></h2></div><p class="description">d</p></div>"#, 5);
        assert_eq!((hits[0].site.as_str(), hits[0].snippet.as_str()), ("a.example", "d"));
        let hits = parse_google(r#"<a href="/url?q=https://b.example/y&sa=U"><h3>B</h3></a><a href="/preferences"><h3>no</h3></a>"#, 5);
        assert_eq!((hits.len(), hits[0].url.as_str()), (1, "https://b.example/y"));
        let hits = parse_bing(r#"<ol><li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1aHR0cHM6Ly9jLmV4YW1wbGUveg">C</a></h2></li></ol>"#, 5);
        assert_eq!(hits[0].url, "https://c.example/z");
        let hits = parse_stackoverflow(
            r#"{"items":[{"link":"https://stackoverflow.com/q/1","title":"Why &quot;select&quot;?","score":3,"answer_count":1,"accepted_answer_id":2,"tags":["rust"]}]}"#,
            5,
        )
        .unwrap();
        assert_eq!(hits[0].title, "Why \"select\"?");
        assert_eq!(hits[0].snippet, "score 3, 1 answers (one accepted); tags: rust");
    }
}
