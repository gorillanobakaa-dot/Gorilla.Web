# Gorilla.Web: a small web reader for people and language models

It searches and reads the web as plain text, in a small window or a terminal, on Windows, Linux and Mac, including old laptops.

## What this is

Gorilla.Web is a small program that searches and reads the web as plain text. This is its first public release, 0.1.6, with an installer for Windows, for Debian and Ubuntu, and for Intel Macs.

- **A window for people.** Type an address or some words, press Enter, and read. There are no ads, pop-ups or moving pictures on the page.
- **A command for the terminal.** `gorilla-web search "how to boil eggs"` prints short, clean results.
- **A web reader for AI programs.** An answer stays inside a size limit that you choose, so a page costs less to read.
- **No telemetry.** The program sends no usage reports and does not check for updates.

![A search in the Gorilla.Web window: nine results, each with its site and one or two lines of text](https://raw.githubusercontent.com/gorillanobakaa-dot/Gorilla.Web/v0.1.6/docs/img/v0.1.6/search.png)

![A Wikipedia article in the Gorilla.Web window, shown as text with blue links](https://raw.githubusercontent.com/gorillanobakaa-dot/Gorilla.Web/v0.1.6/docs/img/v0.1.6/page.png)

## Should you download it

Yes, if you want to read articles, documentation or search results without the clutter. It does not replace your usual browser: there are no videos, no sign-ins and no page layout. Keep your browser for those.

## Why this matters

A modern web page can download megabytes to show a few paragraphs. On an old laptop, or with an internet connection paid by the megabyte, that is slow and costs money. Gorilla.Web downloads the page itself, shows its text, and gets a picture only when you ask for it.

---
# In plain language: everything in this release

This is the complete explanation, not a summary of one. Nothing below is behind a link.

<!-- plain-language track: in full, on this page -->

### Why this release exists

Gorilla.Web shows the text of web pages. Think of a newspaper with the adverts cut out: the same article, with nothing around it.

You get two programs in one installer. **Gorilla.Web** is the window, with an icon on your Desktop. **gorilla-web** is the command, for a terminal and for AI programs.

This is the first version with an installer. Until now you had to build the program yourself.

### What you will notice

**Install**
- Before: You needed programming tools to build it from its source code.
- After:  You download one file and open it. The programs, an icon in the menus and an uninstaller are put in place.
- Affects: Everyone on Windows, Debian, Ubuntu or an Intel Mac

**Read a page**
- Before: A modern page can download megabytes to show a few paragraphs.
- After:  Type an address and press Enter. You see the text and its links. A picture is downloaded only when you click its button.
- Affects: Everyone, most of all people who pay for internet by the megabyte

**Search**
- Before: A search page is full of adverts and suggestions.
- After:  Type some words and press Enter. Several search engines are asked at the same time, and you get one short list.
- Affects: Everyone

**Let an AI read the web**
- Before: An AI that reads a whole page pays for its menus and adverts too.
- After:  The answer has a size limit that you choose, and the menus are left out.
- Affects: Everyone who pays for AI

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
sudo apt install ./gorilla-web_0.1.6_amd64.deb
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

First tagged release of the Cargo workspace. The engine is what 0.1.5 had on `main`. New: a Windows setup program, a `.deb`, a macOS `.pkg`, icons in both programs, and a workflow that builds, installs, runs and removes each installer on its own system. Two programs: `gorilla-web` (commands, terminal view, JSONL agent protocol) and `gorilla-web-window` (`eframe` with the `glow` renderer, OpenGL 2.0).

### Known alternatives considered

A crate for the Windows icon was not added: a build script of about 50 lines writes the `.res` file that the MSVC linker takes. Loose program files are not published: every file on the page was installed and removed on a clean machine first. A signature made with a key kept on GitHub was rejected, because it proves only that GitHub built the file.

### Architecture impact

None in the engine. `web-net` is still the only crate that connects. Page scripts still run in a separate process: AppContainer and a job object on Windows, seccomp on Linux, `sandbox_init` on macOS; if the process cannot be restricted, no script runs.

### Toolchain

```
Rust stable and a C compiler (QuickJS NG is C). `cargo build --release --locked`. Windows links the C runtime statically; the `.deb` is built on Ubuntu 22.04 (glibc 2.35); macOS uses deployment target 10.13.
```

### Resource deltas

N/A (first release)

### Code changes

| File | Change | Old Behavior | New Behavior |
|------|--------|--------------|--------------|
| ``packaging/exe_icon.rs`` | added | No icon in the programs. | Build script of both programs; writes a `.res` from the `.ico`. No new crate. |
| ``packaging/windows/gorilla-web.iss`` | added | No installer. | Inno Setup, per user: Start menu, Desktop, PATH, uninstaller. |
| ``packaging/linux/build-deb.sh`` | added | No package. | `.deb` with menu entry and icons. |
| ``packaging/macos/build-pkg.sh`` | added | No package. | `.pkg` with an app bundle and an uninstaller; refuses a program that needs a macOS above 10.13. |
| ``packaging/no-shadow.sh`` | added | An older copy earlier on PATH kept starting. | Older copies are renamed to `NAME.replaced-by-VERSION`. Nothing is deleted. |
| ``crates/web-window/src/main.rs`` | modified | The default icon of the window library. | Own window icon and application id `org.gorilla.Web`. |
| ``.github/workflows/release-candidate.yml`` | added | Programs were built, never installed. | Builds, installs, checks and removes each installer. |

### Subsystem changes

**NETWORK:** Only `http` and `https`. Private and loopback addresses are refused in the address, in every DNS answer and after every redirect. `rustls` with the Mozilla roots compiled in. HTTP/3 with `--http3`.

**SEARCH:** Engines are asked at the same time, with no account, key or service in between. A CAPTCHA is reported, never bypassed. `robots.txt` is not read: each request is one that a person or program asked for.

**TOKEN LIMIT:** The whole answer stays under `--max-tokens`, counted with an estimate (`estimate-v1`) that runs high. `more CURSOR` returns the rest without a download.

**CACHE:** SQLite with an FTS5 index, at most 2,000 entries and 512 MiB. `--offline` and `--provider local` use no network.

### Test coverage

- **Added:** `release-candidate.yml`: the installed program reads a page; menu entry, icons, PATH and a planted older copy are checked; the uninstall must leave nothing.
- **Removed:** None.
- **Notes:** Not tested: a start on macOS 10.13 itself (GitHub has no such machine; the build checks only the minimum version written in the program), Macs with an Apple chip, and a computer without OpenGL 2.0.

### Security posture

No telemetry, update check or remote configuration. The installers are unsigned: compare the SHA-256 values in the table on this page. The default user agent is a desktop Firefox string; `--user-agent` replaces it.

### Deployment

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
