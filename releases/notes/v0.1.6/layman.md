# Gorilla.Web 0.1.6 — read and search the web without the clutter

**Date:** 2026-12-24
**Previous version:** none

---

## Why this release exists

Gorilla.Web shows the text of web pages. Think of a newspaper with the adverts cut out: the same article, with nothing around it.

You get two programs in one installer. **Gorilla.Web** is the window, with an icon on your Desktop. **gorilla-web** is the command, for a terminal and for AI programs.

This is the first version with an installer. Until now you had to build the program yourself.

## What you will notice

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

## Deliberately not done

- **Videos, sign-ins and page layout** — Those need a full browser. Keep yours for them.
- **Automatic updates** — The program would have to call home to look for them. It does not. You look at the release page when you want to.
- **Getting around a page that asks if you are a robot** — The site has said no. Gorilla.Web tells you so and stops.

## Privacy and security

The program sends no usage reports and does not look for updates. The search engines that are asked see your words and the internet address of your computer; a website sees that you opened it. Copies of the last pages and searches stay on your computer, with your search words as plain text, so that a page opens again without a second download. `gorilla-web cache clear` erases them. Cookies are off until you turn them on. Page scripts run in a closed-off process that cannot read your files or start programs. That lowers the risk, but it is not a guarantee.

## How to install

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

## If something goes wrong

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

## Common questions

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

## Bottom line

Gorilla.Web is a light way to read and search the web. Use it for text, and keep your usual browser for videos, sign-ins and everything else.

## Claim sources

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