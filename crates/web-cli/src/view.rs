//! The terminal view, for people: one line to type in (an address, words to search, or the number
//! of a link) and the page above it. It uses the same engine as the commands.

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor};
use crossterm::terminal::{self, ClearType};
use crossterm::{cursor, execute, queue};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use web_core::{Block, Document, Kind, Options};
use web_policy::{Failure, Status};

/// Text wider than this is hard to read, also on a wide screen.
const WIDEST: usize = 100;

pub fn possible() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Both languages of one message.
type Words = (&'static str, &'static str);

const HELP: &[Words] = &[
    ("# Gorilla.Web", "# Gorilla.Web"),
    ("Scrie jos, apoi apasă Enter:", "Type below, then press Enter:"),
    ("- cuvinte: caută pe web", "- words: search the web"),
    ("- o adresă, de exemplu example.com: deschide pagina", "- an address, such as example.com: open the page"),
    ("- numărul unui link, de exemplu 5: deschide linkul [5]", "- the number of a link, such as 5: open link [5]"),
    ("- d5: salvează linkul [5] ca fișier în Descărcări", "- d5: save link [5] as a file in Downloads"),
    ("- /cuvânt: caută în pagină; / singur merge la următorul", "- /word: find in the page; / alone goes to the next one"),
    ("- ?cuvinte: caută pe web chiar dacă arată ca o adresă", "- ?words: search the web even if it looks like an address"),
    ("- b: deschide pagina sau căutarea în browserul tău obișnuit", "- b: open the page or the search in your usual browser"),
    ("- q: ieșire (sau Ctrl+C)", "- q: leave (or Ctrl+C)"),
    ("# Taste", "# Keys"),
    ("- săgeți sus și jos, Page Up, Page Down, spațiu: derulează", "- arrows up and down, Page Up, Page Down, space: scroll"),
    ("- Backspace sau săgeată stânga: înapoi; săgeată dreapta: înainte", "- Backspace or left arrow: back; right arrow: forward"),
    ("- Esc: șterge ce ai scris sau oprește încărcarea", "- Esc: clear the line or stop loading"),
    ("- F5: încarcă din nou; F1: acest ajutor", "- F5: load again; F1: this help"),
    (
        "Pagina apare ca text, fără imagini. Motoarele de căutare întrebate văd cuvintele tale și adresa calculatorului.",
        "A page is shown as text, without pictures. The search engines asked see your words and this computer's address.",
    ),
];

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Fetch(String),
    Search(String),
    Download(String),
    Find(String),
    /// The page or search that is shown, in the person's own browser.
    Outside,
    Help,
    Quit,
    /// Nothing to do, and why.
    Tell(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Style {
    Heading,
    Text,
    Code,
    Dim,
}

#[derive(Debug, Clone, PartialEq)]
struct Line {
    style: Style,
    text: String,
}

/// Page text can hold codes that a terminal obeys, or that reverse what is read. They are dropped.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str("    "),
            '\n' => out.push('\n'),
            '\u{a0}' => out.push(' '),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The start of `text` that fits `width` columns, and the rest.
fn cut(text: &str, width: usize) -> (&str, &str) {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += c.width().unwrap_or(0);
        // At least one character, so that the caller always gets further.
        if used > width && at > 0 {
            return text.split_at(at);
        }
    }
    (text, "")
}

fn wrap(text: &str, width: usize, style: Style, out: &mut Vec<Line>) {
    let width = width.max(1);
    for line in text.split('\n') {
        let indent = line.len() - line.trim_start_matches(' ').len();
        if style == Style::Code || line.trim().is_empty() {
            let mut rest = line.trim_end();
            loop {
                let (part, after) = cut(rest, width);
                out.push(Line { style, text: part.to_string() });
                if after.is_empty() {
                    break;
                }
                rest = after;
            }
            continue;
        }
        // The next lines of a list item start under its text.
        let body = line.trim();
        let hang = indent + if body.starts_with("- ") { 2 } else { 0 };
        let (first, next) = if hang * 2 < width { (" ".repeat(indent), " ".repeat(hang)) } else { (String::new(), String::new()) };
        let (mut current, mut empty) = (first, true);
        for word in body.split_whitespace() {
            let mut word = word;
            if !empty && current.width() + 1 + word.width() > width {
                out.push(Line { style, text: std::mem::replace(&mut current, next.clone()) });
                empty = true;
            }
            if !empty {
                current.push(' ');
            }
            while current.width() + word.width() > width {
                let (part, after) = cut(word, width.saturating_sub(current.width()).max(1));
                current.push_str(part);
                word = after;
                if word.is_empty() {
                    break;
                }
                out.push(Line { style, text: std::mem::replace(&mut current, next.clone()) });
            }
            current.push_str(word);
            empty = false;
        }
        out.push(Line { style, text: current });
    }
}

