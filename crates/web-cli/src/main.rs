//! `gorilla-web`: stdout carries only the response.

use std::io::Write;
use std::process::ExitCode;

use web_budget::{pack, Header, Position};
use web_core::{Document, Js, NetLimits, Options, DEFAULT_PROVIDER, DEFAULT_USER_AGENT, PROVIDERS};
use web_policy::{Failure, Status};

mod stdio;
mod view;

const HELP: &str = "gorilla-web: fetch and search for coding agents, and a view for people

  gorilla-web open [URL or WORDS]
                               the terminal view, for people; also without any words
  gorilla-web fetch URL        clean text of one page
  gorilla-web search WORDS     search results with the real site of each
  gorilla-web more CURSOR      the rest of a long response (no download)
  gorilla-web download URL --output FILE
                               save a file, print its SHA-256 (never overwrites or runs it)
  gorilla-web agent --stdio    JSONL request/response protocol over stdin/stdout
  gorilla-web cache stats      SQLite cache and local index statistics
  gorilla-web cache clear [--site HOST]
                               clear cached snapshots (all or one site)
  gorilla-web cookies stats    local cookie jar statistics (cookies are off by default)
  gorilla-web cookies clear [--site HOST]
                               erase stored cookies (all or one site)
  gorilla-web sandbox-check    try what the process for page scripts must not be able to do
  gorilla-web --version

Options:
  --max-tokens N     limit for the whole response, estimated (default 2000)
  --json             one line of JSON instead of text
  --js MODE          fetch: auto (default, when the HTML has little text), on, off
  --third-party      fetch: let a page's scripts use other sites than its own
  --links            fetch: number links [n] in the text, addresses after it
  --objective TEXT   fetch: rank blocks for this task objective (BM25 + field boosts)
  --offline          fetch: serve from local SQLite cache only (zero network)
  --cookies          enable local cookie jar (off by default; stays on this computer)
  --http3            prefer HTTP/3 over QUIC for HTTPS requests (falls back to HTTP/2)
  --allow-post       explicitly authorize POST form submissions in agent mode
  --site HOST        cache/cookies clear: restrict clearing to one site and its subdomains
  --output FILE      download: the new file to write
  --from POSITION    fetch: start there (when a page could not be saved)
  --save-body FILE   fetch: also write the body as received to a local file
  --provider NAME    search: auto (default, asks engines until there are enough results),
                     local (offline SQLite FTS5 index), duckduckgo, brave, seznam, marginalia,
                     wikipedia, bing, google, stackoverflow, hn, open-meteo (the weather)
  --limit N          search: number of results, 1 to 20 (default 8)
  --timeout SECONDS  deadline including redirects (default 30; download 600)
  --max-bytes N      largest body (default 4194304; download 104857600)
  --user-agent S     default: a desktop Firefox string for this operating system
  --tokenizer ID     only 'estimate-v1' exists in this version
  --allow-private    permit loopback and private network addresses

Environment: GORILLA_WEB_USER_AGENT, GORILLA_WEB_PROVIDER, GORILLA_WEB_CACHE,
GORILLA_WEB_LANG (open: en or ro; default en)
";

pub(crate) struct Command {
    verb: String,
    words: Vec<String>,
    provider: String,
    limit: usize,
    max_tokens: usize,
    json: bool,
    stdio: bool,
    /// Where to start in a page that could not be saved.
    from: Option<String>,
    output: Option<std::path::PathBuf>,
    site: Option<String>,
    options: Options,
}

