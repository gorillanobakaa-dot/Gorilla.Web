//! A page's scripts in an embedded QuickJS NG engine, with memory, stack and time limits.
//! The engine opens no connection and touches no file: it asks its caller for each resource.
//! The limits are not a sandbox; programs use `sandbox::Sandboxed`, which runs it in a restricted
//! process of its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::function::Func;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Module, Object, Runtime};
use scraper::{ElementRef, Html, Node};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

pub mod sandbox;

const DOM: &str = include_str!("dom.js");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    pub memory: usize,
    pub stack: usize,
    /// Longest single run of script code.
    pub slice: Duration,
    /// All script code of one page together (network waits not counted).
    pub total: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory: 128 << 20, stack: 4 << 20, slice: Duration::from_secs(3), total: Duration::from_secs(10) }
    }
}

/// Runs queued promise jobs. A job that throws does not stop the others; past the deadline the
/// interrupt handler ends each one, and the count bounds the rest.
fn drain(ctx: &Ctx<'_>) {
    for _ in 0..1000 {
        if ctx.drain_jobs().is_ok() {
            break;
        }
    }
}

/// A script the caller must load (when `src` is set) and hand back to `run`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Script {
    id: i64,
    pub src: Option<String>,
    pub code: String,
    pub module: bool,
    /// `defer`, `async` or a module: runs after the others.
    pub later: bool,
    pub nomodule: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: i64,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    pub unsupported: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Default)]
struct Store {
    sources: HashMap<String, String>,
    /// Asked for by a running script and not there.
    missing: Vec<String>,
}
type Modules = Rc<RefCell<Store>>;
type Rejected = Rc<RefCell<Vec<String>>>;

struct Known(Modules);

impl Resolver for Known {
    fn resolve<'js>(&mut self, _: &Ctx<'js>, base: &str, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<String> {
        resolve(base, name).ok_or_else(|| rquickjs::Error::new_resolving(base, name))
    }
}

impl Loader for Known {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, Declared>> {
        let source = self.0.borrow().sources.get(name).cloned();
        let Some(source) = source else {
            self.0.borrow_mut().missing.push(name.to_string());
            return Err(rquickjs::Error::new_loading(name));
        };
        declare(ctx, name, name, source)
    }
}

/// A module whose `import.meta.url` says where it came from, as bundlers expect.
fn declare<'js>(ctx: &Ctx<'js>, label: &str, url: &str, source: String) -> rquickjs::Result<Module<'js, Declared>> {
    let module = Module::declare(ctx.clone(), label, source)?;
    module.meta()?.set("url", url)?;
    Ok(module)
}

/// The address an import names, or None for a bare name (import maps are not read).
pub fn resolve(base: &str, name: &str) -> Option<String> {
    if !(name.starts_with('.') || name.starts_with('/') || name.contains("://")) {
        return None;
    }
    Url::parse(base).ok()?.join(name).ok().map(String::from)
}

