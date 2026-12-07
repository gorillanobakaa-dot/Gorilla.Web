//! Search providers. Each one is a separate implementation of `Provider`; the program
//! asks exactly the one that was chosen and never falls back to another on its own.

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

pub const DEFAULT_PROVIDER: &str = "duckduckgo";
pub const PROVIDERS: &[&str] = &["duckduckgo", "brave", "marginalia", "stackoverflow", "google"];

pub fn provider(id: &str) -> Option<Box<dyn Provider>> {
    Some(match id {
        "duckduckgo" => Box::new(DuckDuckGo),
        "brave" => Box::new(Brave),
        "marginalia" => Box::new(Marginalia),
        "stackoverflow" => Box::new(StackOverflow),
        "google" => Box::new(Google),
        _ => return None,
    })
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> Url {
    let mut url = Url::parse(base).expect("static URL");
    url.query_pairs_mut().extend_pairs(pairs);
    url
}

/// A refusal or a challenge ends the search. Nothing is retried or worked around.
fn check(page: &Page) -> Result<(), Failure> {
    let lower = || page.body.to_ascii_lowercase();
    let failure = match page.status {
        429 => Failure { retry_after: page.retry_after, ..Failure::new(Status::RateLimited, "the provider is rate limiting") },
        401 | 403 => Failure::new(Status::AccessDenied, format!("the provider answered HTTP {}", page.status)),
        // DuckDuckGo serves its challenge with HTTP 202.
        202 if lower().contains("anomaly") || lower().contains("challenge") => {
            Failure::new(Status::CaptchaRequired, "the provider served a challenge page")
        }
        200 => return Ok(()),
        other => Failure::new(Status::HttpError, format!("the provider answered HTTP {other}")),
    };
    Err(failure)
}

/// Used when a page parses to nothing, to say why when the page itself shows it.
fn empty(page: &Page) -> Result<Vec<Hit>, Failure> {
    let body = page.body.to_ascii_lowercase();
    // Specific phrases only: the bare word "captcha" also sits in the scripts of good pages.
    if ["schedule a captcha for you", "anomaly-modal", "challenge-form", "cf-challenge", "verify you are human"]
        .iter()
        .any(|m| body.contains(m))
    {
        return Err(Failure::new(Status::CaptchaRequired, "the provider served a challenge page"));
    }
    if body.contains("no results") || body.contains("no-results") {
        return Ok(Vec::new());
    }
    Err(Failure::new(
        Status::UnsupportedContent,
        format!("the provider answered {} bytes but no result was recognized in them; this is not proof that none exist", page.body.len()),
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

pub fn parse_marginalia(json: &str, limit: usize) -> Option<Vec<Hit>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let results = value.get("results")?.as_array()?;
    Some(dedup(
        results.iter().filter_map(|r| {
            let url = Url::parse(r["url"].as_str()?).ok()?;
            let text = |k: &str| squeeze(r[k].as_str().unwrap_or(""));
            hit(text("title"), &url, text("description"))
        }),
        limit,
    ))
}

impl Provider for Marginalia {
    fn id(&self) -> &'static str {
        "marginalia"
    }
    fn operator(&self) -> &'static str {
        "Marginalia Search (api2.marginalia-search.com)"
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let count = query.limit.to_string();
            let url = with_query("https://api2.marginalia-search.com/search", &[("query", &query.words), ("count", &count)]);
            // The documented shared key. A personal key may be set in the environment.
            let key = std::env::var("GORILLA_WEB_MARGINALIA_KEY").unwrap_or_else(|_| "public".into());
            let page = client.get_with(&url, &[("API-Key", &key)]).await?;
            check(&page)?;
            parse_marginalia(&page.body, query.limit)
                .ok_or_else(|| Failure::new(Status::UnsupportedContent, "the provider's JSON has an unexpected shape"))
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

/// A placeholder that keeps the interface open: no permitted automated Google interface
/// is configured, so nothing is sent.
pub struct Google;

impl Provider for Google {
    fn id(&self) -> &'static str {
        "google"
    }
    fn operator(&self) -> &'static str {
        "Google"
    }
    fn search<'a>(&'a self, _client: &'a Client, _query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async {
            Err(Failure::new(
                Status::ProviderAuthRequired,
                "automated Google search needs an authorized interface or permission; none is configured, so no query was sent",
            ))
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
    fn json_providers() {
        let hits = parse_marginalia(r#"{"results":[{"url":"https://a.example/x","title":"A","description":"d"}]}"#, 5).unwrap();
        assert_eq!(hits[0].site, "a.example");
        let hits = parse_stackoverflow(
            r#"{"items":[{"link":"https://stackoverflow.com/q/1","title":"Why &quot;select&quot;?","score":3,"answer_count":1,"accepted_answer_id":2,"tags":["rust"]}]}"#,
            5,
        )
        .unwrap();
        assert_eq!(hits[0].title, "Why \"select\"?");
        assert_eq!(hits[0].snippet, "score 3, 1 answers (one accepted); tags: rust");
    }
}