fn parse(args: Vec<String>) -> Result<Command, Failure> {
    let bad = |why: String| Failure::new(Status::InvalidRequest, format!("{why} (see gorilla-web --help)"));
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let mut command = Command {
        verb: String::new(),
        words: Vec::new(),
        provider: env("GORILLA_WEB_PROVIDER").unwrap_or_else(|| DEFAULT_PROVIDER.into()),
        limit: 8,
        max_tokens: 2000,
        json: false,
        stdio: false,
        from: None,
        output: None,
        site: None,
        options: Options {
            user_agent: env("GORILLA_WEB_USER_AGENT").unwrap_or_else(|| DEFAULT_USER_AGENT.into()),
            limits: NetLimits::default(),
            ..Options::default()
        },
    };
    let mut args = args.into_iter();
    let mut only_words = false;
    while let Some(arg) = args.next() {
        if only_words || !arg.starts_with("--") {
            if command.verb.is_empty() {
                command.verb = arg;
            } else {
                command.words.push(arg);
            }
            continue;
        }
        if arg == "--" {
            only_words = true;
            continue;
        }
        let options = &mut command.options;
        match arg.as_str() {
            "--json" => command.json = true,
            "--stdio" => command.stdio = true,
            "--links" => options.links = true,
            "--offline" => options.offline = true,
            "--cookies" => options.cookies = true,
            "--http3" => options.http3 = true,
            "--allow-post" => options.allow_post = true,
            "--allow-private" => options.allow_private = true,
            "--third-party" => options.third_party = true,
            "--help" | "--version" => command.verb = arg,
            _ => {
                let value = args.next().ok_or_else(|| bad(format!("{arg} needs a value")))?;
                let number = || value.parse::<usize>().map_err(|_| bad(format!("{arg} needs a number")));
                match arg.as_str() {
                    "--max-tokens" => command.max_tokens = number()?,
                    "--objective" => options.objective = Some(value),
                    "--from" => command.from = Some(value),
                    "--output" => command.output = Some(value.into()),
                    "--site" => command.site = Some(value),
                    "--js" => {
                        options.js = match value.as_str() {
                            "auto" => Js::Auto,
                            "on" => Js::On,
                            "off" => Js::Off,
                            _ => return Err(bad("--js is auto, on or off".into())),
                        }
                    }
                    "--save-body" => options.save_body = Some(value.into()),
                    "--provider" => command.provider = value,
                    "--limit" => command.limit = number()?,
                    "--timeout" => options.limits.timeout_seconds = Some(number()? as u64),
                    "--max-bytes" => options.limits.max_bytes = Some(number()?),
                    "--user-agent" => options.user_agent = value,
                    "--tokenizer" if value == "estimate-v1" => {}
                    "--tokenizer" => {
                        return Err(Failure::new(Status::TokenizerUnavailable, "no model tokenizer is bundled; only estimate-v1"))
                    }
                    _ => return Err(bad(format!("unknown option {arg}"))),
                }
            }
        }
    }
    if command.max_tokens == 0 || command.max_tokens > 100_000 {
        return Err(bad("--max-tokens must be 1 to 100000".into()));
    }
    if !PROVIDERS.contains(&command.provider.as_str()) {
        return Err(bad(format!("providers: {}", PROVIDERS.join(", "))));
    }
    Ok(command)
}

pub(crate) fn position(text: &str) -> Result<Position, Failure> {
    Position::parse(text).ok_or_else(|| Failure::new(Status::InvalidRequest, "not a position"))
}

/// The part of a document that fits the token limit, as text or JSON.
pub(crate) fn respond(command: &Command, document: &Document, start: Position) -> Result<String, Failure> {
    let mut notes = document.notes.clone();
    if document.id.is_none() && !document.blocks.is_empty() {
        notes.push("not saved: for the rest, repeat the command with --from <next>".into());
    }
    let header = Header {
        url: document.url.clone(),
        title: document.title.clone(),
        retrieved_at: document.retrieved_at.clone(),
        notes,
        stale: document.stale,
        partial: document.partial,
    };
    pack(&header, &document.blocks, start, command.max_tokens, command.json, |p| match &document.id {
        Some(id) => format!("{id}:{}", p.to_text()),
        None => p.to_text(),
    })
}

/// A new document, starting where `--from` says.
pub(crate) fn first(command: &Command, document: Document) -> Result<String, Failure> {
    let start = match &command.from {
        Some(text) => position(text.rsplit(':').next().unwrap_or(text))?,
        None => Position::default(),
    };
    respond(command, &document, start)
}

