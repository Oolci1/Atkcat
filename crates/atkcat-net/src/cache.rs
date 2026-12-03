//! HTTP response cache with ETag and Cache-Control support.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::http::HttpResponse;

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub response: HttpResponse,
    pub stored_at: Instant,
    pub max_age: Option<Duration>,
    pub etag: Option<String>,
    pub must_revalidate: bool,
}

#[derive(Debug, Default)]
pub struct HttpCache {
    entries: HashMap<String, CacheEntry>,
}

impl HttpCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lookup(&self, url: &str) -> Option<&CacheEntry> {
        self.entries.get(url)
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

        if max_age.is_some() || etag.is_some() {
            self.entries.insert(
                url.to_string(),
                CacheEntry {
                    response: response.clone(),
                    stored_at: Instant::now(),
                    max_age,
                    etag,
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
