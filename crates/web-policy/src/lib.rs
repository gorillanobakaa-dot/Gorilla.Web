//! Status codes and the one place that decides which URLs and addresses may be contacted.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

/// Stable result codes. The first block is the plan's list (Stage 11); the last four are
/// additions the plan has no code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Partial,
    JsRequired,
    UnsupportedApi,
    AccessDenied,
    CaptchaRequired,
    RateLimited,
    ProviderAuthRequired,
    Timeout,
    BlockedByPolicy,
    TokenizerUnavailable,
    BudgetTooSmall,
    OfflineMiss,
    Stale,
    // Additions.
    NetworkError,
    HttpError,
    UnsupportedContent,
    InvalidRequest,
}

impl Status {
    pub fn code(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Partial => "PARTIAL",
            Status::JsRequired => "JS_REQUIRED",
            Status::UnsupportedApi => "UNSUPPORTED_API",
            Status::AccessDenied => "ACCESS_DENIED",
            Status::CaptchaRequired => "CAPTCHA_REQUIRED",
            Status::RateLimited => "RATE_LIMITED",
            Status::ProviderAuthRequired => "PROVIDER_AUTH_REQUIRED",
            Status::Timeout => "TIMEOUT",
            Status::BlockedByPolicy => "BLOCKED_BY_POLICY",
            Status::TokenizerUnavailable => "TOKENIZER_UNAVAILABLE",
            Status::BudgetTooSmall => "BUDGET_TOO_SMALL",
            Status::OfflineMiss => "OFFLINE_MISS",
            Status::Stale => "STALE",
            Status::NetworkError => "NETWORK_ERROR",
            Status::HttpError => "HTTP_ERROR",
            Status::UnsupportedContent => "UNSUPPORTED_CONTENT",
            Status::InvalidRequest => "INVALID_REQUEST",
        }
    }

    /// Whether the same request may succeed later without any change. Never true for a
    /// refusal or a challenge.
    pub fn retryable(self) -> bool {
        matches!(self, Status::Timeout | Status::RateLimited | Status::NetworkError)
    }
}

/// A request that did not produce content.
#[derive(Debug, Clone)]
pub struct Failure {
    pub status: Status,
    pub detail: String,
    pub retry_after: Option<u64>,
}

impl Failure {
    pub fn new(status: Status, detail: impl Into<String>) -> Self {
        Failure { status, detail: detail.into(), retry_after: None }
    }
}

/// Marker at the start of every policy refusal, so it survives being wrapped by an
/// HTTP library's error types.
pub const BLOCKED: &str = "blocked by policy";

#[derive(Debug, Clone, Copy, Default)]
pub struct Policy {
    /// Off by default. Allows loopback, private and other restricted addresses.
    pub allow_private: bool,
}

impl Policy {
    /// Checked for the first URL and again for every redirect target.
    pub fn check_url(&self, url: &Url) -> Result<(), Failure> {
        let block = |why: String| Err(Failure::new(Status::BlockedByPolicy, format!("{BLOCKED}: {why}")));
        if !matches!(url.scheme(), "http" | "https") {
            return block(format!("scheme {} is not http or https", url.scheme()));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return block("URL carries credentials".into());
        }
        let ip = match url.host() {
            None => return block("URL has no host".into()),
            Some(Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            Some(Host::Domain(name)) => {
                let name = name.trim_end_matches('.').to_ascii_lowercase();
                if !self.allow_private && (name == "localhost" || name.ends_with(".localhost")) {
                    return block(format!("{name} is a loopback name"));
                }
                None
            }
        };
        // Address literals never reach the resolver, so they are checked here.
        if let Some(ip) = ip {
            self.check_ip(ip)?;
        }
        Ok(())
    }

    /// Checked for every DNS answer; the connection uses only checked answers.
    pub fn check_ip(&self, ip: IpAddr) -> Result<(), Failure> {
        if !self.allow_private && is_restricted(ip) {
            return Err(Failure::new(
                Status::BlockedByPolicy,
                format!("{BLOCKED}: {ip} is a loopback, private or otherwise restricted address"),
            ));
        }
        Ok(())
    }
}

pub fn is_restricted(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => restricted_v4(v4),
        IpAddr::V6(v6) => restricted_v6(v6),
    }
}

fn restricted_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0
        || a == 10
        || a == 127
        || a >= 224 // multicast, reserved, broadcast
        || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT
        || (a == 169 && b == 254)
        || (a == 172 && (16..32).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
}

fn restricted_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let embedded = |hi: u16, lo: u16| {
        Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8)
    };
    // IPv4-mapped and NAT64 addresses are judged by the IPv4 address inside.
    if s[..5] == [0, 0, 0, 0, 0] && s[5] == 0xffff {
        return restricted_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return restricted_v4(embedded(s[6], s[7]));
    }
    // Everything outside global unicast (loopback, unspecified, ULA, link-local, multicast).
    if s[0] & 0xe000 != 0x2000 {
        return true;
    }
    if s[0] == 0x2002 {
        return restricted_v4(embedded(s[1], s[2])); // 6to4
    }
    s[0] == 0x2001 && (s[1] == 0 || s[1] == 0x0db8) // Teredo, documentation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_addresses_are_refused() {
        for ip in [
            "127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1",
            "0.0.0.0", "224.0.0.1", "255.255.255.255", "::1", "::", "fe80::1", "fc00::1", "ff02::1",
            "::ffff:127.0.0.1", "64:ff9b::a00:1", "2002:7f00:1::",
        ] {
            assert!(is_restricted(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(!is_restricted(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn urls_are_checked() {
        let p = Policy::default();
        for u in [
            "file:///etc/passwd", "ftp://example.com/", "http://localhost/", "http://a.localhost./",
            "http://127.1/", "http://0x7f.0.0.1/", "http://2130706433/", "http://[::1]/",
        ] {
            assert!(p.check_url(&Url::parse(u).unwrap()).is_err(), "{u}");
        }
        let mut signed_in = Url::parse("https://example.com/").unwrap();
        signed_in.set_username("name").unwrap();
        assert!(p.check_url(&signed_in).is_err());
        assert!(p.check_url(&Url::parse("https://example.com/").unwrap()).is_ok());
        let open = Policy { allow_private: true };
        assert!(open.check_url(&Url::parse("http://127.0.0.1:8000/").unwrap()).is_ok());
    }
}
