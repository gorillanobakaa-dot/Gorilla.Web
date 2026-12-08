//! The engine in a process of its own. The program starts itself again with `VERB`; that child
//! gives up what the operating system lets it give up, then runs a [`Session`] and answers one
//! line of JSON for each line it reads. It asks for every resource, so the network policy stays
//! in the parent. If the child cannot be restricted, scripts are not run.
//!
//! What the child sends is data from an untrusted process: the parent parses it and checks every
//! address in it like any other.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use url::Url;
use web_extract::pdf::{extract_pdf as parse_pdf, PdfError, PdfReport};

use crate::{Limits, Report, Request, Script, Session};

#[cfg_attr(windows, path = "os_windows.rs")]
#[cfg_attr(not(windows), path = "os_unix.rs")]
mod os;

/// The first argument that makes this program the child.
pub const VERB: &str = "__script-sandbox";
/// Largest address space or committed memory of the child, above the engine's own limit.
const CHILD_MEMORY: usize = 1 << 30;
/// A line from the child longer than this ends it.
const MAX_LINE: u64 = 64 << 20;
/// Beyond the engine's own time limits, for starting and for passing large pages.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
enum Call {
    Start { html: String, url: String, user_agent: String, limits: Limits },
    Initial,
    Added,
    Module { address: String, source: String },
    Missing,
    Run { script: Script, source: Option<String> },
    Note(String),
    Ready,
    Loaded,
    Requests,
    Reply { id: i64, answer: Result<(u16, String, String, String), String> },
    Timers(usize),
    Navigation,
    Html,
    Report,
    ExtractPdf { hex: String },
    Probe { file: PathBuf, new_file: PathBuf, address: String, program: PathBuf },
}

/// What a restricted child could still do: each is expected to be false.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Probe {
    pub read_file: bool,
    pub write_file: bool,
    pub connect: bool,
    pub start_program: bool,
}

/// A program that uses this library calls this first in `main`.
pub fn serve_if_child() {
    if std::env::args_os().nth(1).is_some_and(|a| a == VERB) {
        // The engine may use 4 MiB of stack. The thread exists before the rights are given up.
        let worker = std::thread::Builder::new().stack_size(16 << 20).spawn(serve);
        let ok = worker.ok().and_then(|w| w.join().ok()).unwrap_or(false);
        std::process::exit(i32::from(!ok));
    }
}

fn send(out: &mut impl Write, value: &impl Serialize) -> bool {
    let Ok(mut line) = serde_json::to_vec(value) else { return false };
    line.push(b'\n');
    out.write_all(&line).and_then(|()| out.flush()).is_ok()
}

fn serve() -> bool {
    let mut out = std::io::stdout().lock();
    let restricted = os::restrict(CHILD_MEMORY);
    let failed = restricted.is_err();
    if !send(&mut out, &restricted) || failed {
        return false;
    }
    let mut session: Option<Session> = None;
    for line in std::io::stdin().lock().lines() {
        let Ok(call) = line.map_err(|_| ()).and_then(|l| serde_json::from_str::<Call>(&l).map_err(|_| ())) else {
            return false;
        };
        let sent = match (call, session.as_mut()) {
            (Call::Start { html, url, user_agent, limits }, _) => {
                let started = Url::parse(&url)
                    .map_err(|e| e.to_string())
                    .and_then(|url| Session::new(&html, &url, &user_agent, limits));
                let answer = started.map(|s| session = Some(s));
                send(&mut out, &answer)
            }
            (Call::Probe { file, new_file, address, program }, _) => send(&mut out, &probe(file, new_file, &address, program)),
            (Call::ExtractPdf { hex }, _) => {
                let result = decode_hex(&hex)
                    .ok_or_else(|| PdfError::Invalid("invalid hex payload in PDF worker".into()))
                    .and_then(|bytes| parse_pdf(&bytes));
                send(&mut out, &result)
            }
            (_, None) => false,
            (Call::Initial, Some(s)) => send(&mut out, &s.initial_scripts()),
            (Call::Added, Some(s)) => send(&mut out, &s.added_scripts()),
            (Call::Module { address, source }, Some(s)) => {
                s.provide_module(&address, source);
                send(&mut out, &())
            }
            (Call::Missing, Some(s)) => send(&mut out, &s.missing()),
            (Call::Run { script, source }, Some(s)) => {
                s.run(&script, source.as_deref());
                send(&mut out, &())
            }
            (Call::Note(message), Some(s)) => {
                s.note(&message);
                send(&mut out, &())
            }
            (Call::Ready, Some(s)) => {
                s.ready();
                send(&mut out, &())
            }
            (Call::Loaded, Some(s)) => {
                s.loaded();
                send(&mut out, &())
            }
            (Call::Requests, Some(s)) => send(&mut out, &s.requests()),
            (Call::Reply { id, answer }, Some(s)) => {
                s.reply(id, answer);
                send(&mut out, &())
            }
            (Call::Timers(most), Some(s)) => send(&mut out, &s.timers(most)),
            (Call::Navigation, Some(s)) => send(&mut out, &s.navigation()),
            (Call::Html, Some(s)) => send(&mut out, &s.html()),
            (Call::Report, Some(s)) => send(&mut out, &s.report()),
        };
        if !sent {
            return false;
        }
    }
    true
}

fn probe(file: PathBuf, new_file: PathBuf, address: &str, program: PathBuf) -> Probe {
    let connect = address
        .parse()
        .is_ok_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok());
    let started = std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok();
    Probe {
        read_file: std::fs::read(file).is_ok(),
        write_file: std::fs::write(new_file, b"written by the sandbox probe").is_ok(),
        connect,
        start_program: started,
    }
}