fn lay_out(blocks: &[Block], width: usize) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for block in blocks {
        if !out.is_empty() {
            out.push(Line { style: Style::Text, text: String::new() });
        }
        let text = clean(&block.text);
        match block.kind {
            Kind::Heading => wrap(text.trim_start_matches('#').trim(), width, Style::Heading, &mut out),
            Kind::Code => wrap(&text, width, Style::Code, &mut out),
            Kind::Quote => wrap(&text, width, Style::Dim, &mut out),
            // A search result: title, address, description.
            Kind::Link => {
                for (n, line) in text.splitn(3, '\n').enumerate() {
                    wrap(line, width, [Style::Heading, Style::Dim, Style::Text][n], &mut out);
                }
            }
            _ => wrap(&text, width, Style::Text, &mut out),
        }
    }
    out
}

#[derive(Debug, Clone)]
struct Page {
    title: String,
    address: String,
    blocks: Vec<Block>,
    /// Addresses by link number, from 1.
    links: Vec<String>,
    /// The first line shown.
    top: usize,
    again: Option<Action>,
}

fn block(kind: Kind, text: impl Into<String>) -> Block {
    Block { kind, text: text.into(), lang: String::new() }
}

/// A document of the engine. The list of addresses at the end of a page is kept out of the text.
fn page(document: Document, again: Action) -> Page {
    let search = document.url.starts_with("search:");
    let (mut blocks, mut links) = (Vec::new(), Vec::new());
    for b in document.blocks {
        let address = match (search, b.kind) {
            (true, Kind::Link) => b.text.split('\n').nth(1),
            (false, Kind::Link) => b.text.split_once("] ").map(|x| x.1),
            _ => None,
        };
        if let Some(address) = address {
            links.push(address.trim().to_string());
        }
        if search || b.kind != Kind::Link {
            blocks.push(b);
        }
    }
    if !search && !links.is_empty() && blocks.last().is_some_and(|b| b.kind == Kind::Heading && b.text == "## Links") {
        blocks.pop();
    }
    for note in document.notes {
        blocks.push(block(Kind::Quote, note));
    }
    Page { title: document.title, address: document.url, blocks, links, top: 0, again: Some(again) }
}

fn looks_like_address(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    let end = host.rsplit('.').next().unwrap_or_default();
    text.starts_with("http://")
        || text.starts_with("https://")
        || (!text.contains(char::is_whitespace)
            && host.contains('.')
            && !host.starts_with('.')
            && end.len() >= 2
            && end.chars().all(char::is_alphabetic))
}

/// What a typed line asks for.
fn understand(line: &str, links: &[String], say: &dyn Fn(Words) -> &'static str) -> Action {
    let line = line.trim();
    let link = |digits: &str| digits.parse::<usize>().ok().and_then(|n| links.get(n.checked_sub(1)?)).cloned();
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let missing = || Action::Tell(say(("Pagina nu are un link cu numărul acesta.", "The page has no link with that number.")).to_string());
    if line == "q" {
        Action::Quit
    } else if line == "b" {
        Action::Outside
    } else if line.is_empty() || line == "?" {
        Action::Help
    } else if let Some(words) = line.strip_prefix('?') {
        Action::Search(words.trim().to_string())
    } else if let Some(words) = line.strip_prefix('/') {
        Action::Find(words.trim().to_string())
    } else if number(line) {
        link(line).map(Action::Fetch).unwrap_or_else(missing)
    } else if let Some(digits) = line.strip_prefix('d').filter(|d| number(d)) {
        link(digits).map(Action::Download).unwrap_or_else(missing)
    } else if looks_like_address(line) {
        Action::Fetch(if line.contains("://") { line.to_string() } else { format!("https://{line}") })
    } else {
        Action::Search(line.to_string())
    }
}

