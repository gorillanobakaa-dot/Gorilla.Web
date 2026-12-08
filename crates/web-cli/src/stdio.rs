//! JSONL `--stdio` protocol for coding agents (`gorilla-web agent --stdio`).
//!
//! One compact JSON request per line on stdin; one compact JSON response per line on stdout.
//! Stdout carries only protocol lines. Diagnostics never enter stdout.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde::Deserialize;
use web_budget::estimate;
use web_core::{Js, NetLimits, Options, DEFAULT_PROVIDER, DEFAULT_USER_AGENT, PROVIDERS};
use web_policy::{Failure, Status};

use crate::{describe, first, position, respond, Command};

const MAX_LINE_BYTES: usize = 64 * 1024;
const DEFAULT_MAX_TOKENS: usize = 2000;

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    id: Option<serde_json::Value>,
    op: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    objective: Option<String>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    max_output_tokens: Option<usize>,
    #[serde(default)]
    max_tokens: Option<usize>,
    #[serde(default)]
    tokenizer_id: Option<String>,
    #[serde(default)]
    tokenizer: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    timeout: Option<u64>,
    #[serde(default)]
    max_bytes: Option<usize>,
    #[serde(default)]
    javascript: Option<String>,
    #[serde(default)]
    js: Option<String>,
    #[serde(default)]
    third_party: Option<bool>,
    #[serde(default)]
    links: Option<bool>,
    #[serde(default)]
    allow_private: Option<bool>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    output: Option<PathBuf>,
    #[serde(default)]
    save_body: Option<PathBuf>,
    #[serde(default)]
    offline: Option<bool>,
    #[serde(default)]
    cookies: Option<bool>,
    #[serde(default)]
    allow_post: Option<bool>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    fields: Option<Vec<(String, String)>>,
    #[serde(default)]
    site: Option<String>,
}

fn env_opt(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn parse_js(mode: Option<&str>) -> Result<Js, Failure> {
    match mode.unwrap_or("auto") {
        "auto" => Ok(Js::Auto),
        "on" => Ok(Js::On),
        "off" => Ok(Js::Off),
        other => Err(Failure::new(Status::InvalidRequest, format!("unknown javascript mode {other:?}; expected auto, on or off"))),
    }
}

fn resolve_tokens(req: &Request, id_overhead: usize) -> Result<usize, Failure> {
    let raw = req.max_output_tokens.or(req.max_tokens).unwrap_or(DEFAULT_MAX_TOKENS);
    if raw == 0 || raw > 100_000 {
        return Err(Failure::new(Status::InvalidRequest, "max_output_tokens must be 1 to 100000"));
    }
    let tokenizer = req.tokenizer_id.as_deref().or(req.tokenizer.as_deref());
    if let Some(tok) = tokenizer.filter(|t| !t.is_empty() && *t != "estimate-v1") {
        return Err(Failure::new(
            Status::TokenizerUnavailable,
            format!("no model tokenizer is bundled for {tok:?}; only estimate-v1"),
        ));
    }
    raw.checked_sub(id_overhead).filter(|n| *n > 0).ok_or_else(|| {
        Failure::new(Status::BudgetTooSmall, format!("{raw} tokens cannot hold the response envelope"))
    })
}

fn id_token_cost(id: Option<&serde_json::Value>) -> usize {
    match id {
        Some(v) => estimate(&format!(",\"id\":{}", serde_json::to_string(v).unwrap_or_default())),
        None => 0,
    }
}

fn attach_id(json_line: &str, id: Option<&serde_json::Value>) -> String {
    let Some(id) = id else { return json_line.to_string() };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(json_line) else {
        return json_line.to_string();
    };
    if let Some(map) = val.as_object_mut() {
        map.insert("id".to_string(), id.clone());
    }
    serde_json::to_string(&val).unwrap_or_else(|_| json_line.to_string())
}

fn build_command(req: &Request, max_tokens: usize) -> Result<Command, Failure> {
    let provider = req
        .provider
        .clone()
        .or_else(|| env_opt("GORILLA_WEB_PROVIDER"))
        .unwrap_or_else(|| DEFAULT_PROVIDER.to_string());
    if !PROVIDERS.contains(&provider.as_str()) {
        return Err(Failure::new(Status::InvalidRequest, format!("providers: {}", PROVIDERS.join(", "))));
    }
    let timeout_seconds = match (req.timeout, req.timeout_ms) {
        (Some(s), _) => Some(s),
        (None, Some(ms)) => Some(ms.div_ceil(1000).max(1)),
        (None, None) => None,
    };
    let js = parse_js(req.javascript.as_deref().or(req.js.as_deref()))?;
    let user_agent = req
        .user_agent
        .clone()
        .or_else(|| env_opt("GORILLA_WEB_USER_AGENT"))
        .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());
    Ok(Command {
        verb: req.op.clone(),
        words: Vec::new(),
        provider,
        limit: req.limit.unwrap_or(8),
        max_tokens,
        json: true,
        stdio: false,
        from: req.from.clone(),
        output: req.output.clone(),
        site: req.site.clone(),
        options: Options {
            links: req.links.unwrap_or(false),
            allow_private: req.allow_private.unwrap_or(false),
            third_party: req.third_party.unwrap_or(false),
            save_body: req.save_body.clone(),
            user_agent,
            js,
            objective: req.objective.clone(),
            offline: req.offline.unwrap_or(false),
            cookies: req.cookies.unwrap_or(false),
            allow_post: req.allow_post.unwrap_or(false),
            limits: NetLimits { timeout_seconds, max_bytes: req.max_bytes },
            ..Options::default()
        },
    })
}

