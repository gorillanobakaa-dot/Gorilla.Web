//! HTTP/3 over QUIC (`h3` ALPN) using `quinn` + `h3` + `h3-quinn` on the same `rustls` + `ring`
//! + Mozilla `webpki-roots` trust store as the HTTP/2 client (no `aws-lc-rs`, works with `musl`
//! and `+crt-static`).

use std::net::SocketAddr;
use std::sync::Arc;

use bytes::Buf;
use url::Url;
use web_policy::{Failure, Policy, Status};

use crate::{ACCEPT, ACCEPT_LANGUAGE, Limits};

/// Parses an RFC 7838 `Alt-Svc` header value and returns the advertised HTTP/3 UDP port if any.
/// Examples:
/// - `h3=":443"; ma=2592000` -> `Some(443)`
/// - `h2=":443", h3=":8443"; ma=3600` -> `Some(8443)`
/// - `clear` -> `None`
pub fn parse_alt_svc_h3(header: &str) -> Option<u16> {
    let trimmed = header.trim();
    if trimmed.eq_ignore_ascii_case("clear") {
        return None;
    }
    for entry in trimmed.split(',') {
        let first = entry.split(';').next()?.trim();
        let Some((proto, authority)) = first.split_once('=') else {
            continue;
        };
        if !proto.trim().eq_ignore_ascii_case("h3") {
            continue;
        }
        let unquoted = authority.trim().trim_matches('"');
        // Authority is `":port"` (same host) or `"host:port"`. Only accept same-host `":port"`
        // to avoid cross-origin Alt-Svc redirection.
        if let Some(port_str) = unquoted.strip_prefix(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                if port > 0 {
                    return Some(port);
                }
            }
        }
    }
    None
}