struct Child {
    process: os::Process,
    input: Box<dyn Write + Send>,
    lines: Receiver<String>,
    wait: Duration,
}

impl Child {
    fn start(wait: Duration) -> Result<Child, String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let (process, input, output) = os::spawn(&program, VERB, CHILD_MEMORY)?;
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let mut line = String::new();
                match (&mut output).take(MAX_LINE).read_line(&mut line) {
                    Ok(n) if n > 0 && line.ends_with('\n') => {
                        if send.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let mut child = Child { process, input, lines, wait };
        child.answer::<Result<(), String>>()??;
        Ok(child)
    }

    fn answer<T: DeserializeOwned>(&mut self) -> Result<T, String> {
        let line = self.lines.recv_timeout(self.wait).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => "the script process did not answer in time".to_string(),
            mpsc::RecvTimeoutError::Disconnected => "the script process ended".to_string(),
        })?;
        serde_json::from_str(&line).map_err(|_| "the script process sent something unreadable".to_string())
    }

    fn call<T: DeserializeOwned>(&mut self, call: &Call) -> Result<T, String> {
        if !send(&mut self.input, call) {
            return Err("the script process ended".into());
        }
        self.answer()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.process.end();
    }
}

/// A [`Session`] in a restricted child process, with the same operations.
pub struct Sandboxed {
    child: Option<Child>,
    modules: HashSet<String>,
    /// Why the child is gone.
    lost: Option<String>,
}

impl Sandboxed {
    pub fn new(html: &str, url: &Url, user_agent: &str, limits: Limits) -> Result<Sandboxed, String> {
        let mut child = Child::start(limits.slice + GRACE).map_err(|e| format!("no restricted script process: {e}"))?;
        child.call::<Result<(), String>>(&Call::Start {
            html: html.to_string(),
            url: url.to_string(),
            user_agent: user_agent.to_string(),
            limits,
        })??;
        Ok(Sandboxed { child: Some(child), modules: HashSet::new(), lost: None })
    }

    /// An empty answer once the child is gone; the report says why.
    fn call<T: DeserializeOwned + Default>(&mut self, call: Call) -> T {
        let Some(child) = self.child.as_mut() else { return T::default() };
        match child.call(&call) {
            Ok(value) => value,
            Err(why) => {
                self.lost = Some(why);
                self.child = None;
                T::default()
            }
        }
    }

    pub fn initial_scripts(&mut self) -> Vec<Script> {
        self.call(Call::Initial)
    }

    pub fn added_scripts(&mut self) -> Vec<Script> {
        self.call(Call::Added)
    }

    pub fn provide_module(&mut self, address: &str, source: String) {
        self.modules.insert(address.to_string());
        self.call(Call::Module { address: address.to_string(), source })
    }

    pub fn has_module(&self, address: &str) -> bool {
        self.modules.contains(address)
    }

    pub fn missing(&mut self) -> Vec<String> {
        self.call(Call::Missing)
    }

    pub fn run(&mut self, script: &Script, source: Option<&str>) {
        self.call(Call::Run { script: script.clone(), source: source.map(str::to_string) })
    }

    pub fn note(&mut self, message: &str) {
        self.call(Call::Note(message.to_string()))
    }

    pub fn ready(&mut self) {
        self.call(Call::Ready)
    }

    pub fn loaded(&mut self) {
        self.call(Call::Loaded)
    }

    pub fn requests(&mut self) -> Vec<Request> {
        self.call(Call::Requests)
    }

    pub fn reply(&mut self, id: i64, answer: Result<(u16, String, String, String), String>) {
        self.call(Call::Reply { id, answer })
    }

    pub fn timers(&mut self, most: usize) -> usize {
        self.call(Call::Timers(most))
    }

    pub fn navigation(&mut self) -> Option<String> {
        self.call(Call::Navigation)
    }

    pub fn html(&mut self) -> Result<String, String> {
        let answer: Option<Result<String, String>> = self.call(Call::Html);
        answer.unwrap_or_else(|| Err("the script process ended".into()))
    }

    pub fn report(&mut self) -> Report {
        let mut report: Report = self.call(Call::Report);
        report.errors.extend(self.lost.clone());
        report
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks_exact(2) {
        let nibble = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        };
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Some(out)
}

/// Extracts text from PDF bytes inside the OS-restricted child process.
pub fn extract_pdf(bytes: &[u8]) -> Result<Result<PdfReport, PdfError>, String> {
    let mut child = Child::start(Duration::from_secs(30)).map_err(|e| format!("no restricted PDF process: {e}"))?;
    child.call::<Result<PdfReport, PdfError>>(&Call::ExtractPdf { hex: encode_hex(bytes) })
}

/// Starts a child and asks it to do what it must not be able to do.
pub fn check() -> Result<Probe, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = std::env::temp_dir();
    let file = folder.join(format!("gorilla-web-probe-{}", std::process::id()));
    let new_file = file.with_extension("written");
    std::fs::write(&file, b"readable by the parent").map_err(|e| e.to_string())?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?.to_string();
    let result = Child::start(GRACE).and_then(|mut child| {
        child.call::<Probe>(&Call::Probe { file: file.clone(), new_file: new_file.clone(), address, program })
    });
    // Both are this function's own files.
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(&new_file);
    result
}

/// What the child is restricted by on this system.
pub const MEANS: &str = os::MEANS;
