# Gorilla.Web 0.1.6: first tagged release, with installers proven on three systems

**Version:** 0.1.6
**Date:** 2026-12-24

---

## Summary

First tagged release of the Cargo workspace. The engine is what 0.1.5 had on `main`. New: a Windows setup program, a `.deb`, a macOS `.pkg`, icons in both programs, and a workflow that builds, installs, runs and removes each installer on its own system. Two programs: `gorilla-web` (commands, terminal view, JSONL agent protocol) and `gorilla-web-window` (`eframe` with the `glow` renderer, OpenGL 2.0).

## Known alternatives considered

A crate for the Windows icon was not added: a build script of about 50 lines writes the `.res` file that the MSVC linker takes. Loose program files are not published: every file on the page was installed and removed on a clean machine first. A signature made with a key kept on GitHub was rejected, because it proves only that GitHub built the file.

## Architecture impact

None in the engine. `web-net` is still the only crate that connects. Page scripts still run in a separate process: AppContainer and a job object on Windows, seccomp on Linux, `sandbox_init` on macOS; if the process cannot be restricted, no script runs.

## Toolchain

```
Rust stable and a C compiler (QuickJS NG is C). `cargo build --release --locked`. Windows links the C runtime statically; the `.deb` is built on Ubuntu 22.04 (glibc 2.35); macOS uses deployment target 10.13.
```

## Resource deltas

N/A (first release)

## Code changes

| File | Change | Old Behavior | New Behavior |
|------|--------|--------------|--------------|
| ``packaging/exe_icon.rs`` | added | No icon in the programs. | Build script of both programs; writes a `.res` from the `.ico`. No new crate. |
| ``packaging/windows/gorilla-web.iss`` | added | No installer. | Inno Setup, per user: Start menu, Desktop, PATH, uninstaller. |
| ``packaging/linux/build-deb.sh`` | added | No package. | `.deb` with menu entry and icons. |
| ``packaging/macos/build-pkg.sh`` | added | No package. | `.pkg` with an app bundle and an uninstaller; refuses a program that needs a macOS above 10.13. |
| ``packaging/no-shadow.sh`` | added | An older copy earlier on PATH kept starting. | Older copies are renamed to `NAME.replaced-by-VERSION`. Nothing is deleted. |
| ``crates/web-window/src/main.rs`` | modified | The default icon of the window library. | Own window icon and application id `org.gorilla.Web`. |
| ``.github/workflows/release-candidate.yml`` | added | Programs were built, never installed. | Builds, installs, checks and removes each installer. |

## Subsystem changes

**NETWORK:** Only `http` and `https`. Private and loopback addresses are refused in the address, in every DNS answer and after every redirect. `rustls` with the Mozilla roots compiled in. HTTP/3 with `--http3`.

**SEARCH:** Engines are asked at the same time, with no account, key or service in between. A CAPTCHA is reported, never bypassed. `robots.txt` is not read: each request is one that a person or program asked for.

**TOKEN LIMIT:** The whole answer stays under `--max-tokens`, counted with an estimate (`estimate-v1`) that runs high. `more CURSOR` returns the rest without a download.

**CACHE:** SQLite with an FTS5 index, at most 2,000 entries and 512 MiB. `--offline` and `--provider local` use no network.

## Test coverage

- **Added:** `release-candidate.yml`: the installed program reads a page; menu entry, icons, PATH and a planted older copy are checked; the uninstall must leave nothing.
- **Removed:** None.
- **Notes:** Not tested: a start on macOS 10.13 itself (GitHub has no such machine; the build checks only the minimum version written in the program), Macs with an Apple chip, and a computer without OpenGL 2.0.

## Security posture

No telemetry, update check or remote configuration. The installers are unsigned: compare the SHA-256 values in the table on this page. The default user agent is a desktop Firefox string; `--user-agent` replaces it.

## Deployment

**Prerequisites:**
- Rust stable
- A C compiler

```bash
# fetch
git clone --branch v0.1.6 https://github.com/gorillanobakaa-dot/Gorilla.Web
# Expected: A folder named `Gorilla.Web`
# install
cargo build --release --locked
# Expected: `Finished` and two programs in `target/release`
# verify
target/release/gorilla-web --version
# Expected: `gorilla-web 0.1.6`
# verify_active
target/release/gorilla-web sandbox-check
# Expected: A line that starts with `OK`
```

**Rollback:**
  1. There is no earlier release; remove the program
     `sudo apt remove gorilla-web`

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