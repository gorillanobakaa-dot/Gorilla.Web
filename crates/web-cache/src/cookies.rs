//! Local SQLite cookie jar (off by default; stays on this computer; erasable).

use std::path::Path;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use url::Url;

const MAX_COOKIES: usize = 2000;
const MAX_COOKIE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieStats {
    pub path: String,
    pub cookies: u64,
    pub domains: u64,
}

pub fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cookies (
             domain TEXT NOT NULL,
             path TEXT NOT NULL,
             name TEXT NOT NULL,
             value TEXT NOT NULL,
             secure INTEGER NOT NULL,
             http_only INTEGER NOT NULL,
             same_site TEXT NOT NULL,
             expires_unix INTEGER,
             host_only INTEGER NOT NULL,
             updated_unix INTEGER NOT NULL,
             PRIMARY KEY (domain, path, name)
         );
         CREATE INDEX IF NOT EXISTS idx_cookies_domain ON cookies (domain);",
    )
    .map_err(|e| format!("cannot initialize cookies schema: {e}"))
}

fn default_path(url: &Url) -> String {
    let p = url.path();
    if !p.starts_with('/') {
        return "/".into();
    }
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(idx) => p[..idx].to_string(),
    }
}

fn domain_matches(host: &str, cookie_domain: &str, host_only: bool) -> bool {
    if host_only {
        return host == cookie_domain;
    }
    if host == cookie_domain {
        return true;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    host.len() > cookie_domain.len()
        && host.ends_with(cookie_domain)
        && host.as_bytes()[host.len() - cookie_domain.len() - 1] == b'.'
}

fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if req_path == cookie_path {
        return true;
    }
    if req_path.starts_with(cookie_path) {
        return cookie_path.ends_with('/') || req_path.as_bytes().get(cookie_path.len()) == Some(&b'/');
    }
    false
}

/// Parses an RFC 1123 / IMF-fixdate string (e.g. `Wed, 21 Oct 2026 07:28:00 GMT`) to Unix seconds.
fn parse_http_date(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let after_day = s.split_once(',').map_or(s, |(_, r)| r.trim());
    let parts: Vec<&str> = after_day.split_whitespace().collect();
    if parts.len() < 4 {
        return None;
    }
    let day: i64 = parts[0].parse().ok()?;
    let month: i64 = match parts[1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[2].parse().ok()?;
    let time_parts: Vec<&str> = parts[3].split(':').collect();
    if time_parts.len() != 3 {
        return None;
    }
    let hour: i64 = time_parts[0].parse().ok()?;
    let min: i64 = time_parts[1].parse().ok()?;
    let sec: i64 = time_parts[2].parse().ok()?;
    if !(1..=31).contains(&day) || !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=60).contains(&sec) {
        return None;
    }
    // Howard Hinnant's civil-from-days inverse.
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = days * 86_400 + hour * 3600 + min * 60 + sec;
    u64::try_from(total).ok()
}

