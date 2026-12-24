# Gorilla.Web 0.1.7 — your own settings, and a way on from every page

**Date:** 2026-12-24
**Previous version:** 0.1.6

---

## Why this release exists

Gorilla.Web shows the text of web pages. Think of a newspaper with the adverts cut out: the same article, with nothing around it.

The first version had no settings page. When a page needed a full browser, the window said so and left you there. This version repairs both.

## What you will notice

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