//! Runs a page's scripts: `web-js` executes them in a restricted process, this module fetches what they ask for through the
//! same network policy as everything else, within fixed counts, sizes and times.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use url::Url;
use web_js::sandbox::Sandboxed as Session;
use web_js::{Limits, Script};
use web_net::{Client, Page};
use web_policy::Failure;

use crate::Options;

const MAX_REQUESTS: usize = 150;
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// No new request is started after this long.
const WALL: Duration = Duration::from_secs(20);
const MAX_NAVIGATIONS: usize = 2;
/// Times a page is run again after loading modules it asked for while running.
const MAX_RERUNS: usize = 8;

pub struct Rendered {
    pub page: Page,
    /// The document after the scripts; the HTML as sent if the engine could not start.
    pub html: String,
    pub notes: Vec<String>,
    /// Something the page needed is missing or failed.
    pub unsupported: bool,
}

struct Net<'a> {
    main: &'a Client,
    /// For other hosts than the page's: private addresses stay refused even with --allow-private.
    strict: Client,
    page: Url,
    third_party: bool,
    requests: usize,
    bytes: usize,
    started: Instant,
    blocked: BTreeSet<String>,
    failed: usize,
    limited: bool,
    /// Answers kept so that running the page again asks nothing twice.
    seen: HashMap<String, Result<Page, String>>,
    /// Module sources by address.
    modules: HashMap<String, String>,
}

/// The part of a host name that one owner registers; a guess without the public suffix list.
fn site(host: &str) -> &str {
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return host;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let second_level = labels.len() > 2
        && labels[labels.len() - 1].len() == 2
        && ["co", "com", "org", "net", "gov", "edu", "ac"].contains(&labels[labels.len() - 2]);
    let keep = if second_level { 3 } else { 2 };
    if labels.len() <= keep {
        return host;
    }
    let start: usize = labels[..labels.len() - keep].iter().map(|l| l.len() + 1).sum();
    &host[start..]
}

impl Net<'_> {
    /// The client for an address, or why the address is not asked.
    fn admit(&mut self, address: &str) -> Result<(Url, Client), String> {
        let url = Url::parse(address).map_err(|_| "not a URL".to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("{} addresses are not loaded", url.scheme()));
        }
        if self.page.scheme() == "https" && url.scheme() == "http" {
            return Err("insecure address on a secure page".into());
        }
        let host = url.host_str().unwrap_or("");
        let own = self.page.host_str().unwrap_or("");
        if !self.third_party && site(host) != site(own) {
            self.blocked.insert(host.to_string());
            return Err("third-party host blocked".into());
        }
        if self.requests >= MAX_REQUESTS || self.bytes >= MAX_BYTES || self.started.elapsed() >= WALL {
            self.limited = true;
            return Err("the page's request limit is used up".into());
        }
        self.requests += 1;
        let client = if host == own { self.main.clone() } else { self.strict.clone() };
        Ok((url, client))
    }

    fn account(&mut self, result: Result<Page, Failure>) -> Result<Page, String> {
        match result {
            Ok(page) => {
                self.bytes += page.body.len();
                if page.status >= 400 {
                    self.failed += 1;
                }
                Ok(page)
            }
            Err(failure) => {
                self.failed += 1;
                Err(format!("{} {}", failure.status.code(), failure.detail))
            }
        }
    }

    async fn get(&mut self, address: &str) -> Result<Page, String> {
        if let Some(answer) = self.seen.get(address) {
            return answer.clone();
        }
        let answer = match self.admit(address) {
            Ok((url, client)) => {
                let result = client.get(&url).await;
                self.account(result)
            }
            Err(why) => Err(why),
        };
        self.seen.insert(address.to_string(), answer.clone());
        answer
    }
}

fn text_of(answer: &Result<Page, String>) -> Result<String, String> {
    match answer {
        Ok(page) if (200..300).contains(&page.status) => Ok(page.body.clone()),
        Ok(page) => Err(format!("HTTP {}", page.status)),
        Err(why) => Err(why.clone()),
    }
}