/// The addresses a module imports statically, so they can be loaded before it runs. A dynamic
/// `import()` is not listed: it is loaded when a script asks for it (see `missing`).
pub fn imports(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["from", "import"] {
        for (at, _) in source.match_indices(key) {
            let rest = source[at + key.len()..].trim_start();
            let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else { continue };
            let Some(end) = rest[1..].find(quote) else { continue };
            let name = &rest[1..1 + end];
            let plausible = (name.starts_with('.') || name.starts_with('/') || name.starts_with("http"))
                && name.len() < 400
                && !name.contains(char::is_whitespace)
                && !name.contains("${");
            if plausible && !out.iter().any(|n| n == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

pub struct Session {
    context: Context,
    modules: Modules,
    rejected: Rejected,
    deadline: Arc<Mutex<Instant>>,
    limits: Limits,
    used: Duration,
    base: String,
}

impl Session {
    pub fn new(html: &str, url: &Url, user_agent: &str, limits: Limits) -> Result<Session, String> {
        let error = |e: rquickjs::Error| format!("cannot start the JavaScript engine: {e}");
        let runtime = Runtime::new().map_err(error)?;
        runtime.set_memory_limit(limits.memory);
        runtime.set_max_stack_size(limits.stack);
        let deadline = Arc::new(Mutex::new(Instant::now() + limits.slice));
        let watched = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || watched.lock().map(|d| Instant::now() >= *d).unwrap_or(true))));
        let modules: Modules = Rc::default();
        runtime.set_loader(Known(modules.clone()), Known(modules.clone()));
        // A failed import or async function shows up only here.
        let rejected: Rejected = Rc::default();
        let seen = rejected.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(move |ctx: Ctx<'_>, _, reason: rquickjs::Value<'_>, handled: bool| {
            let mut list = seen.borrow_mut();
            if !handled && list.len() < 5 {
                let text = reason
                    .as_object()
                    .and_then(|o| o.get::<_, String>("message").ok())
                    .or_else(|| reason.get::<rquickjs::Coerced<String>>().ok().map(|c| c.0))
                    .unwrap_or_default();
                // Reading the message may itself throw; that must not leak into the next call.
                let _ = ctx.catch();
                list.push(format!("rejected: {}", text.chars().take(120).collect::<String>()));
            }
        })));
        let context = Context::full(&runtime).map_err(error)?;

        let platform = if cfg!(windows) { "Win32" } else if cfg!(target_os = "macos") { "MacIntel" } else { "Linux x86_64" };
        let config = json!({"url": url.as_str(), "userAgent": user_agent, "platform": platform, "tree": document_tree(html)});
        let mut session = Session { context, rejected, modules, deadline, limits, used: Duration::ZERO, base: url.to_string() };
        session.enter(|ctx| {
            let globals = ctx.globals();
            globals.set("__parse", Func::from(|html: String, context: String| fragment_tree(&html, &context).to_string()))?;
            globals.set("__url", Func::from(|base: String, address: String| url_parts(&base, &address)))?;
            let parsed = ctx.json_parse(config.to_string())?;
            globals.set("__config", parsed)?;
            ctx.eval::<(), _>(DOM)
        })?;
        Ok(session)
    }

    /// Runs `work` under the time limits and turns a script exception into its message.
    fn enter<T>(&mut self, work: impl FnOnce(&Ctx<'_>) -> rquickjs::Result<T>) -> Result<T, String> {
        let left = self.limits.total.saturating_sub(self.used);
        if left.is_zero() {
            return Err("the page's script time limit is used up".into());
        }
        let slice = left.min(self.limits.slice);
        let started = Instant::now();
        if let Ok(mut deadline) = self.deadline.lock() {
            *deadline = started + slice;
        }
        let result = self.context.with(|ctx| {
            let value = work(&ctx).catch(&ctx).map_err(|e| e.to_string());
            drain(&ctx);
            value
        });
        let spent = started.elapsed();
        self.used += spent;
        result.map_err(|e| if spent >= slice { "script interrupted at the time limit".to_string() } else { e })
    }

    fn host<A, T>(&mut self, name: &str, args: A) -> Result<T, String>
    where
        A: for<'js> rquickjs::function::IntoArgs<'js>,
        T: for<'js> rquickjs::FromJs<'js>,
    {
        self.enter(|ctx| {
            let host: Object = ctx.globals().get("__host")?;
            let function: Function = host.get(name)?;
            let mut list = rquickjs::function::Args::new(ctx.clone(), args.num_args());
            list.this(host)?;
            args.into_args(&mut list)?;
            function.call_arg(list)
        })
    }

    fn scripts_from(&mut self, name: &str) -> Vec<Script> {
        let text: String = self.host(name, ()).unwrap_or_default();
        let list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        list.iter()
            .map(|v| Script {
                id: v["id"].as_i64().unwrap_or(0),
                src: v["src"].as_str().map(str::to_string),
                code: v["code"].as_str().unwrap_or("").to_string(),
                module: v["module"].as_bool().unwrap_or(false),
                later: v["later"].as_bool().unwrap_or(false),
                nomodule: v["nomodule"].as_bool().unwrap_or(false),
            })
            .collect()
    }

    /// The scripts written in the HTML.
    pub fn initial_scripts(&mut self) -> Vec<Script> {
        self.scripts_from("initial")
    }

    /// Script elements added by scripts since the last call.
    pub fn added_scripts(&mut self) -> Vec<Script> {
        self.scripts_from("scripts")
    }

    /// Makes a module's source importable under its address.
    pub fn provide_module(&mut self, address: &str, source: String) {
        self.modules.borrow_mut().sources.insert(address.to_string(), source);
    }

    pub fn has_module(&self, address: &str) -> bool {
        self.modules.borrow().sources.contains_key(address)
    }

    /// Modules a script asked for that were not provided.
    pub fn missing(&mut self) -> Vec<String> {
        std::mem::take(&mut self.modules.borrow_mut().missing)
    }

    /// Runs one script; `source` is its loaded text. A failure is recorded in the report.
    pub fn run(&mut self, script: &Script, source: Option<&str>) {
        let code = source.unwrap_or(&script.code).to_string();
        let name = script.src.clone().unwrap_or_else(|| self.base.clone());
        let _: Result<(), String> = self.host("begin", (script.id,));
        let module = script.module;
        let result = self.enter(|ctx| {
            if module {
                let label = if script.src.is_some() { name.clone() } else { format!("{name}#inline{}", script.id) };
                let (_, promise) = declare(ctx, &label, &name, code)?.eval()?;
                drain(ctx);
                match promise.result::<()>() {
                    Some(Err(e)) => Err(e),
                    _ => Ok(()),
                }
            } else {
                let mut options = EvalOptions::default();
                options.strict = false;
                options.filename = Some(name.clone());
                ctx.eval_with_options::<(), _>(code, options)
            }
        });
        let ok = result.is_ok();
        if let Err(message) = result {
            self.note(&message);
        }
        let _: Result<(), String> = self.host("end", (script.id, ok));
    }

    pub fn note(&mut self, message: &str) {
        let line: String = message.lines().next().unwrap_or("").chars().take(160).collect();
        let _: Result<(), String> = self.host("note", (line,));
    }

    /// DOMContentLoaded.
    pub fn ready(&mut self) {
        let _: Result<(), String> = self.host("ready", ());
    }

    /// The window's load event.
    pub fn loaded(&mut self) {
        let _: Result<(), String> = self.host("loaded", ());
    }

    /// Requests the page has made with `fetch` or `XMLHttpRequest`.
    pub fn requests(&mut self) -> Vec<Request> {
        let text: String = self.host("requests", ()).unwrap_or_default();
        let list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        list.iter()
            .filter_map(|v| Some(Request { id: v["id"].as_i64()?, url: v["url"].as_str()?.to_string() }))
            .collect()
    }

    /// The answer to a request: `Ok((status, content type, final address, body))`.
    pub fn reply(&mut self, id: i64, answer: Result<(u16, String, String, String), String>) {
        let (status, kind, url, body, error) = match answer {
            Ok((status, kind, url, body)) => (i64::from(status), kind, url, body, String::new()),
            Err(error) => (0, String::new(), String::new(), String::new(), error),
        };
        let result: Result<(), String> = self.enter(|ctx| {
            let host: Object = ctx.globals().get("__host")?;
            let function: Function = host.get("reply")?;
            function.call((id, status, kind, url, body, error))
        });
        if let Err(message) = result {
            self.note(&message);
        }
    }

    /// Runs timers in order, up to `most`; returns how many ran.
    pub fn timers(&mut self, most: usize) -> usize {
        let mut ran = 0;
        for _ in 0..most {
            match self.host::<_, bool>("timer", ()) {
                Ok(true) => ran += 1,
                Ok(false) => break,
                Err(message) => {
                    self.note(&message);
                    break;
                }
            }
        }
        ran
    }

    /// Where a script asked to go, if it did.
    pub fn navigation(&mut self) -> Option<String> {
        self.host::<_, Option<String>>("navigation", ()).ok().flatten()
    }

    /// The document as it stands now.
    pub fn html(&mut self) -> Result<String, String> {
        // Reading the result is allowed even after the script time is used up.
        self.used = self.used.min(self.limits.total.saturating_sub(self.limits.slice));
        self.host("html", ())
    }

    pub fn report(&mut self) -> Report {
        self.used = self.used.min(self.limits.total.saturating_sub(self.limits.slice));
        let text: String = self.host("report", ()).unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or_default();
        let list = |key: &str| value[key].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let mut errors: Vec<String> = list("errors");
        errors.extend(self.rejected.borrow().iter().cloned());
        Report { unsupported: list("unsupported"), errors }
    }
}