/// A file name from an address: only plain characters, and no name Windows keeps for a device.
fn file_name(address: &str) -> String {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |p| p.1);
    let last = path.split_once('/').map_or("", |p| p.1).rsplit('/').next().unwrap_or_default().replace("%20", " ");
    let name: String = last.chars().map(|c| if c.is_alphanumeric() || " .-_()".contains(c) { c } else { '_' }).take(100).collect();
    let name = name.trim_matches([' ', '.']).to_string();
    let stem = name.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"));
    if name.is_empty() {
        "download".into()
    } else if numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        format!("_{name}")
    } else {
        name
    }
}

/// A name that is free in `folder`: `a.zip`, then `a (2).zip`.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let (stem, end) = match name.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => (stem, format!(".{end}")),
        _ => (name, String::new()),
    };
    let numbered = (2..1000).map(|n| folder.join(format!("{stem} ({n}){end}")));
    std::iter::once(folder.join(name)).chain(numbered).find(|p| !p.exists()).unwrap_or_else(|| folder.join(name))
}

fn downloads() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    home.map(|h| h.join("Downloads")).filter(|d| d.is_dir()).unwrap_or_else(|| PathBuf::from("."))
}

/// What `b` opens: the page shown, or its search at DuckDuckGo, where a person can answer a captcha.
fn outside_address(page: &Page) -> Option<String> {
    match &page.again {
        Some(Action::Search(words)) => {
            let encoded: String = words
                .bytes()
                .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
                .collect();
            Some(format!("https://duckduckgo.com/?q={encoded}"))
        }
        _ => Some(page.address.clone()).filter(|a| a.starts_with("https://") || a.starts_with("http://")),
    }
}

/// No shell is involved: the address is one argument, and only ever a web address.
fn open_outside(address: &str) -> io::Result<()> {
    let (program, first) = if cfg!(windows) {
        ("rundll32", Some("url.dll,FileProtocolHandler"))
    } else if cfg!(target_os = "macos") {
        ("open", None)
    } else {
        ("xdg-open", None)
    };
    let quiet = std::process::Stdio::null;
    std::process::Command::new(program).args(first).arg(address).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn().map(drop)
}

enum Done {
    Page(Box<Page>),
    Saved(String),
}

/// What the program does for one action, on a thread of its own so that the keys keep working.
fn work(action: Action, provider: &str, limit: usize, options: &Options) -> Result<Done, Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::new(Status::NetworkError, format!("cannot start: {e}")))?;
    let document = match &action {
        Action::Fetch(address) => runtime.block_on(web_core::fetch(address, options))?,
        Action::Search(words) => runtime.block_on(web_core::search(words, provider, limit, options))?,
        Action::Download(address) => {
            let path = free_path(&downloads(), &file_name(address));
            let done = runtime.block_on(web_core::download(address, &path, options))?;
            return Ok(Done::Saved(format!("{} ({} bytes)", path.display(), done.bytes)));
        }
        _ => return Err(Failure::new(Status::InvalidRequest, "nothing to load")),
    };
    Ok(Done::Page(Box::new(page(document, action))))
}

/// A failure in plain words; the engine's own words follow it.
fn explain(status: Status) -> Words {
    match status {
        Status::JsRequired | Status::UnsupportedApi => {
            ("Pagina are nevoie de un browser complet.", "The page needs a full browser.")
        }
        Status::CaptchaRequired => ("Site-ul cere dovada că ești om. Programul nu trece de ea.", "The site asks for proof that you are human. This program does not pass it."),
        Status::RateLimited => ("Site-ul spune că au fost prea multe cereri. Încearcă mai târziu.", "The site says there were too many requests. Try later."),
        Status::AccessDenied | Status::ProviderAuthRequired => ("Site-ul a refuzat cererea.", "The site refused the request."),
        Status::Timeout => ("Site-ul nu a răspuns la timp.", "The site did not answer in time."),
        Status::NetworkError => ("Nu s-a putut face legătura. Verifică adresa și internetul.", "No connection. Check the address and the internet."),
        Status::BlockedByPolicy => ("Adresa este în rețeaua locală sau nu este permisă.", "The address is on the local network or is not allowed."),
        Status::UnsupportedContent => ("Nu este o pagină de text. Cu d și numărul linkului o poți salva.", "This is not a text page. d and the link's number saves it."),
        _ => ("Nu a mers.", "It did not work."),
    }
}

struct View {
    romanian: bool,
    provider: String,
    limit: usize,
    options: Options,
    page: Page,
    back: Vec<Page>,
    forward: Vec<Page>,
    lines: Vec<Line>,
    size: (usize, usize),
    input: String,
    message: String,
    find: String,
    loading: Option<(Receiver<Result<Done, Failure>>, Action)>,
}

