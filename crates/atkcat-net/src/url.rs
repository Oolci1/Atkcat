//! Spec-aware URL parser and relative URL resolver.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    MissingScheme,
    InvalidPort,
    InvalidHost,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UrlError::Empty => write!(f, "URL is empty"),
            UrlError::MissingScheme => write!(f, "URL is missing a scheme"),
            UrlError::InvalidPort => write!(f, "URL has an invalid port"),
            UrlError::InvalidHost => write!(f, "URL has an invalid host"),
        }
    }
}

impl std::error::Error for UrlError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
    pub opaque: Option<String>,
}

impl Url {
    pub fn parse(input: &str) -> Result<Self, UrlError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(UrlError::Empty);
        }

        let Some(colon_idx) = trimmed.find(':') else {
            return Err(UrlError::MissingScheme);
        };
        let scheme = trimmed[..colon_idx].to_ascii_lowercase();
        let rest = &trimmed[colon_idx + 1..];

        // Non-hierarchical schemes: about:, data:, javascript:
        if !rest.starts_with("//") {
            let (without_frag, fragment) = match rest.find('#') {
                Some(idx) => (&rest[..idx], Some(rest[idx + 1..].to_string())),
                None => (rest, None),
            };
            return Ok(Self {
                scheme,
                host: String::new(),
                port: None,
                path: without_frag.to_string(),
                query: None,
                fragment,
                opaque: Some(without_frag.to_string()),
            });
        }

        let after_slashes = &rest[2..];
        let (after_slashes, fragment) = match after_slashes.find('#') {
            Some(idx) => (&after_slashes[..idx], Some(after_slashes[idx + 1..].to_string())),
            None => (after_slashes, None),
        };
        let (authority_and_path, query) = match after_slashes.find('?') {
            Some(idx) => (&after_slashes[..idx], Some(after_slashes[idx + 1..].to_string())),
            None => (after_slashes, None),
        };

        let (authority, path) = match authority_and_path.find('/') {
            Some(idx) => (&authority_and_path[..idx], authority_and_path[idx..].to_string()),
            None => (authority_and_path, "/".to_string()),
        };

        let (host, port) = if scheme == "file" {
            (authority.to_string(), None)
        } else if authority.starts_with('[') {
            // IPv6 literal
            let Some(end_bracket) = authority.find(']') else {
                return Err(UrlError::InvalidHost);
            };
            let host = authority[..=end_bracket].to_string();
            let tail = &authority[end_bracket + 1..];
            let port = if let Some(port_str) = tail.strip_prefix(':') {
                Some(port_str.parse::<u16>().map_err(|_| UrlError::InvalidPort)?)
            } else {
                None
            };
            (host, port)
        } else if let Some(colon) = authority.rfind(':') {
            let host = authority[..colon].to_ascii_lowercase();
            let port = authority[colon + 1..]
                .parse::<u16>()
                .map_err(|_| UrlError::InvalidPort)?;
            if host.is_empty() {
                return Err(UrlError::InvalidHost);
            }
            (host, Some(port))
        } else {
            let host = authority.to_ascii_lowercase();
            if host.is_empty() {
                return Err(UrlError::InvalidHost);
            }
            (host, None)
        };

        Ok(Self {
            scheme,
            host,
            port,
            path: if path.is_empty() { "/".to_string() } else { path },
            query,
            fragment,
            opaque: None,
        })
    }

    pub fn effective_port(&self) -> u16 {
        if let Some(p) = self.port {
            return p;
        }
        match self.scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => 0,
        }
    }

    pub fn origin(&self) -> String {
        if self.host.is_empty() {
            return format!("{}:", self.scheme);
        }
        match self.port {
            Some(p) => format!("{}://{}:{}", self.scheme, self.host, p),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }

    pub fn request_target(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{}", self.path, q),
            None => self.path.clone(),
        }
    }

    /// Resolves a relative or absolute reference against `self`.
    pub fn resolve(&self, reference: &str) -> Result<Self, UrlError> {
        let r = reference.trim();
        if r.is_empty() {
            return Ok(self.clone());
        }
        if let Some(colon) = r.find(':') {
            let before = &r[..colon];
            if !before.is_empty()
                && before
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            {
                return Self::parse(r);
            }
        }
        if let Some(stripped) = r.strip_prefix("//") {
            return Self::parse(&format!("{}:{}", self.scheme, format!("//{}", stripped)));
        }
        if let Some(frag) = r.strip_prefix('#') {
            let mut next = self.clone();
            next.fragment = Some(frag.to_string());
            return Ok(next);
        }
        if let Some(q) = r.strip_prefix('?') {
            let mut next = self.clone();
            next.query = Some(q.to_string());
            next.fragment = None;
            return Ok(next);
        }

        let (path_and_query, fragment) = match r.find('#') {
            Some(idx) => (&r[..idx], Some(r[idx + 1..].to_string())),
            None => (r, None),
        };
        let (rel_path, query) = match path_and_query.find('?') {
            Some(idx) => (&path_and_query[..idx], Some(path_and_query[idx + 1..].to_string())),
            None => (path_and_query, None),
        };

        let merged = if rel_path.starts_with('/') {
            normalize_path(rel_path)
        } else {
            let base_dir = match self.path.rfind('/') {
                Some(idx) => &self.path[..=idx],
                None => "/",
            };
            normalize_path(&format!("{}{}", base_dir, rel_path))
        };

        let mut next = self.clone();
        next.path = merged;
        next.query = query;
        next.fragment = fragment;
        Ok(next)
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(opaque) = &self.opaque {
            write!(f, "{}:{}", self.scheme, opaque)?;
            if let Some(frag) = &self.fragment {
                write!(f, "#{}", frag)?;
            }
            return Ok(());
        }
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(port) = self.port {
            write!(f, ":{}", port)?;
        }
        write!(f, "{}", self.path)?;
        if let Some(q) = &self.query {
            write!(f, "?{}", q)?;
        }
        if let Some(frag) = &self.fragment {
            write!(f, "#{}", frag)?;
        }
        Ok(())
    }
}

fn normalize_path(path: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    let mut out = String::from("/");
    out.push_str(&stack.join("/"));
    if path.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_resolve_urls() {
        let base = Url::parse("http://example.com:8080/a/b/index.html?x=1#top").unwrap();
        assert_eq!(base.host, "example.com");
        assert_eq!(base.effective_port(), 8080);
        assert_eq!(base.path, "/a/b/index.html");
        assert_eq!(base.query.as_deref(), Some("x=1"));
        assert_eq!(base.fragment.as_deref(), Some("top"));

        let rel = base.resolve("../style.css").unwrap();
        assert_eq!(rel.to_string(), "http://example.com:8080/a/style.css");

        let abs = base.resolve("/app.js").unwrap();
        assert_eq!(abs.to_string(), "http://example.com:8080/app.js");
    }

    #[test]
    fn parse_about_and_data_urls() {
        let about = Url::parse("about:blank").unwrap();
        assert_eq!(about.scheme, "about");
        assert_eq!(about.opaque.as_deref(), Some("blank"));

        let data = Url::parse("data:text/html,<h1>Hi</h1>").unwrap();
        assert_eq!(data.scheme, "data");
        assert_eq!(data.opaque.as_deref(), Some("text/html,<h1>Hi</h1>"));
    }
}