fn dispatch(req: &Request, runtime: &tokio::runtime::Runtime) -> Result<String, Failure> {
    match req.op.as_str() {
        "ping" | "capabilities" => Ok(serde_json::json!({
            "status": "OK",
            "version": env!("CARGO_PKG_VERSION"),
            "ops": ["ping", "capabilities", "fetch", "search", "more", "download", "submit_form", "cache_stats", "cache_clear", "cookies_stats", "cookies_clear"],
            "providers": PROVIDERS,
            "tokenizer": "estimate-v1",
        })
        .to_string()),
        "fetch" => {
            let max_tokens = resolve_tokens(req, id_token_cost(req.id.as_ref()))?;
            let command = build_command(req, max_tokens)?;
            let url = req
                .url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "fetch requires non-empty url"))?;
            let doc = runtime.block_on(web_core::fetch(url, &command.options))?;
            first(&command, doc)
        }
        "search" => {
            let max_tokens = resolve_tokens(req, id_token_cost(req.id.as_ref()))?;
            let command = build_command(req, max_tokens)?;
            let query = req
                .query
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "search requires non-empty query"))?;
            let doc = runtime.block_on(web_core::search(query, &command.provider, command.limit, &command.options))?;
            first(&command, doc)
        }
        "more" => {
            let max_tokens = resolve_tokens(req, id_token_cost(req.id.as_ref()))?;
            let command = build_command(req, max_tokens)?;
            let cursor = req
                .cursor
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "more requires cursor"))?;
            let (id, start) = cursor
                .split_once(':')
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "not a cursor"))?;
            respond(&command, &web_core::open(id)?, position(start)?)
        }
        "download" => {
            let command = build_command(req, DEFAULT_MAX_TOKENS)?;
            let url = req
                .url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "download requires non-empty url"))?;
            let path = command
                .output
                .as_deref()
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "download requires output path"))?;
            let done = runtime.block_on(web_core::download(url, path, &command.options))?;
            Ok(serde_json::json!({
                "status": "OK",
                "url": done.final_url.as_str(),
                "file": path.display().to_string(),
                "bytes": done.bytes,
                "content_type": done.content_type,
                "sha256": done.sha256,
            })
            .to_string())
        }
        "cache_stats" => {
            let st = web_core::cache_stats()?;
            Ok(serde_json::json!({
                "status": "OK",
                "path": st.path,
                "entries": st.entries,
                "hosts": st.hosts,
                "total_bytes": st.total_bytes,
                "db_bytes": st.db_bytes,
            })
            .to_string())
        }
        "cache_clear" => {
            let removed = web_core::cache_clear(req.site.as_deref())?;
            Ok(serde_json::json!({
                "status": "OK",
                "removed": removed,
                "site": req.site,
            })
            .to_string())
        }
        "cookies_stats" => {
            let st = web_core::cookie_stats()?;
            Ok(serde_json::json!({
                "status": "OK",
                "path": st.path,
                "cookies": st.cookies,
                "domains": st.domains,
            })
            .to_string())
        }
        "cookies_clear" => {
            let removed = web_core::cookie_clear(req.site.as_deref())?;
            Ok(serde_json::json!({
                "status": "OK",
                "removed": removed,
                "site": req.site,
            })
            .to_string())
        }
        "submit_form" => {
            let max_tokens = resolve_tokens(req, id_token_cost(req.id.as_ref()))?;
            let command = build_command(req, max_tokens)?;
            let url = req
                .url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| Failure::new(Status::InvalidRequest, "submit_form requires non-empty url"))?;
            let method = req.method.as_deref().unwrap_or("GET");
            let fields = req.fields.clone().unwrap_or_default();
            let doc = runtime.block_on(web_core::submit_form(url, method, &fields, &command.options))?;
            first(&command, doc)
        }
        other => Err(Failure::new(Status::InvalidRequest, format!("unknown op {other:?}"))),
    }
}

