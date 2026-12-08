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

fn minimal_pdf(text: Option<&str>) -> Vec<u8> {
    let content = match text {
        Some(t) => format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET\n"),
        None => String::new(),
    };
    let mut objs = vec![
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
    ];
    let page = if text.is_some() {
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /MediaBox [0 0 612 792] >>\nendobj\n"
    } else {
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << >> /Contents 5 0 R /MediaBox [0 0 612 792] >>\nendobj\n"
    };
    objs.push(page.to_string());
    objs.push("4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string());
    objs.push(format!("5 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n", content.len()));

    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for obj in &objs {
        offsets.push(out.len());
        out.extend_from_slice(obj.as_bytes());
    }
    let xref_pos = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

#[test]
fn pdfs_are_extracted_inside_the_sandbox() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let text_pdf = minimal_pdf(Some("Sandboxed PDF text line"));
    let scanned_pdf = minimal_pdf(None);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let req = String::from_utf8_lossy(&request[..read]);
            let body = if req.starts_with("GET /scanned.pdf") { &scanned_pdf } else { &text_pdf };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });

    let cache = std::env::temp_dir().join(format!("gorilla-web-pdf-test-{}", std::process::id()));
    let out = program()
        .args(["fetch", &format!("http://{address}/doc.pdf"), "--allow-private", "--json"])
        .env("GORILLA_WEB_CACHE", &cache)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("\"status\":\"OK\""), "{text}");
    assert!(text.contains("Sandboxed PDF text line"), "{text}");

    let out_scanned = program()
        .args(["fetch", &format!("http://{address}/scanned.pdf"), "--allow-private", "--json"])
        .env("GORILLA_WEB_CACHE", &cache)
        .output()
        .unwrap();
    let scanned = String::from_utf8_lossy(&out_scanned.stdout);
    assert!(out_scanned.status.success(), "{scanned}");
    assert!(scanned.contains("\"status\":\"PARTIAL\""), "{scanned}");
    assert!(scanned.contains("scanned"), "{scanned}");
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn cookies_are_off_by_default_opt_in_and_erasable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let req = String::from_utf8_lossy(&request[..read]);
            let has_cookie = req.to_ascii_lowercase().contains("cookie: token=ok");
            let body = if has_cookie { "seen-cookie" } else { "no-cookie" };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: token=ok; Path=/; Max-Age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
        }
    });

    let cache = std::env::temp_dir().join(format!("gorilla-web-cookie-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let url = format!("http://{address}/");

    // Default (no --cookies): nothing stored, nothing sent.
    let r1 = program().args(["fetch", &url, "--allow-private"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&r1.stdout).contains("no-cookie"));
    let st0 = program().args(["cookies", "stats", "--json"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&st0.stdout).contains("\"cookies\":0"), "{}", String::from_utf8_lossy(&st0.stdout));

    // With --cookies: stores Set-Cookie and sends it on the next request.
    let r2 = program().args(["fetch", &url, "--allow-private", "--cookies"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&r2.stdout).contains("no-cookie"));
    let r3 = program().args(["fetch", &url, "--allow-private", "--cookies"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&r3.stdout).contains("seen-cookie"), "{}", String::from_utf8_lossy(&r3.stdout));

    // Clear erases all cookies.
    let clr = program().args(["cookies", "clear", "--json"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&clr.stdout).contains("\"removed\":1"), "{}", String::from_utf8_lossy(&clr.stdout));
    let st1 = program().args(["cookies", "stats", "--json"]).env("GORILLA_WEB_CACHE", &cache).output().unwrap();
    assert!(String::from_utf8_lossy(&st1.stdout).contains("\"cookies\":0"));

    let _ = std::fs::remove_dir_all(&cache);
}