pub struct H3Response {
    pub status: u16,
    pub full_content_type: String,
    pub cache_control: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub vary: Option<String>,
    pub retry_after: Option<u64>,
    pub set_cookies: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Performs a single HTTP/3 GET request over QUIC (`h3` ALPN) to an `https://` URL,
/// enforcing the same SSRF `Policy`, timeouts, byte cap, and Mozilla roots.
#[allow(clippy::too_many_arguments)]
pub async fn get_h3(
    url: &Url,
    port_override: Option<u16>,
    policy: Policy,
    limits: &Limits,
    user_agent: &str,
    cookie_header: Option<&str>,
    if_none_match: Option<&str>,
    if_modified_since: Option<&str>,
) -> Result<H3Response, Failure> {
    policy.check_url(url)?;
    if url.scheme() != "https" {
        return Err(Failure::new(Status::InvalidRequest, "HTTP/3 requires https://"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| Failure::new(Status::InvalidRequest, "URL has no host"))?;
    let port = port_override.or_else(|| url.port_or_known_default()).unwrap_or(443);

    // DNS lookup + SSRF check on every returned IP (same rebinding protection as Guarded).
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("DNS lookup failed: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(Failure::new(Status::NetworkError, "DNS returned no addresses"));
    }
    for addr in &addrs {
        policy.check_ip(addr.ip())?;
    }
    let target = addrs[0];

    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| Failure::new(Status::InvalidRequest, e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];

    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
        .map_err(|e| Failure::new(Status::NetworkError, format!("QUIC TLS config: {e}")))?;
    let client_config = quinn::ClientConfig::new(Arc::new(quic_crypto));

    let bind_addr: SocketAddr = if target.is_ipv6() {
        "[::]:0".parse().expect("static v6")
    } else {
        "0.0.0.0:0".parse().expect("static v4")
    };
    let mut endpoint = quinn::Endpoint::client(bind_addr)
        .map_err(|e| Failure::new(Status::NetworkError, format!("UDP bind failed: {e}")))?;
    endpoint.set_default_client_config(client_config);

    let connecting = endpoint
        .connect(target, host)
        .map_err(|e| Failure::new(Status::NetworkError, format!("QUIC connect: {e}")))?;
    let conn = tokio::time::timeout(limits.connect_timeout, connecting)
        .await
        .map_err(|_| Failure::new(Status::Timeout, "HTTP/3 connect timed out"))?
        .map_err(|e| Failure::new(Status::NetworkError, format!("QUIC handshake: {e}")))?;

    let (mut driver, mut send_request) = h3::client::new(h3_quinn::Connection::new(conn))
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("HTTP/3 init: {e}")))?;
    let drive = tokio::spawn(async move {
        let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });

    let mut builder = http::Request::builder()
        .method(http::Method::GET)
        .uri(url.as_str())
        .header(http::header::USER_AGENT, user_agent)
        .header(http::header::ACCEPT, ACCEPT)
        .header(http::header::ACCEPT_LANGUAGE, ACCEPT_LANGUAGE);
    if let Some(cookie) = cookie_header {
        builder = builder.header(http::header::COOKIE, cookie);
    }
    if let Some(etag) = if_none_match {
        builder = builder.header(http::header::IF_NONE_MATCH, etag);
    }
    if let Some(since) = if_modified_since {
        builder = builder.header(http::header::IF_MODIFIED_SINCE, since);
    }
    let req = builder
        .body(())
        .map_err(|e| Failure::new(Status::InvalidRequest, format!("HTTP/3 request: {e}")))?;

    let mut stream = send_request
        .send_request(req)
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("HTTP/3 send: {e}")))?;
    stream
        .finish()
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("HTTP/3 finish: {e}")))?;

    let resp = stream
        .recv_response()
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("HTTP/3 response: {e}")))?;
    let status = resp.status().as_u16();
    let headers = resp.headers();

    let h_lower = |name: http::header::HeaderName| -> String {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let h_raw = |name: http::header::HeaderName| -> Option<String> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let full_content_type = h_lower(http::header::CONTENT_TYPE);
    let cache_control = h_lower(http::header::CACHE_CONTROL);
    let etag = h_raw(http::header::ETAG);
    let last_modified = h_raw(http::header::LAST_MODIFIED);
    let vary = h_raw(http::header::VARY);
    let retry_after = h_lower(http::header::RETRY_AFTER).trim().parse().ok();
    let set_cookies: Vec<(String, String)> = headers
        .get_all(http::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|s| (url.to_string(), s.to_string()))
        .collect();

    let mut body = Vec::new();
    while let Some(mut chunk) = stream
        .recv_data()
        .await
        .map_err(|e| Failure::new(Status::NetworkError, format!("HTTP/3 body: {e}")))?
    {
        let remaining = chunk.remaining();
        if remaining > limits.max_bytes.saturating_sub(body.len()) {
            drive.abort();
            return Err(Failure::new(
                Status::BlockedByPolicy,
                format!("response exceeds {} bytes", limits.max_bytes),
            ));
        }
        while chunk.has_remaining() {
            let slice = chunk.chunk();
            body.extend_from_slice(slice);
            let n = slice.len();
            chunk.advance(n);
        }
    }

    drive.abort();
    endpoint.close(0u32.into(), b"done");

    Ok(H3Response {
        status,
        full_content_type,
        cache_control,
        etag,
        last_modified,
        vary,
        retry_after,
        set_cookies,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alt_svc_h3_headers() {
        assert_eq!(parse_alt_svc_h3(r#"h3=":443"; ma=2592000"#), Some(443));
        assert_eq!(parse_alt_svc_h3(r#"h2=":443", h3=":8443"; ma=3600"#), Some(8443));
        assert_eq!(parse_alt_svc_h3("clear"), None);
        assert_eq!(parse_alt_svc_h3(r#"h2=":443"; ma=3600"#), None);
        // Cross-origin Alt-Svc is ignored for safety.
        assert_eq!(parse_alt_svc_h3(r#"h3="evil.example:443"; ma=3600"#), None);
    }

    #[test]
    fn h3_ssrf_policy_blocks_loopback() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = Url::parse("https://127.0.0.1:443/").unwrap();
        let err = rt
            .block_on(get_h3(&url, None, Policy { allow_private: false }, &Limits::default(), "test", None, None, None))
            .err()
            .expect("must block loopback");
        assert_eq!(err.status, Status::BlockedByPolicy);
    }
}
