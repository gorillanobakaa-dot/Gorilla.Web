//! Persistent SQLite cache and FTS5 local index (Stage 7 & Stage 10).
//!
//! Stores normalized document snapshots, HTTP freshness validators (ETag, Last-Modified,
//! Cache-Control max-age, Vary), and an FTS5 block index for offline `--provider local` search.
//! Never stores `no-store` responses (enforced by caller).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use url::Url;

pub mod cookies;
pub use cookies::CookieStats;

/// Maximum cached snapshots kept before LRU eviction.
pub const MAX_ENTRIES: usize = 2000;
/// Maximum total stored document bytes before LRU eviction (512 MiB).
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// Default freshness TTL when the origin sent no `Cache-Control: max-age=...` (1 hour).
pub const DEFAULT_TTL_SECS: u64 = 3600;

#[derive(Debug, Clone)]
pub struct SnapshotInput<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub title: &'a str,
    pub retrieved_at: &'a str,
    pub fetched_unix: u64,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
    pub max_age: Option<u64>,
    pub vary: Option<&'a str>,
    pub user_agent: &'a str,
    pub js_mode: &'a str,
    pub doc_json: &'a str,
}

#[derive(Debug, Clone)]
pub struct CachedSnapshot {
    pub id: String,
    pub url: String,
    pub host: String,
    pub title: String,
    pub retrieved_at: String,
    pub fetched_unix: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub max_age: Option<u64>,
    pub vary: Option<String>,
    pub doc_json: String,
}