fn run(command: &Command) -> Result<String, Failure> {
    let words = command.words.join(" ");
    let runtime = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Failure::new(Status::NetworkError, format!("cannot start: {e}")))
    };
    match command.verb.as_str() {
        // Started from a file manager or typed alone by a person, not by a script.
        verb if verb == "open" || (verb.is_empty() && view::possible()) => {
            view::run(&words, &command.provider, command.limit, &command.options).map(|()| String::new())
        }
        "" | "help" | "--help" => Ok(HELP.to_string()),
        "version" | "--version" => Ok(format!("gorilla-web {}\n", env!("CARGO_PKG_VERSION"))),
        "sandbox-check" => sandbox_check(),
        "agent" if command.stdio && command.words.is_empty() => stdio::run_stdio().map(|()| String::new()),
        "agent" => Err(Failure::new(Status::InvalidRequest, "agent takes --stdio with no extra arguments")),
        "fetch" if command.words.len() == 1 => first(command, runtime()?.block_on(web_core::fetch(&words, &command.options))?),
        "fetch" => Err(Failure::new(Status::InvalidRequest, "fetch takes exactly one URL")),
        "download" => {
            let path = command.output.as_deref().filter(|_| command.words.len() == 1);
            let path = path.ok_or_else(|| Failure::new(Status::InvalidRequest, "download takes one URL and --output FILE"))?;
            let done = runtime()?.block_on(web_core::download(&words, path, &command.options))?;
            let file = path.display().to_string();
            Ok(if command.json {
                serde_json::json!({"status": "OK", "url": done.final_url.as_str(), "file": file, "bytes": done.bytes,
                    "content_type": done.content_type, "sha256": done.sha256})
                .to_string()
            } else {
                format!(
                    "OK {}\nfile: {file}\nbytes: {}\ntype: {}\nsha256: {}\n",
                    done.final_url, done.bytes, done.content_type, done.sha256
                )
            })
        }
        "search" => {
            let search = web_core::search(&words, &command.provider, command.limit, &command.options);
            first(command, runtime()?.block_on(search)?)
        }
        "more" if command.words.len() == 1 => {
            let bad = || Failure::new(Status::InvalidRequest, "not a cursor");
            let (id, start) = words.split_once(':').ok_or_else(bad)?;
            respond(command, &web_core::open(id)?, position(start)?)
        }
        "cache" => match command.words.first().map(String::as_str) {
            Some("stats") if command.words.len() == 1 => {
                let st = web_core::cache_stats()?;
                Ok(if command.json {
                    serde_json::json!({
                        "status": "OK",
                        "path": st.path,
                        "entries": st.entries,
                        "hosts": st.hosts,
                        "total_bytes": st.total_bytes,
                        "db_bytes": st.db_bytes,
                    })
                    .to_string()
                } else {
                    format!(
                        "OK cache\npath: {}\nentries: {}\nhosts: {}\ntotal_bytes: {}\ndb_bytes: {}\n",
                        st.path, st.entries, st.hosts, st.total_bytes, st.db_bytes
                    )
                })
            }
            Some("clear") if command.words.len() == 1 => {
                let removed = web_core::cache_clear(command.site.as_deref())?;
                Ok(if command.json {
                    serde_json::json!({
                        "status": "OK",
                        "removed": removed,
                        "site": command.site,
                    })
                    .to_string()
                } else {
                    match &command.site {
                        Some(host) => format!("OK cleared {removed} cached entry(ies) for {host}\n"),
                        None => format!("OK cleared {removed} cached entry(ies)\n"),
                    }
                })
            }
            _ => Err(Failure::new(Status::InvalidRequest, "cache takes 'stats' or 'clear [--site HOST]'")),
        },
        "cookies" => match command.words.first().map(String::as_str) {
            Some("stats") if command.words.len() == 1 => {
                let st = web_core::cookie_stats()?;
                Ok(if command.json {
                    serde_json::json!({
                        "status": "OK",
                        "path": st.path,
                        "cookies": st.cookies,
                        "domains": st.domains,
                    })
                    .to_string()
                } else {
                    format!("OK cookies\npath: {}\ncookies: {}\ndomains: {}\n", st.path, st.cookies, st.domains)
                })
            }
            Some("clear") if command.words.len() == 1 => {
                let removed = web_core::cookie_clear(command.site.as_deref())?;
                Ok(if command.json {
                    serde_json::json!({
                        "status": "OK",
                        "removed": removed,
                        "site": command.site,
                    })
                    .to_string()
                } else {
                    match &command.site {
                        Some(host) => format!("OK erased {removed} cookie(s) for {host}\n"),
                        None => format!("OK erased {removed} cookie(s)\n"),
                    }
                })
            }
            _ => Err(Failure::new(Status::InvalidRequest, "cookies takes 'stats' or 'clear [--site HOST]'")),
        },
        other => Err(Failure::new(Status::InvalidRequest, format!("unknown or incomplete command '{other}' (see gorilla-web --help)"))),
    }
}