impl View {
    fn new(romanian: bool, provider: &str, limit: usize, options: &Options, size: (usize, usize)) -> View {
        let mut view = View {
            romanian,
            provider: provider.to_string(),
            limit,
            options: Options { links: true, person: true, ..options.clone() },
            page: Page { title: String::new(), address: String::new(), blocks: Vec::new(), links: Vec::new(), top: 0, again: None },
            back: Vec::new(),
            forward: Vec::new(),
            lines: Vec::new(),
            size,
            input: String::new(),
            message: String::new(),
            find: String::new(),
            loading: None,
        };
        view.page = view.help();
        view.lay_out();
        view
    }

    fn say(&self, words: Words) -> &'static str {
        if self.romanian { words.0 } else { words.1 }
    }

    fn help(&self) -> Page {
        let blocks = HELP
            .iter()
            .map(|w| {
                let text = self.say(*w);
                block(if text.starts_with('#') { Kind::Heading } else { Kind::Text }, text)
            })
            .fold(Vec::<Block>::new(), |mut all, b| {
                // One list, not a paragraph for each line of it.
                match all.last_mut() {
                    Some(last) if b.text.starts_with("- ") && last.kind == Kind::Text => {
                        last.text.push('\n');
                        last.text.push_str(&b.text);
                    }
                    _ => all.push(b),
                }
                all
            });
        Page { title: "Gorilla.Web".into(), address: String::new(), blocks, links: Vec::new(), top: 0, again: None }
    }

    /// Lines of the page that are on the screen: one is the title, two are below.
    fn height(&self) -> usize {
        self.size.1.saturating_sub(3).max(1)
    }

    fn lay_out(&mut self) {
        self.lines = lay_out(&self.page.blocks, self.size.0.saturating_sub(1).min(WIDEST));
        self.scroll_to(self.page.top);
    }

    fn scroll_to(&mut self, top: usize) {
        self.page.top = top.min(self.lines.len().saturating_sub(self.height()));
    }

    fn resize(&mut self, size: (usize, usize)) {
        // The same part of the page stays in view when the number of lines changes.
        let before = self.lines.len().max(1);
        self.size = size;
        let top = self.page.top;
        self.lay_out();
        let top = top * self.lines.len() / before;
        self.scroll_to(top);
    }

    fn show(&mut self, page: Page) {
        self.back.push(std::mem::replace(&mut self.page, page));
        self.forward.clear();
        self.find.clear();
        self.lay_out();
    }

    fn travel(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        match from.pop() {
            Some(page) => {
                to.push(std::mem::replace(&mut self.page, page));
                self.find.clear();
                self.lay_out();
            }
            None => self.message = self.say(("Nu mai este nicio pagină în direcția aceasta.", "There is no page that way.")).into(),
        }
    }

    fn find_next(&mut self, words: String) {
        // A new word starts at the top of the screen, the same one after the last place.
        let again = words.is_empty() || words == self.find;
        if !words.is_empty() {
            self.find = words;
        }
        let wanted = self.find.to_lowercase();
        if wanted.is_empty() {
            return;
        }
        let start = self.page.top + usize::from(again);
        let order = (start..self.lines.len()).chain(0..start.min(self.lines.len()));
        match order.into_iter().find(|n| self.lines[*n].text.to_lowercase().contains(&wanted)) {
            Some(n) => self.scroll_to(n),
            None => self.message = self.say(("Nu apare în pagină.", "It is not in the page.")).into(),
        }
    }

    /// False when the program should end.
    fn act(&mut self, action: Action) -> bool {
        match action {
            Action::Quit => return false,
            Action::Help => {
                let help = self.help();
                self.show(help);
            }
            Action::Tell(text) => self.message = text,
            Action::Find(words) => self.find_next(words),
            Action::Outside => {
                let opened = outside_address(&self.page).is_some_and(|a| open_outside(&a).is_ok());
                let words = if opened {
                    ("Deschis în browserul tău.", "Opened in your browser.")
                } else {
                    ("Nu este nimic de deschis în alt browser.", "There is nothing to open in another browser.")
                };
                self.message = self.say(words).into();
            }
            action => {
                let (send, receive) = channel();
                let (job, provider, limit, options) = (action.clone(), self.provider.clone(), self.limit, self.options.clone());
                // The same stack size as the main program: page scripts may need it.
                let started = std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
                    let _ = send.send(work(job, &provider, limit, &options));
                });
                match started {
                    Ok(_) => self.loading = Some((receive, action)),
                    Err(e) => self.message = e.to_string(),
                }
            }
        }
        true
    }

    /// Takes the answer of the loading thread, if there is one. True when the screen changed.
    fn arrived(&mut self) -> bool {
        let Some((receive, _)) = &self.loading else { return false };
        let result = match receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(Failure::new(Status::NetworkError, "the loading thread stopped")),
        };
        let action = self.loading.take().map(|l| l.1);
        match result {
            Ok(Done::Page(page)) => self.show(*page),
            Ok(Done::Saved(what)) => self.message = format!("{} {what}", self.say(("Salvat:", "Saved:"))),
            Err(failure) => {
                let mut blocks = vec![block(Kind::Text, self.say(explain(failure.status)))];
                let detail: String = failure.detail.chars().take(600).collect();
                blocks.push(block(Kind::Quote, format!("{} {detail}", failure.status.code())));
                let address = match &action {
                    Some(Action::Fetch(a) | Action::Download(a)) => a.clone(),
                    _ => String::new(),
                };
                let title = self.say(("Nu s-a deschis", "Not opened")).to_string();
                self.show(Page { title, address, blocks, links: Vec::new(), top: 0, again: action });
            }
        }
        true
    }

    /// False when the program should end.
    fn key(&mut self, key: KeyEvent) -> bool {
        self.message.clear();
        let (control, page) = (key.modifiers.contains(KeyModifiers::CONTROL), self.height().saturating_sub(1).max(1));
        let top = self.page.top;
        match key.code {
            // AltGr arrives as Control and Alt together and types letters such as ș.
            KeyCode::Char(c) if control && !key.modifiers.contains(KeyModifiers::ALT) => return !matches!(c, 'c' | 'q'),
            KeyCode::Char(' ') if self.input.is_empty() => self.scroll_to(top + page),
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Backspace if !self.input.is_empty() => {
                self.input.pop();
            }
            KeyCode::Esc if !self.input.is_empty() => self.input.clear(),
            KeyCode::Esc if self.loading.is_some() => {
                // The thread ends by itself, at the latest at the time limit; its answer is dropped.
                self.loading = None;
                self.message = self.say(("Oprit.", "Stopped.")).into();
            }
            KeyCode::Up => self.scroll_to(top.saturating_sub(1)),
            KeyCode::Down => self.scroll_to(top + 1),
            KeyCode::PageUp => self.scroll_to(top.saturating_sub(page)),
            KeyCode::PageDown => self.scroll_to(top + page),
            KeyCode::Home => self.scroll_to(0),
            KeyCode::End => self.scroll_to(usize::MAX),
            _ if self.loading.is_some() => {}
            KeyCode::Backspace | KeyCode::Left => self.travel(true),
            KeyCode::Right => self.travel(false),
            KeyCode::F(1) => return self.act(Action::Help),
            KeyCode::F(5) => {
                if let Some(action) = self.page.again.clone() {
                    return self.act(action);
                }
            }
            KeyCode::Enter if !self.input.trim().is_empty() => {
                let line = std::mem::take(&mut self.input);
                let romanian = self.romanian;
                let action = understand(&line, &self.page.links, &move |w: Words| if romanian { w.0 } else { w.1 });
                return self.act(action);
            }
            _ => {}
        }
        true
    }

    /// The line above the input: what is going on, or where a typed number leads.
    fn status(&self) -> String {
        if let Some((_, action)) = &self.loading {
            let what = match action {
                Action::Fetch(x) | Action::Search(x) | Action::Download(x) => x.as_str(),
                _ => "",
            };
            return format!("{} {what}", self.say(("Se încarcă (Esc oprește):", "Loading (Esc stops):")));
        }
        if !self.message.is_empty() {
            return self.message.clone();
        }
        let digits = self.input.trim().trim_start_matches('d');
        if let Some(address) = digits.parse::<usize>().ok().and_then(|n| self.page.links.get(n.checked_sub(1)?)) {
            return format!("[{digits}] {address}");
        }
        let last = (self.page.top + self.height()).min(self.lines.len());
        let percent = if self.lines.is_empty() { 100 } else { last * 100 / self.lines.len() };
        format!("{percent}%  {}", self.say(("Enter deschide · Backspace înapoi · F1 ajutor · q ieșire", "Enter opens · Backspace back · F1 help · q leave")))
    }

    fn draw(&self, out: &mut impl Write) -> io::Result<()> {
        // One column is left free: some terminals go to a new line after the last one.
        let width = self.size.0.saturating_sub(1).max(1);
        let one_line = |text: &str| cut(&clean(text).replace('\n', " "), width).0.to_string();
        queue!(out, cursor::Hide, cursor::MoveTo(0, 0))?;
        let title = if self.page.address.is_empty() || self.page.address.starts_with("search:") {
            self.page.title.clone()
        } else {
            // The address first: a page chooses its own title.
            format!("{}  {}", self.page.address, self.page.title)
        };
        queue!(out, SetAttribute(Attribute::Reverse), Print(one_line(&title)), SetAttribute(Attribute::Reset))?;
        queue!(out, terminal::Clear(ClearType::UntilNewLine))?;
        for row in 0..self.height() {
            queue!(out, cursor::MoveTo(0, (row + 1) as u16))?;
            if let Some(line) = self.lines.get(self.page.top + row) {
                draw_line(out, line, &self.find)?;
            }
            queue!(out, ResetColor, SetAttribute(Attribute::Reset), terminal::Clear(ClearType::UntilNewLine))?;
        }
        let bottom = self.size.1.saturating_sub(1) as u16;
        queue!(out, cursor::MoveTo(0, bottom.saturating_sub(1)), SetForegroundColor(Color::DarkGrey), Print(one_line(&self.status())))?;
        queue!(out, ResetColor, terminal::Clear(ClearType::UntilNewLine), cursor::MoveTo(0, bottom))?;
        // The end of a long line is the part being typed.
        let mut typed = clean(&self.input);
        while typed.width() + 3 > width && !typed.is_empty() {
            typed.remove(0);
        }
        queue!(out, Print(format!("> {typed}")), terminal::Clear(ClearType::UntilNewLine), cursor::Show)?;
        out.flush()
    }
}

