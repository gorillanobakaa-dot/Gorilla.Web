# Gorilla.Web 0.1.7: window settings that persist, Home, and exits on failed pages

**Version:** 0.1.7
**Date:** 2026-12-24

---

## Summary

Changes only the window and two small places in `web-net` and `web-core`. The commands, the JSONL protocol and the engine are the same as in 0.1.6. `gorilla-web-window --settings` starts with the settings page open.

## Known alternatives considered

The persistence feature of `eframe` was not used: it adds crates and also stores window state. The settings are a `name=value` text file of six lines, read up to 4 KiB, written beside and renamed. The file is not in the cache folder, because systems and people empty that one.

## Architecture impact

None in the engine. `web-net` is still the only crate that connects. Page scripts still run in a separate process: AppContainer and a job object on Windows, seccomp on Linux, `sandbox_init` on macOS; if the process cannot be restricted, no script runs.

## Toolchain

```
Rust stable and a C compiler (QuickJS NG is C). `cargo build --release --locked`. Windows links the C runtime statically; the `.deb` is built on Ubuntu 22.04 (glibc 2.35); macOS uses deployment target 10.13.
```

## Resource deltas

Measured on one Windows 11 laptop, installed 0.1.6 against this version, the Wikipedia article "Gorilla" open: idle processor use of one core 3.1% before, 0% after (median of nine one-second samples, twice). Working set of the window: 101 MB at start, about 110 to 126 MB with that page. `gorilla-web fetch` of the same page peaks at 23 MB.

## Code changes

| File | Change | Old Behavior | New Behavior |
|------|--------|--------------|--------------|
| ``crates/web-window/src/settings.rs`` | added | Nothing was kept. | Settings file: parse, save, apply. A wrong line leaves that one choice at its default. |
| ``crates/web-window/src/main.rs`` | modified | Cookie buttons in the bar; Back disabled while loading. | Settings page, Home (Alt+Home), Back leaves settings or stops a load, buttons under a failed page. The caret does not blink. |
| ``crates/web-core/src/lib.rs`` | modified | Only the cache folder. | `settings_file()`: `%LOCALAPPDATA%\\Gorilla.Web`, `~/Library/Application Support/gorilla-web`, `$XDG_CONFIG_HOME/gorilla-web`, or `gorilla-web-data` beside the program. |
| ``crates/web-net/src/lib.rs`` | modified | One user agent. | `PHONE_USER_AGENT`, sent only when chosen. |

## Subsystem changes

**NETWORK:** Only `http` and `https`. Private and loopback addresses are refused in the address, in every DNS answer and after every redirect. `rustls` with the Mozilla roots compiled in. HTTP/3 with `--http3`.

**SEARCH:** Engines are asked at the same time, with no account, key or service in between. A CAPTCHA is reported, never bypassed. `robots.txt` is not read: each request is one that a person or program asked for.

**TOKEN LIMIT:** The whole answer stays under `--max-tokens`, counted with an estimate (`estimate-v1`) that runs high. `more CURSOR` returns the rest without a download.

**CACHE:** SQLite with an FTS5 index, at most 2,000 entries and 512 MiB. `--offline` and `--provider local` use no network.

## Test coverage

- **Added:** Settings survive a restart; a damaged file starts with defaults; an unusable user agent is never sent; a failed page keeps its exits after Home and Back; Back stops a page that never arrives; Ctrl and + is remembered.
- **Removed:** None.
- **Notes:** Not tested: a start on macOS 10.13 itself (GitHub has no such machine; the build checks only the minimum version written in the program), Macs with an Apple chip, and a computer without OpenGL 2.0.

## Security posture

No telemetry, update check or remote configuration. The installers are unsigned: compare the SHA-256 values in the table on this page. The settings file holds no addresses, searches or history. The default user agent is a desktop Firefox string; `--user-agent` or the window's settings replace it.

## Deployment

**Prerequisites:**
- Rust stable
- A C compiler

```bash
# fetch
git clone --branch v0.1.7 https://github.com/gorillanobakaa-dot/Gorilla.Web
# Expected: A folder named `Gorilla.Web`
# install
cargo build --release --locked
# Expected: `Finished` and two programs in `target/release`
# verify
target/release/gorilla-web --version
# Expected: `gorilla-web 0.1.7`
# verify_active
target/release/gorilla-web sandbox-check
# Expected: A line that starts with `OK`
```

**Rollback:**
  1. Install 0.1.6 again; it ignores the settings file
     `sudo apt install --allow-downgrades ./gorilla-web_0.1.6_amd64.deb`

## Known issues

**[medium]** `JS_REQUIRED` or `UNSUPPORTED_API` (deferred to next version)
- Cause: The document model for page scripts is partial: no layout, canvas, WebSocket or custom element upgrades
- Remedy: Open the page in a full browser

**[low]** A company website fails with a certificate error (deferred to next version)
- Cause: Only the compiled-in Mozilla roots are trusted, not a root added to the operating system
- Remedy: None in this version

## Claim sources

| Claim | Basis | Evidence |
|-------|-------|----------|
| Each installer is installed and removed on a clean machine | 📄 stated in input | .github/workflows/release-candidate.yml |
| Cache limits | 📄 stated in input | crates/web-cache/src/lib.rs MAX_ENTRIES, MAX_BYTES |


---
**How to verify this document:**
`📄 stated in input` — the model's phrasing of something your source text said.
Find the matching line in the original to verify.
`🤖 model inference` — the model's own judgment or synthesis. Treat as opinion,
not measurement. Re-run on the same input and check whether specific numbers
stay consistent between runs.

*Auto-generated DITA-structured technical release notes.*