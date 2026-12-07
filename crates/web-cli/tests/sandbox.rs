//! The restricted script process, through the real program.

use std::io::{Read, Write};
use std::process::Command;

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_gorilla-web"))
}

#[test]
fn the_script_process_can_do_nothing_but_answer() {
    let output = program().arg("sandbox-check").output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{text}");
    assert_eq!(text.matches(": refused").count(), 4, "{text}");
}

#[test]
fn scripts_run_in_it() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let (kind, body) = if String::from_utf8_lossy(&request[..read]).starts_with("GET /data") {
                ("text/plain", "words from a request".to_string())
            } else {
                let script = "fetch('/data').then(r => r.text()).then(t => { document.body.insertAdjacentHTML('beforeend', '<p>Written by a script: ' + t + '</p><p>' + 'A sentence long enough to count as text. '.repeat(3) + '</p>') })";
                ("text/html", format!("<title>t</title><body><script>{script}</script></body>"))
            };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(format!("{head}{body}").as_bytes());
        }
    });
    let output = program()
        .args(["fetch", &format!("http://{address}/"), "--js", "on", "--allow-private"])
        .env("GORILLA_WEB_CACHE", std::env::temp_dir().join("gorilla-web-test-cache"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Written by a script: words from a request"), "{text}");
}