/// Loads addresses side by side; each answer is the text or why there is none.
async fn load(net: &mut Net<'_>, addresses: Vec<String>) -> HashMap<String, Result<String, String>> {
    let mut tasks = tokio::task::JoinSet::new();
    let mut asked = BTreeSet::new();
    for address in &addresses {
        if net.seen.contains_key(address) || !asked.insert(address.clone()) {
            continue;
        }
        match net.admit(address) {
            Ok((url, client)) => {
                let address = address.clone();
                tasks.spawn(async move { (address, client.get(&url).await) });
            }
            Err(why) => {
                net.seen.insert(address.clone(), Err(why));
            }
        }
    }
    while let Some(joined) = tasks.join_next().await {
        let Ok((address, result)) = joined else { continue };
        let answer = net.account(result);
        net.seen.insert(address, answer);
    }
    addresses
        .into_iter()
        .map(|a| {
            let text = net.seen.get(&a).map(text_of).unwrap_or_else(|| Err("not loaded".into()));
            (a, text)
        })
        .collect()
}

fn named(base: &str, source: &str) -> Vec<String> {
    web_js::imports(source).iter().filter_map(|name| web_js::resolve(base, name)).collect()
}

/// Loads these modules and everything they import statically.
async fn modules(net: &mut Net<'_>, session: &mut Session, mut wanted: Vec<String>) -> usize {
    let mut added = 0;
    while !wanted.is_empty() {
        wanted.retain(|address| !session.has_module(address));
        let mut next = Vec::new();
        // A literal that only looks like an import may fail here; that is harmless.
        for (address, result) in load(net, wanted).await {
            let Ok(code) = result else { continue };
            next.extend(named(&address, &code));
            session.provide_module(&address, code.clone());
            net.modules.insert(address, code);
            added += 1;
        }
        wanted = next;
    }
    added
}

async fn execute(net: &mut Net<'_>, session: &mut Session, script: &Script, ready: Option<&HashMap<String, Result<String, String>>>) -> bool {
    if script.nomodule {
        return false;
    }
    let source = match &script.src {
        None => script.code.clone(),
        Some(address) => {
            let loaded = match ready.and_then(|m| m.get(address)) {
                Some(result) => result.clone(),
                None => text_of(&net.get(address).await),
            };
            match loaded {
                Ok(code) => code,
                Err(why) => {
                    if why != "third-party host blocked" {
                        session.note(&format!("script not loaded: {why}"));
                    }
                    return false;
                }
            }
        }
    };
    if script.module {
        let base = script.src.clone().unwrap_or_else(|| net.page.to_string());
        if script.src.is_some() {
            session.provide_module(&base, source.clone());
        }
        let wanted = named(&base, &source);
        modules(net, session, wanted).await;
    }
    session.run(script, Some(&source));
    true
}

/// One page: its scripts, then what they ask for, until nothing is left or a limit is reached.
/// Returns the count of scripts run, and the address a script navigated to.
async fn drive(net: &mut Net<'_>, session: &mut Session) -> (usize, Option<String>) {
    let mut ran = 0;
    let initial = session.initial_scripts();
    let named = initial.iter().filter(|s| !s.nomodule).filter_map(|s| s.src.clone()).collect();
    let ready = load(net, named).await;
    for later in [false, true] {
        for script in initial.iter().filter(|s| s.later == later) {
            ran += usize::from(execute(net, session, script, Some(&ready)).await);
        }
    }
    session.ready();
    session.loaded();
    for _round in 0..200 {
        if let Some(target) = session.navigation() {
            return (ran, Some(target));
        }
        let added = session.added_scripts();
        let requests = session.requests();
        if added.is_empty() && requests.is_empty() {
            if session.timers(20) == 0 {
                break;
            }
            continue;
        }
        for script in &added {
            ran += usize::from(execute(net, session, script, None).await);
        }
        for request in requests {
            let answer = net.get(&request.url).await.map(|p| (p.status, p.content_type, p.final_url.to_string(), p.body));
            session.reply(request.id, answer);
        }
    }
    (ran, session.navigation())
}

