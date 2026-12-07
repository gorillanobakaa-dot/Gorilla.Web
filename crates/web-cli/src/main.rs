//! `gorilla-web`: stdout carries only the response.

use std::io::Write;
use std::process::ExitCode;

use web_core::{NetLimits, Options, DEFAULT_PROVIDER, DEFAULT_USER_AGENT, PROVIDERS};
use web_policy::{Failure, Status};

const HELP: &str = "gorilla-web: fetch and search for coding agents

  gorilla-web fetch URL        clean text of one page
  gorilla-web search WORDS     search results with the real site of each
  gorilla-web more CURSOR      the rest of a long response (no download)
  gorilla-web --version

Options:
  --max-tokens N     limit for the whole response, estimated (default 2000)
  --json             one line of JSON instead of text
  --links            fetch: add the page's links after the content
  --from POSITION    fetch: start there (when a page could not be saved)
  --save-body FILE   fetch: also write the body as received to a local file
  --provider NAME    search: duckduckgo (default), brave, marginalia, stackoverflow, google
  --limit N          search: number of results, 1 to 20 (default 8)
  --timeout SECONDS  deadline including redirects (default 30)
  --max-bytes N      largest decoded body (default 4194304)
  --user-agent S     default: Mozilla/5.0 (compatible; Gorilla.Web/VERSION)
  --tokenizer ID     only 'estimate-v1' exists in this version
  --allow-private    permit loopback and private network addresses

Environment: GORILLA_WEB_USER_AGENT, GORILLA_WEB_PROVIDER, GORILLA_WEB_CACHE,
GORILLA_WEB_MARGINALIA_KEY
";

struct Command {
    verb: String,
    words: Vec<String>,
    provider: String,
    limit: usize,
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
            "--json" => options.json = true,
            "--links" => options.links = true,
            "--allow-private" => options.allow_private = true,
            "--help" | "--version" => command.verb = arg,
            _ => {
                let value = args.next().ok_or_else(|| bad(format!("{arg} needs a value")))?;
                let number = || value.parse::<usize>().map_err(|_| bad(format!("{arg} needs a number")));
                match arg.as_str() {
                    "--max-tokens" => options.max_tokens = number()?,
                    "--from" => options.from = Some(value),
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
    if command.options.max_tokens == 0 || command.options.max_tokens > 100_000 {
        return Err(bad("--max-tokens must be 1 to 100000".into()));
    }
    if !PROVIDERS.contains(&command.provider.as_str()) {
        return Err(bad(format!("providers: {}", PROVIDERS.join(", "))));
    }
    Ok(command)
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
        "" | "help" | "--help" => Ok(HELP.to_string()),
        "version" | "--version" => Ok(format!("gorilla-web {}\n", env!("CARGO_PKG_VERSION"))),
        "fetch" if command.words.len() == 1 => runtime()?.block_on(web_core::fetch(&words, &command.options)),
        "fetch" => Err(Failure::new(Status::InvalidRequest, "fetch takes exactly one URL")),
        "search" => runtime()?.block_on(web_core::search(&words, &command.provider, command.limit, &command.options)),
        "more" if command.words.len() == 1 => web_core::more(&words, &command.options),
        other => Err(Failure::new(Status::InvalidRequest, format!("unknown or incomplete command '{other}' (see gorilla-web --help)"))),
    }
}

/// Short by construction: an error must not flood the caller's context.
fn describe(failure: &Failure, json: bool) -> String {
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
            web_core::json_string(&detail)
        )
    } else {
        let retry_after = failure.retry_after.map(|s| format!(", retry after {s} s")).unwrap_or_default();
        let retry = if retryable { "yes" } else { "no" };
        format!("{} {detail}\nretryable: {retry}{retry_after}\n", failure.status.code())
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let (out, code) = match parse(args).and_then(|c| run(&c)) {
        Ok(out) => (out, ExitCode::SUCCESS),
        Err(failure) => (describe(&failure, json), ExitCode::from(1)),
    };
    let mut stdout = std::io::stdout().lock();
    let newline = if out.ends_with('\n') { "" } else { "\n" };
    // A closed pipe is the reader's choice, not an error worth a panic.
    let _ = write!(stdout, "{out}{newline}");
    code
}