/// Evidence for the reader of what holds on this computer; fails if anything is allowed.
fn sandbox_check() -> Result<String, Failure> {
    let unsupported = |why: String| Failure::new(Status::UnsupportedApi, why);
    let (means, found) = web_core::sandbox_check().map_err(unsupported)?;
    let checks = [
        ("read a file", found.read_file),
        ("write a file", found.write_file),
        ("open a connection", found.connect),
        ("start a program", found.start_program),
    ];
    let lines: Vec<String> = checks.iter().map(|(what, can)| format!("{what}: {}", if *can { "ALLOWED" } else { "refused" })).collect();
    let text = format!("script process: {means}\n{}\n", lines.join("\n"));
    if checks.iter().any(|(_, can)| *can) {
        return Err(unsupported(text.replace('\n', "; ")));
    }
    Ok(format!("OK\n{text}"))
}

/// Short by construction: an error must not flood the caller's context.
pub(crate) fn describe(failure: &Failure, json: bool) -> String {
    let mut detail = failure.detail.clone();
    if let Some((cut, _)) = detail.char_indices().nth(300) {
        detail.truncate(cut);
    }
    let retryable = failure.status.retryable();
    if json {
        let retry_after = failure.retry_after.map(|s| format!(",\"retry_after\":{s}")).unwrap_or_default();
        format!(
            "{{\"status\":\"{}\",\"detail\":{},\"retryable\":{retryable}{retry_after}}}",
            failure.status.code(),
            serde_json::to_string(&detail).unwrap_or_default()
        )
    } else {
        let retry_after = failure.retry_after.map(|s| format!(", retry after {s} s")).unwrap_or_default();
        let retry = if retryable { "yes" } else { "no" };
        format!("{} {detail}\nretryable: {retry}{retry_after}\n", failure.status.code())
    }
}

fn main() -> ExitCode {
    // Page scripts run in this same program, started again with fewer rights.
    web_core::serve_if_script_process();
    // The script engine may use 4 MiB of stack; the main thread on Windows has only 1 MiB.
    let worker = std::thread::Builder::new().stack_size(16 << 20).spawn(command_line);
    worker.ok().and_then(|w| w.join().ok()).unwrap_or(ExitCode::FAILURE)
}

fn command_line() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let (out, code) = match parse(args).and_then(|c| run(&c)) {
        Ok(out) => (out, ExitCode::SUCCESS),
        Err(failure) => (describe(&failure, json), ExitCode::from(1)),
    };
    let mut stdout = std::io::stdout().lock();
    let newline = if out.is_empty() || out.ends_with('\n') { "" } else { "\n" };
    // A closed pipe is the reader's choice, not an error worth a panic.
    let _ = write!(stdout, "{out}{newline}");
    code
}
