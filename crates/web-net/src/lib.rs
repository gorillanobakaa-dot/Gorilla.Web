//! The only code in the workspace that opens a connection. GET only, no cookies, no proxy.

use std::collections::HashMap;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub mod h3;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header;
use url::Url;
use web_policy::{Failure, Policy, Status, BLOCKED};

/// The browser identifies itself as desktop Firefox on this operating system (owner's
/// decision). This is the one place that holds the string; `--user-agent` overrides it.
macro_rules! firefox {
    ($platform:literal) => {
        concat!("Mozilla/5.0 (", $platform, "; rv:161.0) Gecko/20100101 Firefox/161.0")
    };
}
#[cfg(windows)]
pub const DEFAULT_USER_AGENT: &str = firefox!("Windows NT 10.0; Win64; x64");
#[cfg(target_os = "macos")]
pub const DEFAULT_USER_AGENT: &str = firefox!("Macintosh; Intel Mac OS X 10.15");
#[cfg(not(any(windows, target_os = "macos")))]
pub const DEFAULT_USER_AGENT: &str = firefox!("X11; Linux x86_64");

/// The same Firefox version on a phone: many sites answer with a simpler page. Only when chosen.
pub const PHONE_USER_AGENT: &str = "Mozilla/5.0 (Android 14; Mobile; rv:161.0) Gecko/161.0 Firefox/161.0";

/// Sent with every request. `Accept-Encoding` is added by the HTTP library and lists
/// exactly what it can decode.
const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const ACCEPT_LANGUAGE: &str = "en-US,en;q=0.5";

#[derive(Debug, Clone)]
pub struct Limits {
    pub connect_timeout: Duration,
    /// Deadline for the whole request including all redirects.
    pub deadline: Duration,
    pub max_redirects: usize,
    /// Decoded (decompressed) body bytes.
    pub max_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            connect_timeout: Duration::from_secs(10),
            deadline: Duration::from_secs(30),
            max_redirects: 5,
            max_bytes: 4 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Page {
    pub final_url: Url,
    pub status: u16,
    /// Lower case, without parameters.
    pub content_type: String,
    pub body: String,
    /// Raw response bytes kept for binary formats such as `application/pdf`.
    pub raw_bytes: Vec<u8>,
    pub no_store: bool,
    pub retry_after: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub max_age: Option<u64>,
    pub vary: Option<String>,
    /// `(response_url, Set-Cookie header value)` pairs collected along the response chain.
    pub set_cookies: Vec<(String, String)>,
}

/// A file written by `download`.
#[derive(Debug)]
pub struct Download {
    pub final_url: Url,
    pub content_type: String,
    pub bytes: u64,
    pub sha256: String,
}

struct Guarded(Policy);

impl Resolve for Guarded {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.0;
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            // One restricted answer rejects the name: a mixed answer is how rebinding looks.
            for addr in &found {
                policy.check_ip(addr.ip()).map_err(|f| f.detail)?;
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    policy: Policy,
    limits: Limits,
    user_agent: String,
    http3: bool,
    /// Per-origin HTTP/3 UDP port learned from `Alt-Svc: h3=":PORT"`.
    alt_svc: Arc<Mutex<HashMap<String, Option<u16>>>>,
}

impl Client {
    pub fn new(policy: Policy, limits: Limits, user_agent: &str) -> Result<Self, Failure> {
        Self::with_http3(policy, limits, user_agent, false)
    }

