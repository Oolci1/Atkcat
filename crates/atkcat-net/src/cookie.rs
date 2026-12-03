//! Cookie jar with Domain, Path, Secure, HttpOnly, and SameSite support.

use crate::url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
}

#[derive(Debug, Default, Clone)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn store_from_header(&mut self, request_url: &Url, set_cookie_header: &str) {
        let mut parts = set_cookie_header.split(';');
        let Some(name_value) = parts.next() else {
            return;
        };
        let Some((name, value)) = name_value.split_once('=') else {
            return;
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let value = value.trim().to_string();

        let mut domain = request_url.host.clone();
        let mut path = default_cookie_path(&request_url.path);
        let mut secure = false;
        let mut http_only = false;
        let mut same_site = SameSite::Lax;

        for attr in parts {
            let attr = attr.trim();
            if attr.eq_ignore_ascii_case("secure") {
                secure = true;
            } else if attr.eq_ignore_ascii_case("httponly") {
                http_only = true;
            } else if let Some((k, v)) = attr.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if k.eq_ignore_ascii_case("domain") && !v.is_empty() {
                    domain = v.trim_start_matches('.').to_ascii_lowercase();
                } else if k.eq_ignore_ascii_case("path") && v.starts_with('/') {
                    path = v.to_string();
                } else if k.eq_ignore_ascii_case("samesite") {
                    same_site = if v.eq_ignore_ascii_case("strict") {
                        SameSite::Strict
                    } else if v.eq_ignore_ascii_case("none") {
                        SameSite::None
                    } else {
                        SameSite::Lax
                    };
                }
            }
        }

        let cookie = Cookie {
            name: name.clone(),
            value,
            domain: domain.clone(),
            path: path.clone(),
            secure,
            http_only,
            same_site,
        };

        if let Some(existing) = self
            .cookies
            .iter_mut()
            .find(|c| c.name == name && c.domain == domain && c.path == path)
        {
            *existing = cookie;
        } else {
            self.cookies.push(cookie);
        }
    }

    pub fn header_for_url(&self, url: &Url, is_same_site: bool) -> Option<String> {
        let is_https = url.scheme == "https";
        let pairs: Vec<String> = self
            .cookies
            .iter()
            .filter(|c| {
                if c.secure && !is_https {
                    return false;
                }
                if !is_same_site && c.same_site == SameSite::Strict {
                    return false;
                }
                domain_matches(&url.host, &c.domain) && path_matches(&url.path, &c.path)
            })
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();

        if pairs.is_empty() {
            None
        } else {
            Some(pairs.join("; "))
        }
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }
}

fn default_cookie_path(req_path: &str) -> String {
    if !req_path.starts_with('/') {
        return "/".to_string();
    }
    match req_path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => req_path[..idx].to_string(),
    }
}

fn domain_matches(host: &str, domain: &str) -> bool {
    if host == domain {
        return true;
    }
    host.ends_with(domain)
        && host.len() > domain.len()
        && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
}

fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if req_path == cookie_path {
        return true;
    }
    if req_path.starts_with(cookie_path) {
        if cookie_path.ends_with('/') {
            return true;
        }
        return req_path.as_bytes().get(cookie_path.len()) == Some(&b'/');
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_filters_cookies() {
        let mut jar = CookieJar::new();
        let url = Url::parse("http://app.example.com/feed/index.html").unwrap();
        jar.store_from_header(&url, "sid=abc123; Path=/; HttpOnly; SameSite=Lax");
        jar.store_from_header(&url, "sec=xyz; Path=/; Secure");

        let header = jar.header_for_url(&url, true).unwrap();
        assert_eq!(header, "sid=abc123");
    }
}