/// The compact tree form the DOM is built from: text is a string, a comment is `{"c": text}`,
/// an element is `[name, attributes, children]`. Templates keep their content.
fn tree_of(node: ego_tree::NodeRef<'_, Node>, depth: usize) -> Vec<Value> {
    let mut out = Vec::new();
    if depth > 200 {
        return out;
    }
    for child in node.children() {
        match child.value() {
            Node::Text(text) => out.push(Value::String(text.to_string())),
            Node::Element(element) => {
                let attributes: serde_json::Map<String, Value> =
                    element.attrs().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect();
                out.push(json!([element.name(), attributes, tree_of(child, depth + 1)]));
            }
            // Frameworks mark places in their templates with comments.
            Node::Comment(comment) => out.push(json!({"c": comment.to_string()})),
            // A template's content is a fragment node under the element.
            Node::Fragment => out.extend(tree_of(child, depth + 1)),
            _ => {}
        }
    }
    out
}

fn document_tree(html: &str) -> Vec<Value> {
    tree_of(Html::parse_document(html).tree.root(), 0)
}

fn fragment_tree(html: &str, context: &str) -> Value {
    // The parser needs the right context for table parts; a template takes any of them.
    let context = match context {
        "template" => {
            let start: String = html.trim_start().chars().take(4).collect::<String>().to_ascii_lowercase();
            match start.as_str() {
                "<tr>" | "<tr " => "tbody",
                "<td>" | "<td " | "<th>" | "<th " => "tr",
                "<tbo" | "<the" | "<tfo" => "table",
                _ => "div",
            }
        }
        other => other,
    };
    let wrapped = match context {
        "table" => format!("<table>{html}</table>"),
        "tbody" | "thead" | "tfoot" => format!("<table><tbody>{html}</tbody></table>"),
        "tr" => format!("<table><tbody><tr>{html}</tr></tbody></table>"),
        _ => html.to_string(),
    };
    let parsed = Html::parse_fragment(&wrapped);
    let mut root: ElementRef = parsed.root_element();
    let skip: &[&str] = match context {
        "table" => &["table"],
        "tbody" | "thead" | "tfoot" => &["table", "tbody"],
        "tr" => &["table", "tbody", "tr"],
        _ => &[],
    };
    for name in skip {
        match root.children().filter_map(ElementRef::wrap).find(|e| e.value().name() == *name) {
            Some(inner) => root = inner,
            None => break,
        }
    }
    Value::Array(tree_of(*root, 0))
}