impl CachedSnapshot {
    /// True when the snapshot is still within its `max-age` (or `default_ttl` if none was sent).
    pub fn is_fresh(&self, now_unix: u64, default_ttl: u64) -> bool {
        let ttl = self.max_age.unwrap_or(default_ttl);
        if ttl == 0 {
            return false;
        }
        now_unix.saturating_sub(self.fetched_unix) <= ttl
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub path: String,
    pub entries: u64,
    pub hosts: u64,
    pub total_bytes: u64,
    pub db_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHit {
    pub id: String,
    pub title: String,
    pub url: String,
    pub site: String,
    pub snippet: String,
}

pub struct Cache {
    dir: PathBuf,
    db_path: PathBuf,
    conn: Connection,
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn host_of(raw_url: &str) -> String {
    Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// Turn arbitrary user query text into a safe FTS5 MATCH expression.
fn fts_query(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|w| w.trim_matches('-'))
        .filter(|w| w.len() >= 2)
        .take(16)
        .map(|w| format!("\"{}\"", w.replace('"', "")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

impl Cache {
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create cache dir: {e}"))?;
        let db_path = dir.join("cache.sqlite");
        let conn = Connection::open(&db_path).map_err(|e| format!("cannot open cache db: {e}"))?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS snapshots (
                 id TEXT PRIMARY KEY,
                 url TEXT NOT NULL,
                 host TEXT NOT NULL,
                 title TEXT NOT NULL,
                 retrieved_at TEXT NOT NULL,
                 fetched_unix INTEGER NOT NULL,
                 etag TEXT,
                 last_modified TEXT,
                 max_age INTEGER,
                 vary TEXT,
                 user_agent TEXT NOT NULL,
                 js_mode TEXT NOT NULL,
                 doc_json TEXT NOT NULL,
                 bytes INTEGER NOT NULL,
                 last_accessed INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_snapshots_lookup
                 ON snapshots (url, user_agent, js_mode, fetched_unix DESC);
             CREATE INDEX IF NOT EXISTS idx_snapshots_host
                 ON snapshots (host);
             CREATE INDEX IF NOT EXISTS idx_snapshots_lru
                 ON snapshots (last_accessed ASC);
             CREATE VIRTUAL TABLE IF NOT EXISTS blocks_fts USING fts5(
                 doc_id UNINDEXED,
                 url UNINDEXED,
                 title,
                 heading,
                 text
             );
             CREATE TABLE IF NOT EXISTS stamps (
                 key TEXT PRIMARY KEY,
                 at_unix INTEGER NOT NULL
             );",
        )
        .map_err(|e| format!("cannot initialize cache schema: {e}"))?;
        cookies::init_schema(&conn)?;
        Ok(Cache { dir: dir.to_path_buf(), db_path, conn })
    }

    pub fn put(&mut self, snap: &SnapshotInput<'_>, blocks: &[(String, String)]) -> Result<(), String> {
        self.put_with_limits(snap, blocks, MAX_ENTRIES, MAX_BYTES)
    }

    fn put_with_limits(
        &mut self,
        snap: &SnapshotInput<'_>,
        blocks: &[(String, String)],
        max_entries: usize,
        max_bytes: u64,
    ) -> Result<(), String> {
        let host = host_of(snap.url);
        let bytes = snap.doc_json.len() as i64;
        let fetched = snap.fetched_unix as i64;
        let max_age = snap.max_age.map(|v| v as i64);
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO snapshots (
                 id, url, host, title, retrieved_at, fetched_unix,
                 etag, last_modified, max_age, vary, user_agent, js_mode,
                 doc_json, bytes, last_accessed
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                 url = excluded.url,
                 host = excluded.host,
                 title = excluded.title,
                 retrieved_at = excluded.retrieved_at,
                 fetched_unix = excluded.fetched_unix,
                 etag = excluded.etag,
                 last_modified = excluded.last_modified,
                 max_age = excluded.max_age,
                 vary = excluded.vary,
                 user_agent = excluded.user_agent,
                 js_mode = excluded.js_mode,
                 doc_json = excluded.doc_json,
                 bytes = excluded.bytes,
                 last_accessed = excluded.last_accessed",
            params![
                snap.id,
                snap.url,
                host,
                snap.title,
                snap.retrieved_at,
                fetched,
                snap.etag,
                snap.last_modified,
                max_age,
                snap.vary,
                snap.user_agent,
                snap.js_mode,
                snap.doc_json,
                bytes,
                fetched,
            ],
        )
        .map_err(|e| e.to_string())?;

        tx.execute("DELETE FROM blocks_fts WHERE doc_id = ?1", params![snap.id])
            .map_err(|e| e.to_string())?;
        if !snap.url.starts_with("search:") {
            let mut stmt = tx
                .prepare("INSERT INTO blocks_fts (doc_id, url, title, heading, text) VALUES (?1, ?2, ?3, ?4, ?5)")
                .map_err(|e| e.to_string())?;
            for (heading, text) in blocks {
                if !text.trim().is_empty() {
                    stmt.execute(params![snap.id, snap.url, snap.title, heading, text])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Self::prune_tx(&tx, max_entries, max_bytes)?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn prune_tx(tx: &rusqlite::Transaction<'_>, max_entries: usize, max_bytes: u64) -> Result<(), String> {
        loop {
            let (count, total): (i64, i64) = tx
                .query_row("SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM snapshots", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .map_err(|e| e.to_string())?;
            if (count as usize) <= max_entries && (total as u64) <= max_bytes {
                break;
            }
            let oldest: Option<String> = tx
                .query_row("SELECT id FROM snapshots ORDER BY last_accessed ASC, rowid ASC LIMIT 1", [], |r| r.get(0))
                .optional()
                .map_err(|e| e.to_string())?;
            let Some(id) = oldest else { break };
            tx.execute("DELETE FROM snapshots WHERE id = ?1", params![&id]).map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM blocks_fts WHERE doc_id = ?1", params![&id]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn get_by_id(&self, id: &str) -> Option<CachedSnapshot> {
        let row = self
            .conn
            .query_row(
                "SELECT id, url, host, title, retrieved_at, fetched_unix, etag, last_modified, max_age, vary, doc_json
                 FROM snapshots WHERE id = ?1",
                params![id],
                Self::map_row,
            )
            .optional()
            .ok()??;
        let _ = self.conn.execute(
            "UPDATE snapshots SET last_accessed = ?1 WHERE id = ?2",
            params![now_unix() as i64, id],
        );
        Some(row)
    }

    pub fn get_by_url(&self, url: &str, user_agent: &str, js_mode: &str) -> Option<CachedSnapshot> {
        let row = self
            .conn
            .query_row(
                "SELECT id, url, host, title, retrieved_at, fetched_unix, etag, last_modified, max_age, vary, doc_json
                 FROM snapshots
                 WHERE url = ?1 AND user_agent = ?2 AND js_mode = ?3
                 ORDER BY fetched_unix DESC LIMIT 1",
                params![url, user_agent, js_mode],
                Self::map_row,
            )
            .optional()
            .ok()??;
        let _ = self.conn.execute(
            "UPDATE snapshots SET last_accessed = ?1 WHERE id = ?2",
            params![now_unix() as i64, &row.id],
        );
        Some(row)
    }

    pub fn touch_fresh(
        &self,
        id: &str,
        now: u64,
        etag: Option<&str>,
        last_modified: Option<&str>,
        max_age: Option<u64>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE snapshots
                 SET fetched_unix = ?1,
                     last_accessed = ?1,
                     etag = COALESCE(?2, etag),
                     last_modified = COALESCE(?3, last_modified),
                     max_age = COALESCE(?4, max_age)
                 WHERE id = ?5",
                params![now as i64, etag, last_modified, max_age.map(|v| v as i64), id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn search_local(&self, query: &str, limit: usize) -> Vec<LocalHit> {
        let Some(expr) = fts_query(query) else {
            return Vec::new();
        };
        let fetch_limit = (limit.max(1) * 4) as i64;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT doc_id, url, title, text
             FROM blocks_fts
             WHERE blocks_fts MATCH ?1
             ORDER BY bm25(blocks_fts, 3.0, 2.0, 1.0)
             LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![expr, fetch_limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        }) else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        for row in rows.flatten() {
            let (id, url, title, text) = row;
            if hits.iter().any(|h: &LocalHit| h.url == url) {
                continue;
            }
            let site = host_of(&url).trim_start_matches("www.").to_string();
            let mut snippet = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((cut, _)) = snippet.char_indices().nth(260) {
                snippet.truncate(cut);
                snippet.push_str("...");
            }
            hits.push(LocalHit {
                id,
                title: if title.is_empty() { url.clone() } else { title },
                url,
                site,
                snippet,
            });
            if hits.len() >= limit {
                break;
            }
        }
        hits
    }

    pub fn stats(&self) -> Result<CacheStats, String> {
        let (entries, hosts, total_bytes): (i64, i64, i64) = self
            .conn
            .query_row(
                "SELECT COUNT(*), COUNT(DISTINCT CASE WHEN host != '' THEN host END), COALESCE(SUM(bytes), 0)
                 FROM snapshots",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let db_bytes = std::fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
        Ok(CacheStats {
            path: self.db_path.display().to_string(),
            entries: entries.max(0) as u64,
            hosts: hosts.max(0) as u64,
            total_bytes: total_bytes.max(0) as u64,
            db_bytes,
        })
    }

    pub fn clear(&mut self, site: Option<&str>) -> Result<usize, String> {
        let removed = match site.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
            Some(host) => {
                let host = host.trim_start_matches("www.").to_string();
                let suffix = format!("%.{}", host);
                let tx = self.conn.transaction().map_err(|e| e.to_string())?;
                let ids: Vec<String> = {
                    let mut stmt = tx
                        .prepare("SELECT id FROM snapshots WHERE host = ?1 OR host LIKE ?2")
                        .map_err(|e| e.to_string())?;
                    let found: Vec<String> = stmt
                        .query_map(params![&host, &suffix], |r| r.get(0))
                        .map_err(|e| e.to_string())?
                        .flatten()
                        .collect();
                    found
                };
                for id in &ids {
                    tx.execute("DELETE FROM snapshots WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM blocks_fts WHERE doc_id = ?1", params![id]).map_err(|e| e.to_string())?;
                }
                tx.commit().map_err(|e| e.to_string())?;
                ids.len()
            }
            None => {
                let tx = self.conn.transaction().map_err(|e| e.to_string())?;
                let n = tx.execute("DELETE FROM snapshots", []).map_err(|e| e.to_string())?;
                tx.execute("DELETE FROM blocks_fts", []).map_err(|e| e.to_string())?;
                tx.execute("DELETE FROM stamps", []).map_err(|e| e.to_string())?;
                tx.commit().map_err(|e| e.to_string())?;
                // Also remove legacy 16-hex .json files from pre-SQLite cache.
                if let Ok(entries) = std::fs::read_dir(&self.dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if name.strip_suffix(".json").is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())) {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
                n
            }
        };
        Ok(removed)
    }

    pub fn stamp(&self, key: &str, now: u64) {
        let _ = self.conn.execute(
            "INSERT INTO stamps (key, at_unix) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET at_unix = excluded.at_unix",
            params![key, now as i64],
        );
    }

    pub fn stamp_age(&self, key: &str, now: u64) -> Option<Duration> {
        let at: i64 = self
            .conn
            .query_row("SELECT at_unix FROM stamps WHERE key = ?1", params![key], |r| r.get(0))
            .optional()
            .ok()??;
        Some(Duration::from_secs(now.saturating_sub(at.max(0) as u64)))
    }

    fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CachedSnapshot> {
        Ok(CachedSnapshot {
            id: r.get(0)?,
            url: r.get(1)?,
            host: r.get(2)?,
            title: r.get(3)?,
            retrieved_at: r.get(4)?,
            fetched_unix: r.get::<_, i64>(5)?.max(0) as u64,
            etag: r.get(6)?,
            last_modified: r.get(7)?,
            max_age: r.get::<_, Option<i64>>(8)?.map(|v| v.max(0) as u64),
            vary: r.get(9)?,
            doc_json: r.get(10)?,
        })
    }

    pub fn store_cookies(&self, headers: &[String], request_url: &Url) -> Result<(), String> {
        let now = now_unix();
        for h in headers {
            cookies::store_set_cookie(&self.conn, h, request_url, now)?;
        }
        Ok(())
    }

    pub fn cookie_header(&self, url: &Url) -> Option<String> {
        cookies::cookie_header(&self.conn, url, now_unix())
    }

    pub fn cookie_stats(&self) -> Result<CookieStats, String> {
        cookies::stats(&self.conn, &self.db_path, now_unix())
    }

    pub fn clear_cookies(&self, site: Option<&str>) -> Result<usize, String> {
        cookies::clear(&self.conn, site)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gorilla-web-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn put_get_freshness_and_revalidate() {
        let dir = temp_dir("fresh");
        let mut cache = Cache::open(&dir).unwrap();
        let snap = SnapshotInput {
            id: "0123456789abcdef",
            url: "https://docs.example.com/guide",
            title: "Async Guide",
            retrieved_at: "2026-12-08T00:00:00Z",
            fetched_unix: 1_000,
            etag: Some("\"v1\""),
            last_modified: Some("Mon, 08 Dec 2026 00:00:00 GMT"),
            max_age: Some(60),
            vary: Some("Accept-Encoding"),
            user_agent: "Firefox",
            js_mode: "auto",
            doc_json: r#"{"url":"https://docs.example.com/guide","title":"Async Guide","retrieved_at":"2026-12-08T00:00:00Z","notes":[],"blocks":[]}"#,
        };
        cache
            .put(&snap, &[("Cancellation".into(), "Use tokio::select! with cancellation tokens.".into())])
            .unwrap();

        let got = cache.get_by_url("https://docs.example.com/guide", "Firefox", "auto").unwrap();
        assert_eq!(got.id, "0123456789abcdef");
        assert_eq!(got.etag.as_deref(), Some("\"v1\""));
        assert!(got.is_fresh(1_030, DEFAULT_TTL_SECS));
        assert!(!got.is_fresh(1_120, DEFAULT_TTL_SECS));

        cache.touch_fresh(&got.id, 1_120, Some("\"v2\""), None, Some(120)).unwrap();
        let refreshed = cache.get_by_id(&got.id).unwrap();
        assert_eq!(refreshed.etag.as_deref(), Some("\"v2\""));
        assert!(refreshed.is_fresh(1_200, DEFAULT_TTL_SECS));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fts5_local_search_and_site_clear() {
        let dir = temp_dir("search");
        let mut cache = Cache::open(&dir).unwrap();
        let s1 = SnapshotInput {
            id: "aaaaaaaaaaaaaaaa",
            url: "https://tokio.rs/tokio/tutorial/select",
            title: "Tokio Select",
            retrieved_at: "2026-12-08T00:00:00Z",
            fetched_unix: 2_000,
            etag: None,
            last_modified: None,
            max_age: None,
            vary: None,
            user_agent: "Firefox",
            js_mode: "auto",
            doc_json: "{}",
        };
        let s2 = SnapshotInput {
            id: "bbbbbbbbbbbbbbbb",
            url: "https://other.example.org/recipes",
            title: "Cooking",
            retrieved_at: "2026-12-08T00:00:00Z",
            fetched_unix: 2_001,
            etag: None,
            last_modified: None,
            max_age: None,
            vary: None,
            user_agent: "Firefox",
            js_mode: "auto",
            doc_json: "{}",
        };
        cache.put(&s1, &[("Cancellation".into(), "tokio::select cancellation safety caveats".into())]).unwrap();
        cache.put(&s2, &[("Soup".into(), "boil water and carrots".into())]).unwrap();

        let hits = cache.search_local("tokio::select cancellation!", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://tokio.rs/tokio/tutorial/select");
        assert_eq!(hits[0].site, "tokio.rs");

        let st = cache.stats().unwrap();
        assert_eq!(st.entries, 2);
        assert_eq!(st.hosts, 2);

        let cleared = cache.clear(Some("tokio.rs")).unwrap();
        assert_eq!(cleared, 1);
        assert!(cache.search_local("tokio cancellation", 5).is_empty());
        assert_eq!(cache.stats().unwrap().entries, 1);

        let all = cache.clear(None).unwrap();
        assert_eq!(all, 1);
        assert_eq!(cache.stats().unwrap().entries, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lru_evicts_oldest_entries() {
        let dir = temp_dir("lru");
        let mut cache = Cache::open(&dir).unwrap();
        for i in 0..4u64 {
            let id = format!("{i:016x}");
            let url = format!("https://example.com/{i}");
            let snap = SnapshotInput {
                id: &id,
                url: &url,
                title: "Page",
                retrieved_at: "2026-12-08T00:00:00Z",
                fetched_unix: 1_000 + i,
                etag: None,
                last_modified: None,
                max_age: None,
                vary: None,
                user_agent: "Firefox",
                js_mode: "auto",
                doc_json: "{}",
            };
            cache.put_with_limits(&snap, &[], 2, MAX_BYTES).unwrap();
        }
        assert_eq!(cache.stats().unwrap().entries, 2);
        assert!(cache.get_by_id("0000000000000000").is_none());
        assert!(cache.get_by_id("0000000000000003").is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cookies_store_scope_expire_and_clear() {
        let dir = temp_dir("cookies");
        let cache = Cache::open(&dir).unwrap();
        let https_url = Url::parse("https://app.example.com/account/home").unwrap();
        let http_url = Url::parse("http://app.example.com/account/home").unwrap();
        let other_url = Url::parse("https://evil.org/").unwrap();
        let sub_url = Url::parse("https://sub.example.com/").unwrap();

        cache
            .store_cookies(
                &[
                    "sid=abc123; Path=/account; Secure; HttpOnly".into(),
                    "prefs=dark; Domain=example.com; Path=/; Max-Age=3600".into(),
                    "bad=1; Domain=evil.org".into(),
                ],
                &https_url,
            )
            .unwrap();

        // Secure cookie sent over https, omitted over http; cross-domain cookie rejected.
        let hdr_https = cache.cookie_header(&https_url).unwrap();
        assert!(hdr_https.contains("sid=abc123") && hdr_https.contains("prefs=dark"), "{hdr_https}");
        let hdr_http = cache.cookie_header(&http_url).unwrap();
        assert!(!hdr_http.contains("sid=abc123") && hdr_http.contains("prefs=dark"), "{hdr_http}");
        assert!(cache.cookie_header(&other_url).is_none());
        assert_eq!(cache.cookie_header(&sub_url).as_deref(), Some("prefs=dark"));

        // Max-Age=0 deletes the cookie.
        cache.store_cookies(&["sid=; Path=/account; Max-Age=0".into()], &https_url).unwrap();
        assert_eq!(cache.cookie_header(&https_url).as_deref(), Some("prefs=dark"));

        let st = cache.cookie_stats().unwrap();
        assert_eq!(st.cookies, 1);
        assert_eq!(cache.clear_cookies(Some("example.com")).unwrap(), 1);
        assert_eq!(cache.cookie_stats().unwrap().cookies, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