    pub fn with_http3(policy: Policy, limits: Limits, user_agent: &str, http3: bool) -> Result<Self, Failure> {
        let bad = |e: String| Failure::new(Status::InvalidRequest, e);
        // Certificates are verified against Mozilla's roots compiled into the program, so
        // verification contacts nobody else (no OCSP or root download by the OS).
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| bad(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .user_agent(user_agent)
            .no_proxy()
            .referer(false)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(limits.connect_timeout)
            .dns_resolver(Arc::new(Guarded(policy)))
            .build()
            .map_err(|e| bad(format!("cannot build the HTTP client: {e}")))?;
        Ok(Client {
            http,
            policy,
            limits,
            user_agent: user_agent.to_string(),
            http3,
            alt_svc: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn get(&self, url: &Url) -> Result<Page, Failure> {
        self.get_conditional(url, None, None).await
    }

    pub async fn get_conditional(
        &self,
        url: &Url,
        if_none_match: Option<&str>,
        if_modified_since: Option<&str>,
    ) -> Result<Page, Failure> {
        self.get_with_cookies(url, if_none_match, if_modified_since, None).await
    }

    pub async fn get_with_cookies(
        &self,
        url: &Url,
        if_none_match: Option<&str>,
        if_modified_since: Option<&str>,
        cookie_header: Option<&str>,
    ) -> Result<Page, Failure> {
        tokio::time::timeout(
            self.limits.deadline,
            self.follow(url, None, if_none_match, if_modified_since, cookie_header),
        )
        .await
        .unwrap_or_else(|_| Err(self.late()))
    }

    /// Submits an `application/x-www-form-urlencoded` POST request through the same policy and limits.
    pub async fn post_form(
        &self,
        url: &Url,
        fields: &[(String, String)],
        cookie_header: Option<&str>,
    ) -> Result<Page, Failure> {
        let mut encoded = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in fields {
            encoded.append_pair(k, v);
        }
        let body = encoded.finish();
        tokio::time::timeout(self.limits.deadline, self.follow(url, Some(body), None, None, cookie_header))
            .await
            .unwrap_or_else(|_| Err(self.late()))
    }

    /// Fetches an image through the same SSRF policy and byte/time limits.
    pub async fn get_image(&self, url: &Url, cookie_header: Option<&str>) -> Result<(Vec<u8>, String), Failure> {
        tokio::time::timeout(self.limits.deadline, self.fetch_image_inner(url, cookie_header))
            .await
            .unwrap_or_else(|_| Err(self.late()))
    }

    async fn fetch_image_inner(&self, first: &Url, cookie_header: Option<&str>) -> Result<(Vec<u8>, String), Failure> {
        let (_url, mut response, _set_cookies) = self.open(first, true, None, None, None, cookie_header).await?;
        let status = response.status().as_u16();
        if status >= 400 {
            return Err(Failure::new(Status::HttpError, format!("image HTTP {status}")));
        }
        let full_type = header_text(&response, header::CONTENT_TYPE);
        let content_type = full_type.split(';').next().unwrap_or("").trim().to_string();
        if !content_type.is_empty()
            && !content_type.starts_with("image/")
            && content_type != "application/octet-stream"
        {
            return Err(Failure::new(
                Status::UnsupportedContent,
                format!("content type {content_type} is not an image"),
            ));
        }
        let cap = self.limits.max_bytes.min(4 * 1024 * 1024);
        if response.content_length().is_some_and(|n| n > cap as u64) {
            return Err(self.too_big());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            if chunk.len() > cap - bytes.len() {
                return Err(self.too_big());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((bytes, content_type))
    }

    /// Streams a file to `path`, which must not exist yet. The bytes are stored as sent and
    /// are never opened or run. A failed download leaves no file behind.
    pub async fn download(&self, url: &Url, path: &Path) -> Result<Download, Failure> {
        let mut created = false;
        let result = tokio::time::timeout(self.limits.deadline, self.store(url, path, &mut created))
            .await
            .unwrap_or_else(|_| Err(self.late()));
        if result.is_err() && created {
            let _ = std::fs::remove_file(path);
        }
        result
    }

    async fn store(&self, url: &Url, path: &Path, created: &mut bool) -> Result<Download, Failure> {
        let exists = |e: std::io::Error| Failure::new(Status::InvalidRequest, format!("cannot create {}: {e}", path.display()));
        if path.symlink_metadata().is_ok() {
            return Err(exists(std::io::ErrorKind::AlreadyExists.into()));
        }
        let (final_url, mut response, _) = self.open(url, true, None, None, None, None).await?;
        let status = response.status().as_u16();
        if status != 200 {
            let kind = match status {
                429 => Status::RateLimited,
                401 | 403 | 451 => Status::AccessDenied,
                _ => Status::HttpError,
            };
            return Err(Failure::new(kind, format!("HTTP {status}")));
        }
        if response.content_length().is_some_and(|n| n > self.limits.max_bytes as u64) {
            return Err(self.too_big());
        }
        let content_type = header_text(&response, header::CONTENT_TYPE);
        let write = |e: std::io::Error| Failure::new(Status::InvalidRequest, format!("cannot write {}: {e}", path.display()));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(exists)?;
        *created = true;
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        let mut bytes = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            bytes += chunk.len() as u64;
            if bytes > self.limits.max_bytes as u64 {
                return Err(self.too_big());
            }
            hash.update(&chunk);
            file.write_all(&chunk).map_err(write)?;
        }
        file.flush().map_err(write)?;
        // Windows then treats the file as coming from the internet.
        #[cfg(windows)]
        {
            let mut mark = path.as_os_str().to_owned();
            mark.push(":Zone.Identifier");
            let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
        }
        let sha256 = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        Ok(Download { final_url, content_type, bytes, sha256 })
    }

    fn late(&self) -> Failure {
        Failure::new(Status::Timeout, format!("no complete answer within {} s", self.limits.deadline.as_secs()))
    }

    fn too_big(&self) -> Failure {
        Failure::new(
            Status::BlockedByPolicy,
            format!("{BLOCKED}: body is larger than {} bytes (--max-bytes)", self.limits.max_bytes),
        )
    }

    /// Follows redirects, checking every address, and returns the first other answer.
    async fn open(
        &self,
        first: &Url,
        as_stored: bool,
        mut post_body: Option<String>,
        if_none_match: Option<&str>,
        if_modified_since: Option<&str>,
        cookie_header: Option<&str>,
    ) -> Result<(Url, reqwest::Response, Vec<(String, String)>), Failure> {
        let mut url = first.clone();
        let initial_origin = (first.scheme().to_string(), first.host_str().map(str::to_string), first.port_or_known_default());
        let mut set_cookies = Vec::new();
        for hop in 0..=self.limits.max_redirects {
            self.policy.check_url(&url)?;
            let mut request = if let Some(body) = &post_body {
                self.http
                    .post(url.clone())
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(body.clone())
            } else {
                self.http.get(url.clone())
            };
            request = request
                .header(header::ACCEPT, ACCEPT)
                .header(header::ACCEPT_LANGUAGE, ACCEPT_LANGUAGE);
            if as_stored {
                // No decompression: a .gz file must arrive as the .gz file.
                request = request.header(header::ACCEPT_ENCODING, "identity");
            }
            if let Some(cookies) = cookie_header {
                let same_origin = (url.scheme(), url.host_str(), url.port_or_known_default())
                    == (initial_origin.0.as_str(), initial_origin.1.as_deref(), initial_origin.2);
                if same_origin && !cookies.is_empty() {
                    request = request.header(header::COOKIE, cookies);
                }
            }
            if hop == 0 && post_body.is_none() {
                if let Some(etag) = if_none_match {
                    request = request.header(header::IF_NONE_MATCH, etag);
                }
                if let Some(lm) = if_modified_since {
                    request = request.header(header::IF_MODIFIED_SINCE, lm);
                }
            }
            let response = request.send().await.map_err(describe)?;
            for hv in response.headers().get_all(header::SET_COOKIE) {
                if let Ok(s) = hv.to_str() {
                    set_cookies.push((url.to_string(), s.to_string()));
                }
            }
            let status = response.status().as_u16();

            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hop == self.limits.max_redirects {
                    break;
                }
                let target = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| url.join(v).ok())
                    .ok_or_else(|| Failure::new(Status::HttpError, format!("HTTP {status} without a usable Location")))?;
                if matches!(status, 301 | 302 | 303) {
                    post_body = None;
                }
                url = target;
                continue;
            }

            return Ok((url, response, set_cookies));
        }
        Err(Failure::new(
            Status::BlockedByPolicy,
            format!("{BLOCKED}: more than {} redirects", self.limits.max_redirects),
        ))
    }

    async fn follow(
        &self,
        first: &Url,
        post_body: Option<String>,
        if_none_match: Option<&str>,
        if_modified_since: Option<&str>,
        cookie_header: Option<&str>,
    ) -> Result<Page, Failure> {
        // Try HTTP/3 over QUIC for HTTPS GET when explicitly enabled or advertised via Alt-Svc.
        // On QUIC/UDP failure (e.g. blocked UDP), remember and fall back transparently to HTTP/2.
        if post_body.is_none() && first.scheme() == "https" {
            let origin = first.origin().ascii_serialization();
            let advertised = self.alt_svc.lock().ok().and_then(|m| m.get(&origin).copied());
            let h3_port = match advertised {
                Some(Some(p)) => Some(Some(p)),
                Some(None) => None, // Previously failed UDP/QUIC for this origin.
                None if self.http3 => Some(None),
                None => None,
            };
            if let Some(port_override) = h3_port {
                match h3::get_h3(
                    first,
                    port_override,
                    self.policy,
                    &self.limits,
                    &self.user_agent,
                    cookie_header,
                    if_none_match,
                    if_modified_since,
                )
                .await
                {
                    Ok(resp) if !(300..400).contains(&resp.status) || resp.status == 304 => {
                        return self.page_from_h3(first.clone(), resp);
                    }
                    Ok(_) => {
                        // Redirect: let the HTTP/2 follower handle the redirect chain cleanly.
                    }
                    Err(f) if f.status == Status::BlockedByPolicy => {
                        return Err(f);
                    }
                    Err(_) => {
                        if let Ok(mut map) = self.alt_svc.lock() {
                            map.insert(origin, None);
                        }
                    }
                }
            }
        }

        let (url, mut response, set_cookies) = self
            .open(first, false, post_body, if_none_match, if_modified_since, cookie_header)
            .await?;
        if url.scheme() == "https" {
            if let Some(alt_hdr) = header_raw(&response, header::ALT_SVC) {
                if let Some(port) = h3::parse_alt_svc_h3(&alt_hdr) {
                    if let Ok(mut map) = self.alt_svc.lock() {
                        map.entry(url.origin().ascii_serialization()).or_insert(Some(port));
                    }
                }
            }
        }
        let status = response.status().as_u16();
        let full_type = header_text(&response, header::CONTENT_TYPE);
        let cache_control = header_text(&response, header::CACHE_CONTROL);
        let no_store = cache_control.contains("no-store");
        let max_age = parse_max_age(&cache_control);
        let etag = header_raw(&response, header::ETAG);
        let last_modified = header_raw(&response, header::LAST_MODIFIED);
        let vary = header_raw(&response, header::VARY);
        let retry_after = header_text(&response, header::RETRY_AFTER).trim().parse().ok();
        let content_type = full_type.split(';').next().unwrap_or("").trim().to_string();

        if status == 304 {
            return Ok(Page {
                final_url: url,
                status,
                body: String::new(),
                raw_bytes: Vec::new(),
                content_type,
                no_store,
                retry_after,
                etag,
                last_modified,
                max_age,
                vary,
                set_cookies,
            });
        }

        let maybe_pdf = content_type == "application/pdf"
            || (status < 400 && (content_type.is_empty() || content_type == "application/octet-stream"));
        let textual = content_type.is_empty()
            || content_type.starts_with("text/")
            || ["json", "xml", "xhtml", "javascript"].iter().any(|k| content_type.contains(k));
        if !textual && !maybe_pdf && status < 400 {
            return Err(Failure::new(
                Status::UnsupportedContent,
                format!("content type {content_type} is not read by this version"),
            ));
        }

        // Content-Length counts transferred bytes; the loop below counts decoded ones.
        if response.content_length().is_some_and(|n| n > self.limits.max_bytes as u64) {
            return Err(self.too_big());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            if chunk.len() > self.limits.max_bytes - bytes.len() {
                return Err(self.too_big());
            }
            bytes.extend_from_slice(&chunk);
        }

        let is_pdf = content_type == "application/pdf"
            || (maybe_pdf && bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-"));
        if !textual && !is_pdf && status < 400 {
            return Err(Failure::new(
                Status::UnsupportedContent,
                format!("content type {content_type} is not read by this version"),
            ));
        }

        let (body, raw_bytes, content_type) = if is_pdf && status < 400 {
            (String::new(), bytes, "application/pdf".to_string())
        } else {
            (decode(&bytes, &full_type), Vec::new(), content_type)
        };

        Ok(Page {
            final_url: url,
            status,
            body,
            raw_bytes,
            content_type,
            no_store,
            retry_after,
            etag,
            last_modified,
            max_age,
            vary,
            set_cookies,
        })
    }

    fn page_from_h3(&self, url: Url, resp: h3::H3Response) -> Result<Page, Failure> {
        let status = resp.status;
        let full_type = resp.full_content_type;
        let no_store = resp.cache_control.contains("no-store");
        let max_age = parse_max_age(&resp.cache_control);
        let content_type = full_type.split(';').next().unwrap_or("").trim().to_string();
        if status == 304 {
            return Ok(Page {
                final_url: url,
                status,
                body: String::new(),
                raw_bytes: Vec::new(),
                content_type,
                no_store,
                retry_after: resp.retry_after,
                etag: resp.etag,
                last_modified: resp.last_modified,
                max_age,
                vary: resp.vary,
                set_cookies: resp.set_cookies,
            });
        }
        let maybe_pdf = content_type == "application/pdf"
            || (status < 400 && (content_type.is_empty() || content_type == "application/octet-stream"));
        let textual = content_type.is_empty()
            || content_type.starts_with("text/")
            || ["json", "xml", "xhtml", "javascript"].iter().any(|k| content_type.contains(k));
        let is_pdf = content_type == "application/pdf"
            || (maybe_pdf && resp.body[..resp.body.len().min(1024)].windows(5).any(|w| w == b"%PDF-"));
        if !textual && !is_pdf && status < 400 {
            return Err(Failure::new(
                Status::UnsupportedContent,
                format!("content type {content_type} is not read by this version"),
            ));
        }
        let (body, raw_bytes, content_type) = if is_pdf && status < 400 {
            (String::new(), resp.body, "application/pdf".to_string())
        } else {
            (decode(&resp.body, &full_type), Vec::new(), content_type)
        };
        Ok(Page {
            final_url: url,
            status,
            body,
            raw_bytes,
            content_type,
            no_store,
            retry_after: resp.retry_after,
            etag: resp.etag,
            last_modified: resp.last_modified,
            max_age,
            vary: resp.vary,
            set_cookies: resp.set_cookies,
        })
    }
}

fn header_raw(response: &reqwest::Response, name: header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_max_age(cache_control: &str) -> Option<u64> {
    if cache_control.contains("no-cache") {
        return Some(0);
    }
    for part in cache_control.split(',') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("max-age=") {
            let digits = rest.trim_matches('"');
            if let Ok(secs) = digits.parse::<u64>() {
                return Some(secs);
            }
        }
    }
    None
}

fn header_text(response: &reqwest::Response, name: header::HeaderName) -> String {
    response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase()
}

/// Charset from the byte order mark, else the header, else the first `charset=` in the
/// document head, else UTF-8.
fn decode(bytes: &[u8], content_type: &str) -> String {
    fn label_after(text: &str) -> Option<&str> {
        let rest = &text[text.find("charset=")? + "charset=".len()..];
        let rest = rest.trim_start_matches(['"', '\'', ' ']);
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "-_:".contains(c))).unwrap_or(rest.len());
        Some(&rest[..end])
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let encoding = label_after(content_type)
        .or_else(|| label_after(&head))
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

fn describe(error: reqwest::Error) -> Failure {
    let mut chain = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(next) = source {
        chain.push_str(": ");
        chain.push_str(&next.to_string());
        source = next.source();
    }
    if let Some(at) = chain.find(BLOCKED) {
        return Failure::new(Status::BlockedByPolicy, &chain[at..]);
    }
    let status = if error.is_timeout() { Status::Timeout } else { Status::NetworkError };
    let mut failure = Failure::new(status, chain);
    if failure.detail.contains("certificate") {
        // A bad certificate does not become good by trying again, and is never skipped.
        failure.status = Status::AccessDenied;
        failure.detail = format!("TLS certificate rejected: {}", failure.detail);
    }
    failure
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    /// A loopback server that answers each connection with the next canned response.
    fn serve(responses: Vec<String>) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let _ = stream.read(&mut [0u8; 4096]);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        url
    }

    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    fn run(client: &Client, url: &Url) -> Result<Page, Failure> {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(client.get(url))
    }

    fn client(allow_private: bool, limits: Limits) -> Client {
        Client::new(Policy { allow_private }, limits, DEFAULT_USER_AGENT).unwrap()
    }

    #[test]
    fn loopback_is_refused_by_default() {
        let url = serve(vec![ok("hi")]);
        let failure = run(&client(false, Limits::default()), &url).unwrap_err();
        assert_eq!(failure.status, Status::BlockedByPolicy);
        assert_eq!(run(&client(true, Limits::default()), &url).unwrap().body, "hi");
    }

    #[test]
    fn redirects_are_rechecked_and_counted() {
        let url = serve(vec![redirect("file:///etc/passwd")]);
        let failure = run(&client(true, Limits::default()), &url).unwrap_err();
        assert_eq!(failure.status, Status::BlockedByPolicy);

        let url = serve(vec![redirect("/again"), redirect("/again")]);
        let limits = Limits { max_redirects: 1, ..Limits::default() };
        assert!(run(&client(true, limits), &url).unwrap_err().detail.contains("redirects"));
    }

    #[test]
    fn size_and_time_are_limited() {
        let url = serve(vec![ok(&"x".repeat(100))]);
        let limits = Limits { max_bytes: 10, ..Limits::default() };
        assert_eq!(run(&client(true, limits), &url).unwrap_err().status, Status::BlockedByPolicy);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap(); // never answers
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let limits = Limits { deadline: Duration::from_millis(300), ..Limits::default() };
        assert_eq!(run(&client(true, limits), &url).unwrap_err().status, Status::Timeout);
    }

    #[test]
    fn a_download_never_overwrites_and_leaves_no_partial_file() {
        let dir = std::env::temp_dir().join(format!("gorilla-web-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file.bin");
        let get = |url: &Url, limits: Limits| {
            let client = client(true, limits);
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(client.download(url, &path))
        };
        let small = Limits { max_bytes: 2, ..Limits::default() };
        assert_eq!(get(&serve(vec![ok("abc")]), small).unwrap_err().status, Status::BlockedByPolicy);
        assert!(!path.exists());
        let done = get(&serve(vec![ok("abc")]), Limits::default()).unwrap();
        assert_eq!(done.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(get(&serve(vec![ok("xyz")]), Limits::default()).unwrap_err().status, Status::InvalidRequest);
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn declared_charset_is_used() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=windows-1252"), "caf\u{e9}");
        assert_eq!(decode(b"<meta charset=\"iso-8859-2\">\xba", "text/html"), "<meta charset=\"iso-8859-2\">\u{15f}");
    }

    #[test]
    fn post_form_and_cookies_work_through_policy() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/submit", listener.local_addr().unwrap())).unwrap();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let body = if req.starts_with("POST /submit") && req.contains("q=hello+world") && req.contains("cookie: sid=1") {
                "matched"
            } else if req.starts_with("POST /submit") && req.contains("q=hello+world") && req.to_ascii_lowercase().contains("cookie: sid=1") {
                "matched"
            } else {
                "miss"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: next=ok; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        });
        let c = client(true, Limits::default());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let page = rt
            .block_on(c.post_form(&url, &[("q".into(), "hello world".into())], Some("sid=1")))
            .unwrap();
        assert_eq!(page.body, "matched");
        assert_eq!(page.set_cookies.len(), 1);
        assert!(page.set_cookies[0].1.starts_with("next=ok"));
    }
}
