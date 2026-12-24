# Gorilla.Web: a small web reader for people and language models

## What this is

Gorilla.Web is a small program that searches and reads the web as plain text. Version 0.1.7 gives its window a settings page, a Home button, and a way on from every page.

- **Settings.** Text size, search engine, cookies and colours. Each choice works at once and is still there after you close the window.
- **Home and Back always work.** Back also leaves the settings and stops a page that never arrives.
- **A page that does not open is no longer a dead end.** One button opens it in your usual browser.
- **You choose what the program says it is.** Under "More" in the settings you can set the user agent, the short text that every website sees.

![The settings page with four choices](https://raw.githubusercontent.com/gorillanobakaa-dot/Gorilla.Web/v0.1.7/docs/img/v0.1.7/settings.png)

![A page that did not open, with the button that opens it in your usual browser](https://raw.githubusercontent.com/gorillanobakaa-dot/Gorilla.Web/v0.1.7/docs/img/v0.1.7/not-opened.png)

## Should you download it

Yes, if you want to read articles, documentation or search results without the clutter. If you have 0.1.6, install this one over it. It does not replace your usual browser: there are no videos, no sign-ins and no page layout.

## Why this matters

In 0.1.6 you could change the text size only with a key combination, and it was forgotten when you closed the window. A person who cannot read small text had to do it again every time.

---
# In plain language: everything in this release

This is the complete explanation, not a summary of one. Nothing below is behind a link.

<!-- plain-language track: in full, on this page -->

### Why this release exists

Gorilla.Web shows the text of web pages. Think of a newspaper with the adverts cut out: the same article, with nothing around it.

The first version had no settings page. When a page needed a full browser, the window said so and left you there. This version repairs both.

### What you will notice

**Settings**
- Before: The text size was forgotten when you closed the window, and the search engine could not be changed there.
- After:  Click **Settings**. You choose the text size, the search engine, cookies, and light or dark colours. The choices stay.
- Affects: Everyone who uses the window

**Home and Back**
- Before: There was no Home, and Back did nothing while a page was loading.
- After:  **Home** shows the first screen from anywhere. **Back** always goes one step back.
- Affects: Everyone who uses the window

**A page that does not open**
- Before: You read "The page needs a full browser" and had to copy the address yourself.
- After:  Click **Open in your browser**. **Try again** is beside it.
- Affects: Everyone, for example with music and video sites

**What websites are told**
- Before: The window always said that it is Firefox on a computer. Only the terminal could change that.
- After:  In Settings, open **More**. Choose Firefox on a computer, Firefox on a phone, or your own text.
- Affects: People who want another version of a page

**A window that is only open**
- Before: On our laptop, a long page used about 3% of one processor core while nobody touched it, because of the blinking line in the address box.
- After:  That line no longer blinks. The same page used 0%.
- Affects: Everyone, most of all old laptops

### Deliberately not done

- **Videos, sign-ins and page layout** — Those need a full browser. Keep yours for them.
- **Automatic updates** — The program would have to call home to look for them. It does not. You look at the release page when you want to.
- **Getting around a page that asks if you are a robot** — The site has said no. Gorilla.Web tells you so and stops.

### Privacy and security

The program sends no usage reports and does not look for updates. The search engines that are asked see your words and the internet address of your computer; a website sees that you opened it. Copies of the last pages and searches stay on your computer, with your search words as plain text, so that a page opens again without a second download. `gorilla-web cache clear` erases them. Cookies are off until you turn them on. Page scripts run in a closed-off process that cannot read your files or start programs. That lowers the risk, but it is not a guarantee.

### How to install

**Before you start:**
- Windows 10 or 11 (64-bit), or
- Debian 12 or Ubuntu 22.04, or newer (64-bit Intel or AMD), or
- a Mac with an Intel processor and macOS 10.13 or newer

**Step 1:** Download one file from this page. Windows: the file that ends in `setup.exe`. Debian and Ubuntu: `.deb`. Mac: `.pkg`.
✓ The file is in your Downloads folder.

**Step 2:** Windows: open the file. If a blue screen says that Windows protected your PC, choose **More info**, then **Run anyway**: the file has no paid signature. Mac: hold the Control key, click the file and choose **Open**. If it is still refused, open **System Settings**, then **Privacy & Security**, and choose **Open Anyway**.
✓ The last page says that Gorilla.Web is installed.

**Step 3:** Debian and Ubuntu: open a terminal in the Downloads folder and run this command.
```
sudo apt install ./gorilla-web_0.1.7_amd64.deb
```
✓ The last line says that `gorilla-web` is being set up.

**Step 4:** Open Gorilla.Web from the Desktop or the menu, type `example.com` and press Enter. To keep the icon on the Windows taskbar, right-click the icon > Pin to taskbar.
✓ You see the words Example Domain.

**Step 5:** If you like the terminal, open a new one and search.
```
gorilla-web search "weather in London now"
```
✓ You see the temperature in London.

**To go back:** Windows: Settings, then Apps, then Gorilla.Web, then Uninstall. Debian and Ubuntu: `sudo apt remove gorilla-web`. Mac: run `gorilla-web-uninstall` in a terminal.

### If something goes wrong

**A page is empty or looks incomplete**
Some websites do not work without a full browser. Your computer is fine.
What to do: Right-click the link and open it in your usual browser.
Status: known

**The terminal does not know `gorilla-web`**
A terminal that was already open does not see a new program.
What to do: Open a new terminal.
Status: known

**The window does not open and names `gorilla-web open`**
The graphics of the computer are older than OpenGL 2.0.
What to do: Run `gorilla-web open` in a terminal: the same pages, without a window.
Status: known

**Arabic or Hebrew looks wrong in the window**
The window cannot join and order those letters yet.
What to do: Run `gorilla-web open` in a terminal.
Status: known

### Common questions

**Q: Does it cost anything?**
A: No. There is no account and no key.

**Q: Will it run on my old laptop?**
A: It needs a 64-bit processor and one of the systems above. It does not run on Windows 7 or 8.

**Q: Does it run on a Mac with an Apple chip?**
A: We have not tested it there. The program is built for Intel processors.

**Q: Why is Google not asked?**
A: Google does not answer programs like this one. Other search engines are asked.

**Q: I use Gorilla OpenCode. Do I need this?**
A: Gorilla OpenCode already carries the command inside. Install this one for the window, or to use the command by itself.

### Bottom line

Gorilla.Web is a light way to read and search the web. Use it for text, and keep your usual browser for videos, sign-ins and everything else.

### Claim sources

| Claim | Basis | Evidence |
|-------|-------|----------|
| The installers were installed, used and removed on clean machines | 📄 stated in input | .github/workflows/release-candidate.yml |
| A picture is downloaded only on a click | 📄 stated in input | crates/web-window/src/main.rs, the help text |


---
**How to verify this document:**
`📄 stated in input` — the model's phrasing of something your source text said.
Find the matching line in the original to verify.
`🤖 model inference` — the model's own judgment or synthesis. Treat as opinion,
not measurement. Re-run on the same input and check whether specific numbers
stay consistent between runs.

*Auto-generated plain-language release notes.*

---

# For developers: how it works, and how to check it

Written for someone who will audit, fork or change the code. It covers the same release as the plain-language part above; neither is a summary of the other.

<!-- developer track: in full, on this page -->

### Summary

Changes only the window and two small places in `web-net` and `web-core`. The commands, the JSONL protocol and the engine are the same as in 0.1.6. `gorilla-web-window --settings` starts with the settings page open.

### Known alternatives considered

The persistence feature of `eframe` was not used: it adds crates and also stores window state. The settings are a `name=value` text file of six lines, read up to 4 KiB, written beside and renamed. The file is not in the cache folder, because systems and people empty that one.

### Architecture impact

None in the engine. `web-net` is still the only crate that connects. Page scripts still run in a separate process: AppContainer and a job object on Windows, seccomp on Linux, `sandbox_init` on macOS; if the process cannot be restricted, no script runs.

### Toolchain

```
Rust stable and a C compiler (QuickJS NG is C). `cargo build --release --locked`. Windows links the C runtime statically; the `.deb` is built on Ubuntu 22.04 (glibc 2.35); macOS uses deployment target 10.13.
```

### Resource deltas

Measured on one Windows 11 laptop, installed 0.1.6 against this version, the Wikipedia article "Gorilla" open: idle processor use of one core 3.1% before, 0% after (median of nine one-second samples, twice). Working set of the window: 101 MB at start, about 110 to 126 MB with that page. `gorilla-web fetch` of the same page peaks at 23 MB.

### Code changes

| File | Change | Old Behavior | New Behavior |
|------|--------|--------------|--------------|
| ``crates/web-window/src/settings.rs`` | added | Nothing was kept. | Settings file: parse, save, apply. A wrong line leaves that one choice at its default. |
| ``crates/web-window/src/main.rs`` | modified | Cookie buttons in the bar; Back disabled while loading. | Settings page, Home (Alt+Home), Back leaves settings or stops a load, buttons under a failed page. The caret does not blink. |
| ``crates/web-core/src/lib.rs`` | modified | Only the cache folder. | `settings_file()`: `%LOCALAPPDATA%\\Gorilla.Web`, `~/Library/Application Support/gorilla-web`, `$XDG_CONFIG_HOME/gorilla-web`, or `gorilla-web-data` beside the program. |
| ``crates/web-net/src/lib.rs`` | modified | One user agent. | `PHONE_USER_AGENT`, sent only when chosen. |

### Subsystem changes

**NETWORK:** Only `http` and `https`. Private and loopback addresses are refused in the address, in every DNS answer and after every redirect. `rustls` with the Mozilla roots compiled in. HTTP/3 with `--http3`.

**SEARCH:** Engines are asked at the same time, with no account, key or service in between. A CAPTCHA is reported, never bypassed. `robots.txt` is not read: each request is one that a person or program asked for.

**TOKEN LIMIT:** The whole answer stays under `--max-tokens`, counted with an estimate (`estimate-v1`) that runs high. `more CURSOR` returns the rest without a download.

**CACHE:** SQLite with an FTS5 index, at most 2,000 entries and 512 MiB. `--offline` and `--provider local` use no network.

### Test coverage

- **Added:** Settings survive a restart; a damaged file starts with defaults; an unusable user agent is never sent; a failed page keeps its exits after Home and Back; Back stops a page that never arrives; Ctrl and + is remembered.
- **Removed:** None.
- **Notes:** Not tested: a start on macOS 10.13 itself (GitHub has no such machine; the build checks only the minimum version written in the program), Macs with an Apple chip, and a computer without OpenGL 2.0.

### Security posture

No telemetry, update check or remote configuration. The installers are unsigned: compare the SHA-256 values in the table on this page. The settings file holds no addresses, searches or history. The default user agent is a desktop Firefox string; `--user-agent` or the window's settings replace it.

### Deployment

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

### Known issues

**[medium]** `JS_REQUIRED` or `UNSUPPORTED_API` (deferred to next version)
- Cause: The document model for page scripts is partial: no layout, canvas, WebSocket or custom element upgrades
- Remedy: Open the page in a full browser

**[low]** A company website fails with a certificate error (deferred to next version)
- Cause: Only the compiled-in Mozilla roots are trusted, not a root added to the operating system
- Remedy: None in this version

### Claim sources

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