pub fn handle_line(line: &str, runtime: &tokio::runtime::Runtime) -> String {
    if line.len() > MAX_LINE_BYTES {
        return describe(&Failure::new(Status::InvalidRequest, "request line exceeds 64 KiB limit"), true);
    }
    let req: Request = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => return describe(&Failure::new(Status::InvalidRequest, format!("invalid JSON request: {e}")), true),
    };
    let line = match dispatch(&req, runtime) {
        Ok(out) => out,
        Err(failure) => describe(&failure, true),
    };
    attach_id(&line, req.id.as_ref())
}

pub fn serve<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::new(Status::NetworkError, format!("cannot start: {e}")))?;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| Failure::new(Status::InvalidRequest, format!("cannot read stdin: {e}")))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let out = handle_line(trimmed, &runtime);
        if writeln!(writer, "{out}").is_err() || writer.flush().is_err() {
            break;
        }
    }
    Ok(())
}

pub fn run_stdio() -> Result<(), Failure> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(stdin.lock(), stdout.lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;
    use std::sync::Mutex;

    static CACHE_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn stdio_validates_errors_and_keeps_running() {
        let input = concat!(
            "{\"id\":1,\"op\":\"ping\"}\n",
            "not json\n",
            "{\"id\":\"a\",\"op\":\"bogus\"}\n",
            "{\"id\":2,\"op\":\"fetch\",\"url\":\"https://example.com\",\"tokenizer_id\":\"gpt-x\"}\n",
            "{\"id\":3,\"op\":\"fetch\",\"url\":\"https://example.com\",\"max_output_tokens\":0}\n",
        );
        let mut out = Vec::new();
        serve(Cursor::new(input.as_bytes()), &mut out).unwrap();
        let lines: Vec<serde_json::Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 5);
        assert_eq!((lines[0]["id"].as_i64(), lines[0]["status"].as_str()), (Some(1), Some("OK")));
        assert_eq!(lines[1]["status"].as_str(), Some("INVALID_REQUEST"));
        assert_eq!((lines[2]["id"].as_str(), lines[2]["status"].as_str()), (Some("a"), Some("INVALID_REQUEST")));
        assert_eq!((lines[3]["id"].as_i64(), lines[3]["status"].as_str()), (Some(2), Some("TOKENIZER_UNAVAILABLE")));
        assert_eq!((lines[4]["id"].as_i64(), lines[4]["status"].as_str()), (Some(3), Some("INVALID_REQUEST")));
    }

    #[test]
    fn stdio_fetch_and_more_respect_budget_and_cursor() {
        let _guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                use std::io::Read as _;
                let _ = stream.read(&mut [0u8; 4096]);
                let body = format!(
                    "<html><head><title>Stdio Doc</title></head><body><h1>Head</h1><p>{}</p><p>TailMarker.</p></body></html>",
                    "Sentence about protocol testing. ".repeat(40)
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let cache = std::env::temp_dir().join(format!("gorilla-web-stdio-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::env::set_var("GORILLA_WEB_CACHE", &cache);

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let req1 = format!(
            "{{\"id\":10,\"op\":\"fetch\",\"url\":\"http://{addr}/\",\"allow_private\":true,\"js\":\"off\",\"max_output_tokens\":220}}"
        );
        let resp1: serde_json::Value = serde_json::from_str(&handle_line(&req1, &rt)).unwrap();
        assert_eq!(resp1["id"].as_i64(), Some(10));
        assert_eq!(resp1["status"].as_str(), Some("PARTIAL"));
        let cursor = resp1["next"].as_str().unwrap().to_string();

        let req2 = format!("{{\"id\":11,\"op\":\"more\",\"cursor\":\"{cursor}\",\"max_output_tokens\":2000}}");
        let resp2_raw = handle_line(&req2, &rt);
        let resp2: serde_json::Value = serde_json::from_str(&resp2_raw).unwrap();
        assert_eq!(resp2["id"].as_i64(), Some(11));
        assert_eq!(resp2["status"].as_str(), Some("OK"));
        assert!(resp2_raw.contains("TailMarker."));

        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn stdio_fetch_with_objective_ranks_and_preserves_versions() {
        let _guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                use std::io::Read as _;
                let _ = stream.read(&mut [0u8; 4096]);
                let filler = (0..18)
                    .map(|i| format!("<p>General background section {i} describing unrelated introductory topics and layout details.</p>"))
                    .collect::<String>();
                let dup = "<p>Repeated disclaimer text that appears verbatim in multiple places on the page.</p>";
                let body = format!(
                    "<html><head><title>API Guide</title></head><body><h1>Intro</h1>{filler}{dup}{dup}<h2>Cancellation</h2><pre><code>tokio::select! {{ _ = token.cancelled() => Status::Timeout }}</code></pre><p>Version 1.2.0 requires token.cancelled() before exit.</p><p>Version 1.3.0 requires token.cancelled() before exit.</p></body></html>"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let cache = std::env::temp_dir().join(format!("gorilla-web-stdio-obj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::env::set_var("GORILLA_WEB_CACHE", &cache);

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let req = format!(
            "{{\"id\":20,\"op\":\"fetch\",\"url\":\"http://{addr}/\",\"allow_private\":true,\"js\":\"off\",\"objective\":\"tokio::select token.cancelled()\",\"max_output_tokens\":600}}"
        );
        let raw = handle_line(&req, &rt);
        let resp: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(resp["id"].as_i64(), Some(20));
        assert!(matches!(resp["status"].as_str(), Some("OK" | "PARTIAL")));
        assert!(raw.contains("tokio::select!"));
        assert!(raw.contains("1.2.0"));
        assert!(raw.contains("1.3.0"));
        assert!(raw.contains("1 duplicate block(s) collapsed"));

        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn stdio_sqlite_cache_304_stale_and_local_search() {
        let _guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            use std::io::Read as _;
            // First request: 200 OK with ETag and max-age=0 (immediately stale offline)
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.read(&mut [0u8; 4096]);
                let body = "<html><head><title>Sqlite Note</title></head><body><h1>Cache</h1><p>Persistent FTS5 index stores snapshots with ETag revalidation.</p></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nETag: \"abc123\"\r\nCache-Control: max-age=0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
            // Second request: verify If-None-Match and answer 304 Not Modified
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req_txt = String::from_utf8_lossy(&buf[..n]);
                let resp = if req_txt.to_ascii_lowercase().contains("if-none-match: \"abc123\"") {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"abc123\"\r\nCache-Control: max-age=0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let cache = std::env::temp_dir().join(format!("gorilla-web-stdio-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::env::set_var("GORILLA_WEB_CACHE", &cache);

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = format!("http://{addr}/");

        // 1. Initial fetch -> OK, stored in SQLite
        let r1: serde_json::Value = serde_json::from_str(&handle_line(
            &format!("{{\"id\":30,\"op\":\"fetch\",\"url\":\"{url}\",\"allow_private\":true,\"js\":\"off\"}}"),
            &rt,
        ))
        .unwrap();
        assert_eq!(r1["status"].as_str(), Some("OK"));

        // 2. Conditional revalidate -> 304 Not Modified -> OK with revalidation note
        let r2_raw = handle_line(
            &format!("{{\"id\":31,\"op\":\"fetch\",\"url\":\"{url}\",\"allow_private\":true,\"js\":\"off\"}}"),
            &rt,
        );
        let r2: serde_json::Value = serde_json::from_str(&r2_raw).unwrap();
        assert_eq!(r2["status"].as_str(), Some("OK"));
        assert!(r2_raw.contains("304 Not Modified"));

        // 3. Offline fetch of max-age=0 entry -> STALE
        let r3: serde_json::Value = serde_json::from_str(&handle_line(
            &format!("{{\"id\":32,\"op\":\"fetch\",\"url\":\"{url}\",\"allow_private\":true,\"js\":\"off\",\"offline\":true}}"),
            &rt,
        ))
        .unwrap();
        assert_eq!(r3["status"].as_str(), Some("STALE"));

        // 4. Local FTS5 search -> finds cached page offline
        let r4_raw = handle_line(
            "{\"id\":33,\"op\":\"search\",\"query\":\"FTS5 revalidation\",\"provider\":\"local\"}",
            &rt,
        );
        let r4: serde_json::Value = serde_json::from_str(&r4_raw).unwrap();
        assert_eq!(r4["status"].as_str(), Some("OK"));
        assert!(r4_raw.contains("Sqlite Note"));

        // 5. cache_stats and cache_clear
        let st: serde_json::Value = serde_json::from_str(&handle_line("{\"id\":34,\"op\":\"cache_stats\"}", &rt)).unwrap();
        assert_eq!(st["entries"].as_u64(), Some(1));
        let cl: serde_json::Value = serde_json::from_str(&handle_line("{\"id\":35,\"op\":\"cache_clear\"}", &rt)).unwrap();
        assert_eq!(cl["removed"].as_u64(), Some(1));

        let _ = std::fs::remove_dir_all(&cache);
    }
}