fn url_parts(base: &str, address: &str) -> Option<String> {
    let url = match Url::parse(base) {
        Ok(base) => base.join(address).ok()?,
        Err(_) => Url::parse(address).ok()?,
    };
    let host = url.host_str().unwrap_or("");
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    Some(
        json!({
            "href": url.as_str(),
            "protocol": format!("{}:", url.scheme()),
            "host": if port.is_empty() { host.to_string() } else { format!("{host}:{port}") },
            "hostname": host,
            "port": port,
            "pathname": url.path(),
            "search": url.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default(),
            "hash": url.fragment().filter(|f| !f.is_empty()).map(|f| format!("#{f}")).unwrap_or_default(),
            "origin": url.origin().ascii_serialization(),
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(html: &str) -> Session {
        Session::new(html, &Url::parse("https://example.com/app/").unwrap(), "UA", Limits::default()).unwrap()
    }

    fn run_all(session: &mut Session) {
        for script in session.initial_scripts() {
            session.run(&script, None);
        }
        session.ready();
        session.loaded();
        session.timers(100);
    }

    #[test]
    fn scripts_change_the_document() {
        let mut s = page(
            "<div id=root></div><script>
             document.addEventListener('DOMContentLoaded', () => setTimeout(() => {
               const p = document.createElement('p'); p.textContent = 'from ' + location.pathname;
               document.querySelector('div#root').appendChild(p);
               document.getElementById('root').insertAdjacentHTML('beforeend', '<ul><li class=x>one</li></ul>');
             }, 50));
             </script>",
        );
        run_all(&mut s);
        let html = s.html().unwrap();
        assert!(html.contains("<p>from /app/</p><ul><li class=\"x\">one</li></ul>"), "{html}");
    }

    #[test]
    fn fetch_is_answered_by_the_caller() {
        let mut s = page("<p id=o></p><script>fetch('data.json').then(r => r.json()).then(d => { o.textContent = d.v }); const o = document.getElementById('o');</script>");
        run_all(&mut s);
        let requests = s.requests();
        assert_eq!(requests[0].url, "https://example.com/app/data.json");
        s.reply(requests[0].id, Ok((200, "application/json".into(), requests[0].url.clone(), "{\"v\":\"filled\"}".into())));
        assert!(s.html().unwrap().contains("<p id=\"o\">filled</p>"));
    }

    #[test]
    fn an_endless_loop_is_interrupted() {
        let limits = Limits { slice: Duration::from_millis(200), total: Duration::from_millis(600), ..Limits::default() };
        let url = Url::parse("https://example.com/").unwrap();
        let mut s = Session::new("<script>for(;;){}</script><script>document.title='after'</script>", &url, "UA", limits).unwrap();
        let started = Instant::now();
        for script in s.initial_scripts() {
            s.run(&script, None);
        }
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(s.report().errors.iter().any(|e| e.contains("time limit")));
        assert!(s.html().unwrap().contains("after"));
    }

    #[test]
    fn the_host_is_not_reachable() {
        let mut s = page("<script>document.title = [typeof require, typeof process, typeof std, typeof os].join()</script>");
        run_all(&mut s);
        assert!(s.html().unwrap().contains("undefined,undefined,undefined,undefined"));
    }

    #[test]
    fn memory_and_stack_are_limited() {
        // The engine may use 4 MiB of stack and a test thread has 2: the program's own size.
        std::thread::Builder::new().stack_size(16 << 20).spawn(limited_memory_and_stack).unwrap().join().unwrap();
    }

    fn limited_memory_and_stack() {
        let limits = Limits { memory: 24 << 20, ..Limits::default() };
        let url = Url::parse("https://example.com/").unwrap();
        let mut s = Session::new(
            "<script>const a=[];for(;;)a.push(new Array(10000).fill(1))</script><script>(function f(){f()})()</script>",
            &url,
            "UA",
            limits,
        )
        .unwrap();
        for script in s.initial_scripts() {
            s.run(&script, None);
        }
        assert!(s.report().errors.len() >= 2);
    }

    #[test]
    fn imports_are_found() {
        let found = imports("import{a as b}from\"./x.js\";export*from '../y.js';const c=()=>import(\"/z.js\");import 'react'");
        assert_eq!(found, ["./x.js", "../y.js"]);
        assert_eq!(resolve("https://e.com/a/b.js", "./x.js").as_deref(), Some("https://e.com/a/x.js"));
        assert_eq!(resolve("https://e.com/a/b.js", "react"), None);
    }
}
