//! What the views for people share, in a terminal or in a window: what an action does, what a page
//! is, and the safe handling of names and addresses that come from pages.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use web_core::{Block, Document, Form, ImageInfo, Kind, Options};
use web_policy::{Failure, Status};

/// Both languages of one message.
pub type Words = (&'static str, &'static str);

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Fetch(String),
    Search(String),
    Download(String),
    ViewImage {
        url: String,
        alt: String,
    },
    SubmitForm {
        action: String,
        method: String,
        fields: Vec<(String, String)>,
    },
    Find(String),
    /// The page or search that is shown, in the person's own browser.
    Outside,
    Help,
    Quit,
    /// Nothing to do, and why.
    Tell(String),
}

/// Page text can hold codes that a terminal obeys, or that reverse what is read. They are dropped.
pub fn clean(text: &str) -> String {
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

#[derive(Debug, Clone)]
pub struct Page {
    pub title: String,
    pub address: String,
    pub blocks: Vec<Block>,
    /// Addresses by link number, from 1.
    pub links: Vec<String>,
    /// Extracted HTML forms on the page.
    pub forms: Vec<Form>,
    /// Extracted HTML images on the page.
    pub images: Vec<ImageInfo>,
    /// The first line shown.
    pub top: usize,
    /// What loads this page once more.
    pub again: Option<Action>,
}

pub fn block(kind: Kind, text: impl Into<String>) -> Block {
    Block { kind, text: text.into(), lang: String::new() }
}

/// A document of the engine. The list of addresses at the end of a page is kept out of the text.
pub fn page(document: Document, again: Action) -> Page {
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
    Page { title: document.title, address: document.url, blocks, links, forms: document.forms, images: document.images, top: 0, again: Some(again) }
}

pub fn looks_like_address(text: &str) -> bool {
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

/// A file name from an address: only plain characters, and no name Windows keeps for a device.
pub fn file_name(address: &str) -> String {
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
pub fn free_path(folder: &Path, name: &str) -> PathBuf {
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
pub fn outside_address(page: &Page) -> Option<String> {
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
pub fn open_outside(address: &str) -> io::Result<()> {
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

pub enum Done {
    Page(Box<Page>),
    Saved(String),
    Image {
        url: String,
        alt: String,
        bytes: Vec<u8>,
        content_type: String,
    },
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
        Action::SubmitForm { action: target, method, fields } => {
            runtime.block_on(web_core::submit_form(target, method, fields, options))?
        }
        Action::Download(address) => {
            let path = free_path(&downloads(), &file_name(address));
            let done = runtime.block_on(web_core::download(address, &path, options))?;
            return Ok(Done::Saved(format!("{} ({} bytes)", path.display(), done.bytes)));
        }
        Action::ViewImage { url, alt } => {
            let (bytes, content_type) = runtime.block_on(web_core::fetch_image(url, options))?;
            return Ok(Done::Image { url: url.clone(), alt: alt.clone(), bytes, content_type });
        }
        _ => return Err(Failure::new(Status::InvalidRequest, "nothing to load")),
    };
    Ok(Done::Page(Box::new(page(document, action))))
}

/// A failure in plain words; the engine's own words follow it.
pub fn explain(status: Status) -> Words {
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

pub fn romanian() -> bool {
    std::env::var("GORILLA_WEB_LANG").is_ok_and(|l| l.to_lowercase().starts_with("ro"))
}

/// Does an action on a thread of its own, so that the view stays usable. `wake` is called when the
/// answer is there to take.
pub fn start(
    action: Action,
    provider: &str,
    limit: usize,
    options: &Options,
    wake: impl FnOnce() + Send + 'static,
) -> io::Result<Receiver<Result<Done, Failure>>> {
    let (send, receive) = channel();
    let (provider, options) = (provider.to_string(), options.clone());
    // The same stack size as the main program: reading deeply nested pages may need it.
    std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
        let _ = send.send(work(action, &provider, limit, &options));
        wake();
    })?;
    Ok(receive)
}

/// The page that says why an action did not work.
pub fn failure_page(failure: &Failure, action: Option<Action>, romanian: bool) -> Page {
    let say = |words: Words| if romanian { words.0 } else { words.1 };
    let detail: String = failure.detail.chars().take(600).collect();
    let blocks = vec![
        block(Kind::Text, say(explain(failure.status))),
        block(Kind::Quote, format!("{} {detail}", failure.status.code())),
    ];
    let address = match &action {
        Some(Action::Fetch(a) | Action::Download(a)) => a.clone(),
        _ => String::new(),
    };
    let title = say(("Nu s-a deschis", "Not opened")).to_string();
    Page { title, address, blocks, links: Vec::new(), forms: Vec::new(), images: Vec::new(), top: 0, again: action }
}
