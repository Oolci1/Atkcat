//! Bounded HTTP response cache with ETag, Last-Modified, and Cache-Control support.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::http::HttpResponse;

const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub response: HttpResponse,
    pub stored_at: Instant,
    pub last_used: Instant,
    pub max_age: Option<Duration>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub must_revalidate: bool,
}

#[derive(Debug)]
pub struct HttpCache {
    entries: HashMap<String, CacheEntry>,
    total_bytes: usize,
    max_bytes: usize,
}

impl Default for HttpCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            max_bytes: MAX_CACHE_BYTES,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn lookup(&self, url: &str) -> Option<&CacheEntry> {
        self.entries.get(url)
    }

    pub fn touch(&mut self, url: &str) {
        if let Some(entry) = self.entries.get_mut(url) {
            entry.last_used = Instant::now();
        }
    }

    pub fn revalidate(&mut self, url: &str, resp_304: &HttpResponse) {
        if let Some(entry) = self.entries.get_mut(url) {
            let now = Instant::now();
            entry.stored_at = now;
            entry.last_used = now;
            if let Some(cc) = resp_304.header("cache-control") {
                let lower = cc.to_ascii_lowercase();
                if let Some(ma) = parse_max_age(&lower) {
                    entry.max_age = Some(Duration::from_secs(ma));
                }
                entry.must_revalidate = lower.contains("no-cache") || lower.contains("must-revalidate");
            }
            if let Some(etag) = resp_304.header("etag") {
                entry.etag = Some(etag.to_string());
            }
        }
    }

    pub fn is_fresh(entry: &CacheEntry) -> bool {
        if entry.must_revalidate {
            return false;
        }
        match entry.max_age {
            Some(max_age) => entry.stored_at.elapsed() < max_age,
            None => false,
        }
    }

    pub fn store(&mut self, url: &str, response: &HttpResponse) {
        let cc = response
            .header("cache-control")
            .unwrap_or("")
            .to_ascii_lowercase();
        if cc.contains("no-store") {
            return;
        }

        let must_revalidate = cc.contains("no-cache") || cc.contains("must-revalidate");
        let max_age = parse_max_age(&cc).map(Duration::from_secs);
        let etag = response.header("etag").map(|s| s.to_string());
        let last_modified = response.header("last-modified").map(|s| s.to_string());

        if max_age.is_some() || etag.is_some() || last_modified.is_some() {
            let entry_size = response.body.len();
            if entry_size > self.max_bytes / 2 {
                return;
            }
            if let Some(old) = self.entries.remove(url) {
                self.total_bytes = self.total_bytes.saturating_sub(old.response.body.len());
            }
            while self.total_bytes + entry_size > self.max_bytes && !self.entries.is_empty() {
                if let Some(lru_key) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.last_used)
                    .map(|(k, _)| k.clone())
                {
                    if let Some(removed) = self.entries.remove(&lru_key) {
                        self.total_bytes = self.total_bytes.saturating_sub(removed.response.body.len());
                    }
                } else {
                    break;
                }
            }
            let now = Instant::now();
            self.total_bytes += entry_size;
            self.entries.insert(
                url.to_string(),
                CacheEntry {
                    response: response.clone(),
                    stored_at: now,
                    last_used: now,
                    max_age,
                    etag,
                    last_modified,
                    must_revalidate,
                },
            );
        }
    }
}

fn parse_max_age(cc: &str) -> Option<u64> {
    for part in cc.split(',') {
        let part = part.trim();
        if let Some(val) = part.strip_prefix("max-age=") {
            if let Ok(secs) = val.trim().parse::<u64>() {
                return Some(secs);
            }
        }
    }
    None
}
