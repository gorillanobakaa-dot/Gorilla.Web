# Gorilla.Web

A small native Rust web reader for LLMs and coding agents, meant to replace their separate
search, fetch and download tools. It returns a page or a result list within a token limit, and a
person can use it from a terminal. It runs page scripts in a small engine of its own. It is an
early part of a larger plan, not a finished browser.

## Install

Take one file from the [newest release](https://github.com/gorillanobakaa-dot/Gorilla.Web/releases/latest).
It installs both programs, an entry with an icon in the menus, and an uninstaller.

| System | File |
|---|---|
| Windows 10 or 11 (64-bit) | `gorilla-web-VERSION-windows-x86_64-setup.exe`, no administrator needed |
| Debian 12, Ubuntu 22.04 or newer | `gorilla-web_VERSION_amd64.deb`: `sudo apt install ./gorilla-web_VERSION_amd64.deb` |
| Mac with an Intel processor, macOS 10.13 or newer | `gorilla-web-VERSION-mac-10.13-x86_64.pkg` |

## Commands

```
gorilla-web fetch https://doc.rust-lang.org/book/ch03-02-data-types.html --max-tokens 700
gorilla-web search "how to cancel a tokio task" --limit 5
gorilla-web more <cursor> --max-tokens 500
gorilla-web fetch https://quotes.toscrape.com/js/ --js auto
gorilla-web download https://example.com/file.zip --output file.zip
gorilla-web --help
gorilla-web open
```

Output is compact text; `--json` gives one line of JSON. A long answer ends with `next:` (JSON:
`next`). `more` with that cursor returns the rest from the local cache without downloading.
Exit code 0 means content, 1 means a status code and a short reason.

## Terminal view

`gorilla-web open`, or `gorilla-web` alone in a terminal, shows pages as text with one line to type
in: words search the web, an address opens a page, a number opens that link, `d5` saves link 5 in
Downloads, `/word` finds in the page, `b` opens the page or search in your usual browser, `q`
leaves. `F1` lists the keys. The text is English; `GORILLA_WEB_LANG=ro` makes it Romanian.

Before a number is opened, the line above shows where it leads. Codes in a page that a terminal
would obey are dropped. Menus and other page furniture are left out, with their links. Pictures are
loaded on demand, simple forms can be sent (`f1 q=rust`), and cookies stay off until you type
`cookies`. There are no sign-ins or videos.

## Window

![A search in the Gorilla.Web window](docs/img/v0.1.6/search.png)

`gorilla-web-window` is a second program, for people: one bar for an address or words, Back,
Forward, Home, Reload, Settings, and the page as text with clickable links. `gorilla-web-window example.com` opens
there. Hovering a link shows where it leads; a right click saves it to Downloads or opens it in your
usual browser. Alt with the left or right arrow goes back and forward, F5 reloads, Ctrl+L goes to
the bar, Alt+Home goes to the first screen, Ctrl with + or - changes the size, Esc stops loading. A page that does not
open has a button that opens it in your usual browser. `GORILLA_WEB_LANG=ro` gives Romanian.

**Settings** holds four choices: text size, search engine, cookies, and light or dark colours. Under
"More" is the user agent: Firefox on a computer, Firefox on a phone, or your own text. Each choice works
at once and is kept in one small text file, `settings.txt`, in `%LOCALAPPDATA%\Gorilla.Web` on Windows,
`~/.config/gorilla-web` on Linux and `~/Library/Application Support/gorilla-web` on a Mac (or in
`gorilla-web-data` beside the program). No address, search or history is written there.
`gorilla-web-window --settings` starts on that page.

It draws with OpenGL 2.0 or newer; without it, it says so and names `gorilla-web open`. It saves no
history (pages go to the same cache as for the commands). Cookies are off until you turn them on in Settings. Like the terminal
view it is a person's tool, so it also asks `naver`. A picture or a download starts only with your
click. Right-to-left writing (Arabic, Hebrew) is shown wrongly: letters unjoined and in
the wrong order; use `fetch` or the terminal view for it. It is larger than `gorilla-web` (21 MB against 15 MB on Windows) and, on Linux, needs
the system's graphics libraries, so it is not part of the static build.

## Token limit

No model tokenizer is bundled. Counts are an **estimate** (`estimate-v1`, meant to run high) of
the whole response, header and JSON included. It is not a guarantee for any model.

## Status codes

From the plan: `OK`, `PARTIAL`, `JS_REQUIRED`, `UNSUPPORTED_API`, `ACCESS_DENIED`,
`CAPTCHA_REQUIRED`, `RATE_LIMITED`, `PROVIDER_AUTH_REQUIRED`, `TIMEOUT`, `BLOCKED_BY_POLICY`,
`TOKENIZER_UNAVAILABLE`, `BUDGET_TOO_SMALL`, `OFFLINE_MISS`, `STALE`.
Added, because the plan has no code for them: `NETWORK_ERROR`, `HTTP_ERROR`,
`UNSUPPORTED_CONTENT`, `INVALID_REQUEST`. `STALE` is not produced yet.

## JavaScript

`--js auto` (default) runs a page's scripts only when its HTML has little text; `on` runs them
whenever there are any; `off` never does. The notes of the response say that scripts ran, how many
requests they made, which hosts were blocked, which browser features are missing and the first
script errors. `UNSUPPORTED_API` or `JS_REQUIRED` means scripts left no text.

The engine is QuickJS NG (through `rquickjs`). The document model and Web APIs are written here
(`crates/web-js/src/dom.js`) and are partial: no layout, styles, canvas, cookies sent, workers,
`crypto`, WebSocket, `POST`, or upgrading of custom elements; observers never fire; `Intl` is a
plain English stand-in; the clock of timers is virtual.

Limits per page: 128 MiB of script memory, 4 MiB of stack, 3 s per run and 10 s of script time in
all, 150 requests, 8 MiB, no new request after 20 s, 2 script navigations. An endless loop is
interrupted.

Scripts reach the network only through the same rules as everything else. In addition they may
use only the page's own site (a guess from the host name, without the public suffix list) unless
`--third-party` is given, which keeps most analytics and advertising out. With
`--allow-private`, private addresses open up only for the page's own host.

### The script process

QuickJS is C code, so it does not run in the program's own process. The program starts itself again,
with no environment variables of yours, and that child holds the engine and the page. It asks the
parent for every address; the parent applies the network rules. If the child cannot be restricted,
scripts are not run. `gorilla-web sandbox-check` makes the child try four things and prints what
your system did.

| System | The child cannot | Still possible |
|-|-|-|
| Windows (AppContainer without capabilities, job object) | use the network, including this computer's own ports; read or write your files; start programs; use the clipboard; reach other windows; use more than 1 GiB | read what Windows lets every AppContainer read (system files, parts of the registry); use processor time until the time limits |
| Linux, x86-64 and ARM64 (seccomp filter) | open any file, socket, process or thread; signal or trace other processes; use more than 1 GiB of address space | compute, and write to the two pipes it was given; the kernel's own bugs in the allowed calls |
| macOS (`sandbox_init`, a profile that denies everything) | open files or connections, start programs | what the profile cannot deny; Apple calls this interface deprecated, and it may disappear |
| Others | nothing is run | |

On Windows the first run registers an AppContainer profile named `gorilla-web.script-sandbox` for
your user: a folder under `%LOCALAPPDATA%\Packages` and a registry entry, which stay after the
program is removed.

This lowers what a flaw in the engine can do; it is not a proof. The HTML parser, the text
extraction and the network code stay in the main process (Rust). For pages you do not trust,
`--js off` runs no script at all.

A captcha or bot check is detected before any script runs, and its script is not run. This
includes Google's "enable JavaScript" page.

| Page | Without scripts | With scripts, 2026-12-07 |
|-|-|-|
| quotes.toscrape.com/js | `JS_REQUIRED` | the quotes |
| todomvc.com React example | `JS_REQUIRED` | the page's text |
| crates.io crate page | `JS_REQUIRED` | **still fails**: the app ends on its own error page |
| petstore.swagger.io | `JS_REQUIRED` | **still fails** |
| hn.algolia.com | `JS_REQUIRED` | **still fails**: script time limit, third-party host |

## Download

`download URL --output FILE` stores the bytes as sent (no decompression) and prints their size and
SHA-256. It never replaces an existing file, never opens or runs the file, removes its own partial
file after a failure, and on Windows marks the file as coming from the internet. Same address
rules; at most 100 MiB and 600 s unless `--max-bytes` and `--timeout` say otherwise.


## Network rules

- GET only (page scripts too), except a form that you send; agents need `--allow-post`. No cookies unless
  `--cookies` turns them on, no proxy from the environment, no referrer.
- Only `http` and `https`; no credentials in URLs.
- Loopback, private, link-local, multicast and reserved addresses are refused. The check covers
  address literals, every DNS answer (the connection uses only checked answers) and every
  redirect. `--allow-private` turns this off for one call.
- 10 s to connect, 30 s for the whole request, 5 redirects, 4 MiB decoded body.
- Certificates are verified against Mozilla's roots compiled into the program. There is no switch
  to turn verification off. Revocation (OCSP, CRL) is not checked, and a root added only to the
  operating system's store (for example a company proxy) is not trusted.
- A CAPTCHA or refusal ends the request to that site. It is not retried or worked around.
- `robots.txt` is not read: each request is one that the caller asked for, not a crawl.

## User agent

By default every request says it is desktop Firefox on the current operating system (owner's
decision), for example on Windows:

```
User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:161.0) Gecko/20100101 Firefox/161.0
Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8
Accept-Language: en-US,en;q=0.5
Accept-Encoding: zstd, gzip, deflate, br
```

The string is in one place (`crates/web-net`) and its version is updated by hand with a new build.
`--user-agent`, `GORILLA_WEB_USER_AGENT` or the window's Settings replace it. The program is not Firefox: its script
engine, TLS and HTTP behavior are not Firefox's, and scripts can tell. It does not imitate them
further. It never changes identity after a refusal and never uses a crawler's name.

## Search

Engines are asked directly, with no account, key or service in between. The default `auto` asks a
group of engines **at the same time**, joins the results and names the engines that failed:

1. `open-meteo`, only for the weather of a place ("weather in London now", "vremea mâine la Cluj").
   It answers with numbers, and nobody else is asked.
2. `duckduckgo`, `brave`, `bing`, `seznam`, and `naver` for a person in the terminal view.
3. `wikipedia`, `marginalia`, only when there are fewer than 5 results about the query (or the
   number asked for, if less).

Slow engines get 0.7 seconds more once there are enough results with a good engine among them, and
3 seconds more after the first result. **Each engine asked sees the query, your IP address and the
user agent**; asking at the same time is faster and tells more of them. `--provider NAME` asks only
that one.

`naver` is asked only for searches a person types in the terminal view. Its `robots.txt` forbids
retrieval for language models, so `gorilla-web search` does not ask it, not even by name.

A captcha or refusal is not solved or bypassed; that engine is then left alone for 30 minutes.
Searches to one engine are at least 3 seconds apart, and the same search within 15 minutes is
answered from the saved copy.

The answers of `duckduckgo` and `brave` are kept whole when one result is about the query. From the
others, `auto` keeps only results with two of its words and at least three in five, counting words
of four letters or more. With several engines, results with more of the words come first. That is a
word count, not a judgment of quality.

| Engine | Seen on 2026-12-07 from this computer |
|-|-|
| `duckduckgo` | good results (person, news), then `CAPTCHA_REQUIRED` after a few searches |
| `brave` | answers, but puts almost every result behind its own "Check this link" page, which is not passed: about one usable result; also `RATE_LIMITED` |
| `naver` (terminal view only) | a Korean engine; answered every search. Good and recent in English, weaker for Romanian local questions |
| `seznam` | a Czech engine with its own index; answered all of about 40 searches. Good for people, medicine and programming, weak for Romanian local questions, and it prefers Czech pages. Advertisements are left out |
| `open-meteo` | public API, no key; temperature, wind, sky and three days for a named place. Free for non-commercial use, data under CC BY 4.0 |
| `marginalia` | real results for programming and some general queries; nothing recognized for a Romanian one |
| `wikipedia` | public API; articles only, Romanian when the query looks Romanian, else English |
| `bing` | changes: good pages for most of one series of ten searches, unrelated ones for most of another. The unrelated ones are dropped |
| `google` (only by name) | `JS_REQUIRED`; its script page is a bot check, so nothing is obtained. Not worked around |
| `stackoverflow` (only by name) | public API, real results; long queries often find nothing |

A last series of 10 everyday questions without `naver`, four of them in Romanian,
took 0.3 to 4 seconds each. By their first titles, 9 had results about the question; the price of
petrol in Romania had weak ones. An earlier series was worse, because Bing answered it with
unrelated pages. Sharing words is not being right: read the page before relying on it.

The RSS searches of Bing and Google News also answer, but their text allows only personal feed
readers, so they are not used.

Terms of automated use were not reviewed, except as said above for Naver and Open-Meteo. The
`robots.txt` of Brave, Bing, Seznam, Marginalia and Naver disallow their result pages for crawlers;
this program sends one request to an engine for one search and opens no result.
No third-party parser code was copied; the parsers are written here.

## Local data

Responses are saved for `more` in `GORILLA_WEB_CACHE`, else `gorilla-web-data` beside the program
if that folder exists (portable use), else the user cache folder
(`%LOCALAPPDATA%\Gorilla.Web\cache` on Windows). At most 2,000 entries and 512 MiB are kept. Saved search
results include the query, in plain text. Pages sent with `Cache-Control: no-store` are not saved;
use `fetch URL --from <next>` for their rest.

## Privacy and dependencies

The program has no telemetry, update check or remote configuration. It contacts only what the
command names, its redirects, what a fetched page's scripts ask for (see JavaScript), and the
system DNS resolver.

| Dependency | Does | Who acts, who learns |
|-|-|-|
| `reqwest`, `hyper`, `h2`, `tokio` | HTTP | Local code. The site contacted learns the request. |
| `rustls`, `ring`, `webpki-roots` | TLS | Local code. Mozilla's root list decides who is trusted; it changes only with a rebuild. |
| `scraper`, `html5ever`, `ego-tree` | HTML parsing | Local code. |
| `rquickjs`, QuickJS NG | runs page scripts | Local code (C, compiled in). The code it runs comes from the page; what that asks for is limited as above, and each site asked learns the request. |
| `windows-sys`, `libc` | restricting the script process | Local code; the operating system enforces it. |
| `eframe`, `egui`, `winit`, `glow` (window only) | window and drawing | Local code; the system's graphics driver draws. Its fonts (OFL, Ubuntu font license) are compiled in. |
| search engines | results | Each engine asked learns the query and the address; Bing is Microsoft, Google is Google, Naver is in South Korea, Seznam in Czechia. |
| Open-Meteo | weather | Learns the place asked about and the address. |
| `url`, `encoding_rs`, `serde`, `serde_json`, compression crates | formats | Local code. |
| crates.io | build time only | Serves the versions in `Cargo.lock`; learns what is downloaded and from which address. |

GitHub checks every change with `cargo deny` (`deny.toml`): licenses, known security advisories
(RustSec) and where each crate comes from. That is a check against published lists, not a review of
the code. Licenses: [docs/THIRD_PARTY_LICENSES.md](docs/THIRD_PARTY_LICENSES.md), rewritten with
`python tests/licenses.py --write`.

## Freshness and conflicts

A copy that was not downloaded by this call says so in a `freshness:` note: `cached`, `revalidated`
or `stale`. Where two passages or sources give different values, a `conflict:` note names them and
both are kept. `--json` has the same as `freshness` (`live` when downloaded now) and `conflicts`.

## Speed

CI prints the time of text extraction, duplicate removal and packing on Windows, Linux and an Intel
Mac (the `speed_` tests). The limits catch only a large slowdown. There is no comparison with other
programs.

## Not built, and why

- **Model tokenizers.** Counts are `estimate-v1`, which counts high on purpose. Anthropic publishes
  no tokenizer for its current models, so exact counts could cover some vendors only; each table
  adds megabytes to the program and goes out of date with the next model.
- **Signed checksums.** CI writes `SHA256SUMS` beside each program, which detects a damaged or
  swapped file. It is not a signature. The releases are unsigned too: a signing key kept on
  GitHub would prove only that GitHub built the file. A signature needs a key the owner holds.

## Build

You need [Rust](https://rustup.rs) and a C compiler (QuickJS is C): Visual Studio Build Tools on
Windows, `gcc` or `clang` on Linux.

```
git clone https://github.com/gorillanobakaa-dot/Gorilla.Web
cd Gorilla.Web
cargo build --release --locked
```

The programs are `target/release/gorilla-web` and `gorilla-web-window` (with `.exe` on Windows). Each
is one file: copy it anywhere. `cargo build --release --locked -p web-cli` builds only the first. `cargo test --release --locked` runs the tests; GitHub runs both on Windows, Linux and
an Intel Mac for every change (`.github/workflows/ci.yml`).

With Fieldkit: `fieldkit emerge run emerge/gorilla-web.yaml --var src=<this folder>`, and
`--var exe=.exe` on Windows.

## In Gorilla OpenCode

[Gorilla OpenCode](https://github.com/gorillanobakaa-dot/Gorilla.Opencode) asks this program first
for pages and web searches when it finds `gorilla-web` on PATH or, on Windows, in
`%LOCALAPPDATA%\Programs\Gorilla.Web`. Without it, Gorilla OpenCode uses its own older routes.

## License

Copyright (C) 2026 gorillanobakaa-dot. [AGPL-3.0-or-later](LICENSE): you may use, change and share it.
Whoever distributes it, or lets people use a changed version over a network, gives them its source
under the same license. The libraries it contains keep their own licenses, listed above.

## Layout

`crates/web-policy` (codes, URL and address rules), `web-net` (the only code that connects),
`web-extract` (HTML to blocks), `web-js` (script engine, DOM and its restricted process), `web-budget` (token limit, cursors), `web-search` (providers),
`web-core` (fetch, search, more), `web-view` (what both views share), `web-cli` (the program),
`web-window` (the window). `fixtures/` holds written test pages.