/// One line, with the numbers of links and the found word marked.
fn draw_line(out: &mut impl Write, line: &Line, find: &str) -> io::Result<()> {
    match line.style {
        Style::Heading => queue!(out, SetAttribute(Attribute::Bold))?,
        Style::Code => queue!(out, SetForegroundColor(Color::Green))?,
        Style::Dim => queue!(out, SetForegroundColor(Color::DarkGrey))?,
        Style::Text => {}
    }
    if !find.is_empty() && line.text.to_lowercase().contains(&find.to_lowercase()) {
        return queue!(out, SetAttribute(Attribute::Underlined), Print(&line.text));
    }
    let mut rest = line.text.as_str();
    while line.style != Style::Code {
        let Some((before, number, after)) = link_mark(rest) else { break };
        queue!(out, Print(before), SetForegroundColor(Color::Cyan), Print(number), ResetColor)?;
        if line.style == Style::Dim {
            queue!(out, SetForegroundColor(Color::DarkGrey))?;
        }
        rest = after;
    }
    queue!(out, Print(rest))
}

/// The first `[12]` in a text, with what is before and after it.
fn link_mark(text: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    while let Some(open) = text[from..].find('[').map(|at| at + from) {
        let digits = text[open + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let close = open + 1 + digits;
        if digits > 0 && text[close..].starts_with(']') {
            return Some((&text[..open], &text[open..=close], &text[close + 1..]));
        }
        from = open + 1;
    }
    None
}

/// Gives the terminal back as it was, also after an error or a panic.
struct Screen;

impl Screen {
    fn open() -> io::Result<Screen> {
        terminal::enable_raw_mode()?;
        let screen = Screen;
        execute!(io::stdout(), terminal::EnterAlternateScreen)?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), ResetColor, SetAttribute(Attribute::Reset), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn romanian() -> bool {
    std::env::var("GORILLA_WEB_LANG").is_ok_and(|l| l.to_lowercase().starts_with("ro"))
}

/// Runs until the person leaves. `line` is what they would have typed first; it may be empty.
pub fn run(line: &str, provider: &str, limit: usize, options: &Options) -> Result<(), Failure> {
    if !possible() {
        return Err(Failure::new(Status::InvalidRequest, "open needs a terminal; use fetch or search in a script"));
    }
    show(line, provider, limit, options).map_err(|e| Failure::new(Status::UnsupportedContent, format!("the terminal refused: {e}")))
}

fn show(line: &str, provider: &str, limit: usize, options: &Options) -> io::Result<()> {
    let _screen = Screen::open()?;
    let size = || terminal::size().map(|(w, h)| (w as usize, h as usize));
    let mut view = View::new(romanian(), provider, limit, options, size()?);
    if !line.trim().is_empty() {
        let action = understand(line, &[], &|w: Words| w.1);
        if !view.act(action) {
            return Ok(());
        }
    }
    let mut out = io::BufWriter::new(io::stdout());
    let mut changed = true;
    loop {
        if changed {
            view.draw(&mut out)?;
        }
        // Without a page on its way there is nothing to look for, so the program sleeps longer.
        let wait = Duration::from_millis(if view.loading.is_some() { 50 } else { 1000 });
        changed = event::poll(wait)?;
        if changed {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if !view.key(key) {
                        return Ok(());
                    }
                }
                Event::Resize(w, h) => view.resize((w as usize, h as usize)),
                _ => {}
            }
        }
        changed |= view.arrived();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(words: Words) -> &'static str {
        words.1
    }

    fn view() -> View {
        View::new(false, "auto", 5, &Options::default(), (40, 10))
    }

    fn press(view: &mut View, code: KeyCode) -> bool {
        view.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn long_page(name: &str) -> Page {
        let blocks = (0..30).map(|n| block(Kind::Text, format!("{name} line {n}"))).collect();
        Page { title: name.into(), address: format!("https://{name}.example/"), blocks, links: Vec::new(), top: 0, again: None }
    }

    #[test]
    fn a_page_cannot_send_codes_to_the_terminal() {
        assert_eq!(clean("a\x1b]0;title\x07b\u{9b}2Jc\r\td\u{202e}e"), "a]0;titleb2Jc    de");
        let mut v = view();
        v.page = Page { title: "\x1b[2Jtitle".into(), ..long_page("a") };
        v.page.blocks = vec![block(Kind::Code, "x\x1b[31m"), block(Kind::Link, "t\x1b\nu\x1b\ns\x1b")];
        v.message = "\x1b]52;c;AAAA\x07".into();
        v.lay_out();
        let mut out = Vec::new();
        v.draw(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        for bad in ["\x1b[2J", "\x1b[31m", "\x1b]"] {
            assert!(!out.contains(bad), "{bad:?}");
        }
    }

    #[test]
    fn lines_fit_the_width() {
        let text = "- one two three four five https://example.com/a/very/long/address/without/spaces\n  - 日本語のとても長い文章です";
        for width in [1, 2, 7, 20, 100] {
            for style in [Style::Text, Style::Code] {
                let mut out = Vec::new();
                wrap(text, width, style, &mut out);
                // A wide character takes two columns and cannot be cut.
                assert!(out.iter().all(|l| l.text.width() <= width.max(2)), "{width} {out:?}");
                let joined: String = out.iter().flat_map(|l| l.text.chars()).filter(|c| !c.is_whitespace()).collect();
                assert_eq!(joined, text.chars().filter(|c| !c.is_whitespace()).collect::<String>());
            }
        }
        let mut out = Vec::new();
        wrap("- one two three", 10, Style::Text, &mut out);
        assert_eq!(out.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["- one two", "  three"]);
    }

    #[test]
    fn a_typed_line_is_understood() {
        let links = vec!["https://a.example/".to_string(), "https://b.example/f.zip".to_string()];
        let ask = |line: &str| understand(line, &links, &english);
        assert_eq!(ask("2"), Action::Fetch(links[1].clone()));
        assert_eq!(ask("d2"), Action::Download(links[1].clone()));
        assert!(matches!(ask("3"), Action::Tell(_)));
        assert!(matches!(ask("0"), Action::Tell(_)));
        assert_eq!(ask(" example.com/a b"), Action::Search("example.com/a b".into()));
        assert_eq!(ask("example.com/a?b=c.1"), Action::Fetch("https://example.com/a?b=c.1".into()));
        assert_eq!(ask("http://127.0.0.1:80/"), Action::Fetch("http://127.0.0.1:80/".into()));
        assert_eq!(ask("vremea la Cluj"), Action::Search("vremea la Cluj".into()));
        assert_eq!(ask("python 3.12"), Action::Search("python 3.12".into()));
        assert_eq!(ask("3.12"), Action::Search("3.12".into()));
        assert_eq!(ask("?node.js"), Action::Search("node.js".into()));
        assert_eq!(ask("/word"), Action::Find("word".into()));
        assert_eq!(ask("d"), Action::Search("d".into()));
        assert_eq!(ask("q"), Action::Quit);
        assert_eq!(ask("b"), Action::Outside);
    }

    #[test]
    fn links_come_from_pages_and_searches() {
        let document = |url: &str, blocks| Document {
            url: url.into(),
            title: "T".into(),
            retrieved_at: String::new(),
            notes: vec!["n".into()],
            blocks,
            id: None,
        };
        let blocks = vec![block(Kind::Text, "see[1]"), block(Kind::Heading, "## Links"), block(Kind::Link, "[1] https://a.example/")];
        let p = page(document("https://x.example/", blocks), Action::Help);
        assert_eq!(p.links, ["https://a.example/"]);
        assert_eq!(p.blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["see[1]", "n"]);
        let p = page(document("search:x", vec![block(Kind::Link, "1. A [a.example]\nhttps://a.example/\ntext")]), Action::Help);
        assert_eq!((p.links.len(), p.links[0].as_str(), p.blocks.len()), (1, "https://a.example/", 2));
    }

    #[test]
    fn keys_scroll_travel_and_find() {
        let mut v = view();
        v.show(long_page("first"));
        v.show(long_page("second"));
        press(&mut v, KeyCode::Char(' '));
        assert_eq!(v.page.top, v.height() - 1);
        press(&mut v, KeyCode::End);
        assert_eq!(v.page.top, v.lines.len() - v.height());
        press(&mut v, KeyCode::Backspace);
        assert_eq!((v.page.title.as_str(), v.page.top), ("first", 0));
        press(&mut v, KeyCode::Right);
        assert_eq!((v.page.title.as_str(), v.page.top), ("second", v.lines.len() - v.height()));

        for c in "/LINE 1".chars() {
            press(&mut v, KeyCode::Char(c));
        }
        press(&mut v, KeyCode::Home);
        press(&mut v, KeyCode::Enter);
        assert_eq!(v.lines[v.page.top].text, "second line 1");
        press(&mut v, KeyCode::Char('/'));
        press(&mut v, KeyCode::Enter);
        assert_eq!(v.lines[v.page.top].text, "second line 10");

        for c in "ab".chars() {
            press(&mut v, KeyCode::Char(c));
        }
        press(&mut v, KeyCode::Backspace);
        assert_eq!(v.input, "a");
        press(&mut v, KeyCode::Esc);
        assert!(v.input.is_empty());
        press(&mut v, KeyCode::Char('q'));
        assert!(!press(&mut v, KeyCode::Enter));
        assert!(!view().key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        assert!(view().key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL | KeyModifiers::ALT)));
    }

    #[test]
    fn only_web_addresses_go_to_another_browser() {
        let with = |address: &str, again| outside_address(&Page { address: address.into(), again, ..long_page("a") });
        assert_eq!(with("https://a.example/x", None).as_deref(), Some("https://a.example/x"));
        assert_eq!(with("file:///c:/x.exe", None), None);
        assert_eq!(with("", None), None);
        assert_eq!(with("search:naver", Some(Action::Search("a&b ș".into()))).as_deref(), Some("https://duckduckgo.com/?q=a%26b%20%C8%99"));
    }

    #[test]
    fn a_small_screen_does_not_stop_it() {
        let mut v = view();
        v.show(long_page("a"));
        for size in [(1, 1), (0, 0), (3, 2), (300, 100)] {
            v.resize(size);
            v.input = "日本 words".into();
            v.draw(&mut Vec::new()).unwrap();
            press(&mut v, KeyCode::PageDown);
        }
    }

    #[test]
    fn saved_files_get_safe_names() {
        assert_eq!(file_name("https://a.example/x/My%20file.zip?y=1/2"), "My file.zip");
        assert_eq!(file_name("https://a.example/..%2f..%5cevil.exe"), "_2f.._5cevil.exe");
        assert_eq!(file_name("https://a.example/"), "download");
        assert_eq!(file_name("https://a.example"), "download");
        assert_eq!(file_name("https://a.example/nul.txt"), "_nul.txt");
        let folder = std::env::temp_dir().join(format!("gorilla-web-view-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_path(&folder, "a.zip"), folder.join("a.zip"));
        std::fs::write(folder.join("a.zip"), "").unwrap();
        assert_eq!(free_path(&folder, "a.zip"), folder.join("a (2).zip"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