/// Parses one `Set-Cookie` header and stores or deletes the cookie in SQLite.
pub fn store_set_cookie(conn: &Connection, header: &str, request_url: &Url, now: u64) -> Result<(), String> {
    if header.len() > MAX_COOKIE_BYTES {
        return Ok(());
    }
    let Some(req_host) = request_url.host_str().map(|h| h.to_ascii_lowercase()) else {
        return Ok(());
    };
    let mut parts = header.split(';');
    let Some(first) = parts.next() else { return Ok(()) };
    let Some((raw_name, raw_val)) = first.split_once('=') else {
        return Ok(());
    };
    let name = raw_name.trim();
    let value = raw_val.trim();
    if name.is_empty() || name.contains(char::is_whitespace) || value.contains(['\r', '\n']) {
        return Ok(());
    }

    let mut domain = req_host.clone();
    let mut host_only = true;
    let mut path = default_path(request_url);
    let mut secure = false;
    let mut http_only = false;
    let mut same_site = "lax".to_string();
    let mut expires_unix: Option<u64> = None;
    let mut delete_now = false;

    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        let (k, v) = attr.split_once('=').map_or((attr, ""), |(k, v)| (k.trim(), v.trim()));
        match k.to_ascii_lowercase().as_str() {
            "domain" => {
                let d = v.trim_start_matches('.').to_ascii_lowercase();
                if d.is_empty() || (!d.contains('.') && d != "localhost") {
                    return Ok(());
                }
                if !domain_matches(&req_host, &d, false) {
                    return Ok(());
                }
                domain = d;
                host_only = false;
            }
            "path" if v.starts_with('/') => {
                path = v.to_string();
            }
            "secure" => secure = true,
            "httponly" => http_only = true,
            "samesite" => {
                let low = v.to_ascii_lowercase();
                if matches!(low.as_str(), "strict" | "lax" | "none") {
                    same_site = low;
                }
            }
            "max-age" => {
                if let Ok(secs) = v.parse::<i64>() {
                    if secs <= 0 {
                        delete_now = true;
                    } else {
                        expires_unix = Some(now.saturating_add(secs as u64));
                    }
                }
            }
            "expires" => {
                if expires_unix.is_none() && !delete_now {
                    if let Some(ts) = parse_http_date(v) {
                        if ts <= now {
                            delete_now = true;
                        } else {
                            expires_unix = Some(ts);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if delete_now {
        conn.execute(
            "DELETE FROM cookies WHERE domain = ?1 AND path = ?2 AND name = ?3",
            params![domain, path, name],
        )
        .map_err(|e| format!("cannot delete cookie: {e}"))?;
        return Ok(());
    }

    conn.execute(
        "INSERT OR REPLACE INTO cookies
         (domain, path, name, value, secure, http_only, same_site, expires_unix, host_only, updated_unix)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            domain,
            path,
            name,
            value,
            i64::from(secure),
            i64::from(http_only),
            same_site,
            expires_unix.map(|e| e as i64),
            i64::from(host_only),
            now as i64,
        ],
    )
    .map_err(|e| format!("cannot store cookie: {e}"))?;

    // Cap total cookies to keep storage bounded.
    let _ = conn.execute(
        "DELETE FROM cookies WHERE rowid IN (
             SELECT rowid FROM cookies ORDER BY updated_unix DESC LIMIT -1 OFFSET ?1
         )",
        params![MAX_COOKIES as i64],
    );
    Ok(())
}

/// Builds the `Cookie` header value for `url`, or `None` if no cookies match.
pub fn cookie_header(conn: &Connection, url: &Url, now: u64) -> Option<String> {
    let host = url.host_str()?.to_ascii_lowercase();
    let req_path = url.path();
    let is_https = url.scheme() == "https";
    let _ = conn.execute(
        "DELETE FROM cookies WHERE expires_unix IS NOT NULL AND expires_unix <= ?1",
        params![now as i64],
    );

    let mut stmt = conn
        .prepare(
            "SELECT domain, path, name, value, secure, host_only
             FROM cookies
             ORDER BY length(path) DESC, updated_unix ASC",
        )
        .ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)? != 0,
                row.get::<_, i64>(5)? != 0,
            ))
        })
        .ok()?;

    let mut pairs = Vec::new();
    for (domain, path, name, value, secure, host_only) in rows.flatten() {
        if secure && !is_https {
            continue;
        }
        if !domain_matches(&host, &domain, host_only) {
            continue;
        }
        if !path_matches(req_path, &path) {
            continue;
        }
        pairs.push(format!("{name}={value}"));
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

pub fn stats(conn: &Connection, db_path: &Path, now: u64) -> Result<CookieStats, String> {
    let _ = conn.execute(
        "DELETE FROM cookies WHERE expires_unix IS NOT NULL AND expires_unix <= ?1",
        params![now as i64],
    );
    let (cookies, domains): (i64, i64) = conn
        .query_row("SELECT COUNT(*), COUNT(DISTINCT domain) FROM cookies", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map_err(|e| format!("cannot query cookie stats: {e}"))?;
    Ok(CookieStats {
        path: db_path.display().to_string(),
        cookies: cookies.max(0) as u64,
        domains: domains.max(0) as u64,
    })
}

pub fn clear(conn: &Connection, site: Option<&str>) -> Result<usize, String> {
    let removed = match site.map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|s| !s.is_empty()) {
        Some(host) => {
            let sub = format!("%.{}", host);
            conn.execute("DELETE FROM cookies WHERE domain = ?1 OR domain LIKE ?2", params![host, sub])
                .map_err(|e| format!("cannot clear cookies for {host}: {e}"))?
        }
        None => conn.execute("DELETE FROM cookies", []).map_err(|e| format!("cannot clear cookies: {e}"))?,
    };
    Ok(removed)
}