fn some(list: &[String], most: usize) -> String {
    let mut out = list.iter().take(most).cloned().collect::<Vec<_>>().join(", ");
    if list.len() > most {
        out.push_str(&format!(" and {} more", list.len() - most));
    }
    out
}

pub async fn render(client: &Client, first: Page, options: &Options) -> Result<Rendered, Failure> {
    let strict = crate::client(&Options { allow_private: false, ..options.clone() })?;
    let mut net = Net {
        main: client,
        strict,
        page: first.final_url.clone(),
        third_party: options.third_party,
        requests: 0,
        bytes: 0,
        started: Instant::now(),
        blocked: BTreeSet::new(),
        failed: 0,
        limited: false,
        seen: HashMap::new(),
        modules: HashMap::new(),
    };
    let mut page = first;
    let mut notes = Vec::new();
    let mut ran = 0;
    let (mut hop, mut reruns) = (0, 0);
    loop {
        net.page = page.final_url.clone();
        let mut session = match Session::new(&page.body, &page.final_url, &options.user_agent, Limits::default()) {
            Ok(session) => session,
            Err(why) => {
                let html = page.body.clone();
                return Ok(Rendered { page, html, notes: vec![format!("scripts not run: {why}")], unsupported: true });
            }
        };
        for (address, code) in &net.modules {
            session.provide_module(address, code.clone());
        }
        let (count, target) = drive(&mut net, &mut session).await;
        ran = count;
        let missing = session.missing();
        if reruns < MAX_RERUNS && modules(&mut net, &mut session, missing).await > 0 {
            reruns += 1;
            continue;
        }
        if let Some(target) = target {
            if crate::BOT_CHECK.iter().any(|m| target.contains(m)) {
                return Err(Failure::new(web_policy::Status::CaptchaRequired, "a script tried to pass a bot check; not followed"));
            }
            if hop < MAX_NAVIGATIONS {
                let next = net.get(&target).await.ok().filter(|p| p.status < 400 && crate::is_html(p));
                if let Some(next) = next {
                    let text = web_extract::extract(&next.body, &next.final_url, false);
                    if let Err(f) = crate::check_content(&next.body, &text.blocks) {
                        if f.status == web_policy::Status::CaptchaRequired {
                            return Err(f);
                        }
                    }
                    notes.push(format!("a script moved to {}", next.final_url));
                    page = next;
                    hop += 1;
                    reruns = 0;
                    net.modules.clear();
                    continue;
                }
            }
            notes.push(format!("a script asked to move to {target}; not followed"));
        }

        let html = session.html().unwrap_or_else(|_| page.body.clone());
        let report = session.report();
        let failed = if net.failed > 0 { format!(", {} failed", net.failed) } else { String::new() };
        notes.insert(0, format!("JavaScript ran: {ran} scripts, {} requests{failed}", net.requests));
        if !net.blocked.is_empty() {
            let hosts: Vec<String> = net.blocked.iter().cloned().collect();
            notes.push(format!("third-party hosts blocked: {} (--third-party allows them)", some(&hosts, 5)));
        }
        if !report.unsupported.is_empty() {
            notes.push(format!("unsupported: {}", some(&report.unsupported, 6)));
        }
        if !report.errors.is_empty() {
            notes.push(format!("script errors: {}", some(&report.errors, 3)));
        }
        if net.limited {
            notes.push("stopped at the request, size or time limit".into());
        }
        let unsupported = !report.unsupported.is_empty() || !report.errors.is_empty();
        return Ok(Rendered { page, html, notes, unsupported });
    }
}

#[cfg(test)]
mod tests {
    use super::site;

    #[test]
    fn sites_are_compared_by_registered_name() {
        assert_eq!(site("static.example.com"), "example.com");
        assert_eq!(site("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(site("localhost"), "localhost");
        assert_eq!(site("192.168.1.2"), "192.168.1.2");
    }
}
