# Gorilla.Web

A small native Rust web reader for LLMs and coding agents. It fetches, cleans and returns a
page or a result list within a token limit. This is the first thin slice of a larger plan, not a
finished browser.

## Commands

```
gorilla-web fetch https://doc.rust-lang.org/book/ch03-02-data-types.html --max-tokens 700
gorilla-web search "how to cancel a tokio task" --limit 5
gorilla-web more <cursor> --max-tokens 500
gorilla-web --help
```

Output is compact text; `--json` gives one line of JSON. A long answer ends with `next:` (JSON:
`next`). `more` with that cursor returns the rest from the local cache without downloading.
Exit code 0 means content, 1 means a status code and a short reason.

## Token limit

No model tokenizer is bundled. Counts are an **estimate** (`estimate-v1`, meant to run high) of
the whole response, header and JSON included. It is not a guarantee for any model.

## Status codes

From the plan: `OK`, `PARTIAL`, `JS_REQUIRED`, `UNSUPPORTED_API`, `ACCESS_DENIED`,
`CAPTCHA_REQUIRED`, `RATE_LIMITED`, `PROVIDER_AUTH_REQUIRED`, `TIMEOUT`, `BLOCKED_BY_POLICY`,
`TOKENIZER_UNAVAILABLE`, `BUDGET_TOO_SMALL`, `OFFLINE_MISS`, `STALE`.
Added, because the plan has no code for them: `NETWORK_ERROR`, `HTTP_ERROR`,
`UNSUPPORTED_CONTENT`, `INVALID_REQUEST`. `UNSUPPORTED_API` and `STALE` are not produced yet.

## Network rules

- GET only. No cookies, no proxy from the environment, no referrer.
- Only `http` and `https`; no credentials in URLs.
- Loopback, private, link-local, multicast and reserved addresses are refused. The check covers
  address literals, every DNS answer (the connection uses only checked answers) and every
  redirect. `--allow-private` turns this off for one call.
- 10 s to connect, 30 s for the whole request, 5 redirects, 4 MiB decoded body.
- Certificates are verified against Mozilla's roots compiled into the program. There is no switch
  to turn verification off. Revocation (OCSP, CRL) is not checked, and a root added only to the
  operating system's store (for example a company proxy) is not trusted.
- A CAPTCHA or refusal ends the request. Nothing is retried or worked around.
- `robots.txt` is not read: each request is one that the caller asked for, not a crawl.

## User agent

Default: `Mozilla/5.0 (compatible; Gorilla.Web/0.1.0)`. `--user-agent` or
`GORILLA_WEB_USER_AGENT` sends any other string, a Firefox or Chrome one included. The string
does not make this program that browser and may not change what a site allows.

## Search providers

The program asks only the chosen provider (`--provider` or `GORILLA_WEB_PROVIDER`) and never falls
back to another by itself. **The provider sees the query, your IP address and the user agent.**

| Name | Interface | Seen on 2026-12-07 | Notes |
|-|-|-|-|
| `duckduckgo` (default) | HTML page | real results | Terms for automated use not reviewed. |
| `stackoverflow` | public Stack Exchange API | real results | Programming only. Narrow matching: long queries often return nothing. |
| `marginalia` | public API, shared key `public` | `RATE_LIMITED` | Parser tested only on a written sample. Non-commercial license (CC-BY-NC-SA 4.0) on free keys. |
| `brave` | HTML page | challenge | Parser tested only on a written sample, **not on a real Brave page**. `robots.txt` disallows `/search` for crawlers. |
| `google` | none | `PROVIDER_AUTH_REQUIRED` | Sends nothing. A place for an authorized interface. |

Open question for the owner: the plan asks for proper Google searches and also says automated
Google queries need permission and that refusals are not bypassed. The provider interface
(`Provider` in `crates/web-search`) is open for whichever way that is decided.

## Local data

Responses are saved for `more` in `GORILLA_WEB_CACHE`, else `gorilla-web-data` beside the program
if that folder exists (portable use), else the user cache folder
(`%LOCALAPPDATA%\Gorilla.Web\cache` on Windows). At most 200 entries are kept. Saved search
results include the query, in plain text. Pages sent with `Cache-Control: no-store` are not saved;
use `fetch URL --from <next>` for their rest.

## Privacy and dependencies

The program has no telemetry, update check or remote configuration. It contacts only what the
command names, its redirects, and the system DNS resolver.

| Dependency | Does | Who acts, who learns |
|-|-|-|
| `reqwest`, `hyper`, `h2`, `tokio` | HTTP | Local code. The site contacted learns the request. |
| `rustls`, `ring`, `webpki-roots` | TLS | Local code. Mozilla's root list decides who is trusted; it changes only with a rebuild. |
| `scraper`, `html5ever` | HTML parsing | Local code. |
| `url`, `encoding_rs`, `serde`, `serde_json`, compression crates | formats | Local code. |
| crates.io | build time only | Serves the versions in `Cargo.lock`; learns what is downloaded and from which address. |

The dependency tree has not been audited (`cargo-deny`, `cargo-audit` not run).

## Not in this version

JavaScript, the human terminal browser (or any GUI), PDF and images, cookies and sessions, forms,
HTTP/3, relevance ranking and duplicate removal inside a page, the persistent index, a
`--stdio` agent protocol, wiring into Gorilla OpenCode or Fieldkit, and any build or check on
Linux or macOS.

## Build

```
fieldkit emerge run emerge/gorilla-web.yaml --var src=<this folder> --var exe=.exe
```

`--mode release` also runs the tests. There is no CI because there is no remote repository.

## Layout

`crates/web-policy` (codes, URL and address rules), `web-net` (the only code that connects),
`web-extract` (HTML to blocks), `web-budget` (token limit, cursors), `web-search` (providers),
`web-core` (fetch, search, more), `web-cli` (the program). `fixtures/` holds written test pages.
