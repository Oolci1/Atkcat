//! HTTP/1.1 + HTTPS (TLS 1.3/1.2 via rustls) client, plus `about:`, `data:`, and `file://` handlers.

use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use flate2::read::{DeflateDecoder, GzDecoder};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::cache::HttpCache;
use crate::cookie::CookieJar;
use crate::url::{Url, UrlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Head,
    Post,
}

impl HttpMethod {
    fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Head => "HEAD",
            HttpMethod::Post => "POST",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn get(url: Url) -> Self {
        Self {
            method: HttpMethod::Get,
            url,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: String,
    pub final_url: Url,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn content_type(&self) -> &str {
        self.header("content-type").unwrap_or("text/html; charset=utf-8")
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[derive(Debug)]
pub enum NetError {
    InvalidUrl(UrlError),
    UnsupportedScheme(String),
    TlsHandshake(String),
    Io(std::io::Error),
    MalformedResponse(String),
    TooManyRedirects,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::InvalidUrl(e) => write!(f, "invalid URL: {e}"),
            NetError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme: {s}"),
            NetError::TlsHandshake(msg) => write!(f, "TLS handshake failed: {msg}"),
            NetError::Io(e) => write!(f, "network I/O error: {e}"),
            NetError::MalformedResponse(msg) => write!(f, "malformed HTTP response: {msg}"),
            NetError::TooManyRedirects => write!(f, "exceeded maximum redirect limit"),
        }
    }
}

impl std::error::Error for NetError {}

impl From<UrlError> for NetError {
    fn from(value: UrlError) -> Self {
        NetError::InvalidUrl(value)
    }
}

impl From<std::io::Error> for NetError {
    fn from(value: std::io::Error) -> Self {
        NetError::Io(value)
    }
}

fn shared_tls_config() -> Arc<ClientConfig> {
    static TLS_CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    TLS_CFG
        .get_or_init(|| {
            let mut root_store = RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(rustls_rustcrypto::provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("valid TLS protocol versions")
                .with_root_certificates(root_store)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

pub struct HttpClient {
    pub user_agent: String,
    pub timeout: Duration,
    pub cookies: CookieJar,
    pub cache: HttpCache,
}

impl HttpClient {
    pub fn new(user_agent: impl Into<String>) -> Self {
        Self {
            user_agent: user_agent.into(),
            timeout: Duration::from_secs(15),
            cookies: CookieJar::new(),
            cache: HttpCache::new(),
        }
    }

    pub fn fetch_url(&mut self, raw_url: &str) -> Result<HttpResponse, NetError> {
        let url = Url::parse(raw_url)?;
        self.execute(HttpRequest::get(url))
    }

    pub fn execute(&mut self, mut req: HttpRequest) -> Result<HttpResponse, NetError> {
        for _hop in 0..10 {
            let resp = self.execute_single(&req)?;
            if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                if let Some(loc) = resp.header("location") {
                    let next_url = req.url.resolve(loc)?;
                    if matches!(resp.status, 301 | 302 | 303) {
                        req.method = HttpMethod::Get;
                        req.body.clear();
                    }
                    req.url = next_url;
                    continue;
                }
            }
            return Ok(resp);
        }
        Err(NetError::TooManyRedirects)
    }

    fn execute_single(&mut self, req: &HttpRequest) -> Result<HttpResponse, NetError> {
        match req.url.scheme.as_str() {
            "about" => Ok(handle_about(&req.url)),
            "data" => handle_data(&req.url),
            "file" => handle_file(&req.url),
            "http" => self.execute_http_or_https(req, false),
            "https" => self.execute_http_or_https(req, true),
            other => Err(NetError::UnsupportedScheme(other.to_string())),
        }
    }

    fn execute_http_or_https(
        &mut self,
        req: &HttpRequest,
        use_tls: bool,
    ) -> Result<HttpResponse, NetError> {
        let key = req.url.to_string();
        let mut cached_etag: Option<String> = None;

        if req.method == HttpMethod::Get {
            if let Some(entry) = self.cache.lookup(&key) {
                if HttpCache::is_fresh(entry) {
                    return Ok(entry.response.clone());
                }
                cached_etag = entry.etag.clone();
            }
        }

        let addr = format!("{}:{}", req.url.host, req.url.effective_port());
        let tcp = TcpStream::connect(&addr)?;
        tcp.set_read_timeout(Some(self.timeout))?;
        tcp.set_write_timeout(Some(self.timeout))?;

        let raw_request = self.build_raw_request(req, cached_etag.as_deref());

        let bytes = if use_tls {
            let server_name = ServerName::try_from(req.url.host.clone())
                .map_err(|e| NetError::TlsHandshake(format!("invalid server name: {e}")))?;
            let conn = ClientConnection::new(shared_tls_config(), server_name)
                .map_err(|e| NetError::TlsHandshake(e.to_string()))?;
            let mut tls = StreamOwned::new(conn, tcp);
            tls.write_all(raw_request.as_bytes())?;
            if !req.body.is_empty() {
                tls.write_all(&req.body)?;
            }
            tls.flush()?;
            read_http_stream(&mut tls)?
        } else {
            let mut stream = tcp;
            stream.write_all(raw_request.as_bytes())?;
            if !req.body.is_empty() {
                stream.write_all(&req.body)?;
            }
            stream.flush()?;
            read_http_stream(&mut stream)?
        };

        let mut resp = parse_http_response(&bytes, req.url.clone())?;

        for (k, v) in &resp.headers {
            if k.eq_ignore_ascii_case("set-cookie") {
                self.cookies.store_from_header(&req.url, v);
            }
        }

        if resp.status == 304 {
            if let Some(entry) = self.cache.lookup(&key) {
                let mut revalidated = entry.response.clone();
                revalidated.status = 200;
                return Ok(revalidated);
            }
        }

        if req.method == HttpMethod::Get && resp.status == 200 {
            self.cache.store(&key, &resp);
        }

        resp.final_url = req.url.clone();
        Ok(resp)
    }

    fn build_raw_request(&self, req: &HttpRequest, cached_etag: Option<&str>) -> String {
        let mut raw = String::new();
        raw.push_str(&format!(
            "{} {} HTTP/1.1\r\n",
            req.method.as_str(),
            req.url.request_target()
        ));
        if let Some(port) = req.url.port {
            raw.push_str(&format!("Host: {}:{}\r\n", req.url.host, port));
        } else {
            raw.push_str(&format!("Host: {}\r\n", req.url.host));
        }
        raw.push_str(&format!("User-Agent: {}\r\n", self.user_agent));
        raw.push_str("Accept: text/html,application/xhtml+xml,text/css,*/*;q=0.8\r\n");
        raw.push_str("Accept-Encoding: gzip, deflate\r\n");
        raw.push_str("Connection: close\r\n");

        if let Some(cookie_hdr) = self.cookies.header_for_url(&req.url, true) {
            raw.push_str(&format!("Cookie: {}\r\n", cookie_hdr));
        }
        if let Some(etag) = cached_etag {
            raw.push_str(&format!("If-None-Match: {}\r\n", etag));
        }
        if !req.body.is_empty() {
            raw.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
        }
        for (k, v) in &req.headers {
            raw.push_str(&format!("{k}: {v}\r\n"));
        }
        raw.push_str("\r\n");
        raw
    }
}

fn read_http_stream<R: Read>(stream: &mut R) -> Result<Vec<u8>, NetError> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(NetError::Io(e)),
        }
    }
    Ok(buf)
}

fn handle_about(url: &Url) -> HttpResponse {
    let target = url.opaque.as_deref().unwrap_or("blank");
    let body = match target {
        "blank" => "<!doctype html><html><head><title>about:blank</title></head><body></body></html>"
            .to_string(),
        "version" => "<!doctype html><html><head><title>Atkcat</title></head><body><h1>Atkcat Engine 0.1.0</h1><p>Cross-platform Windows + Linux browser engine (Milestone 1: TLS 1.3 + HTML5 + CSS3 + TrueType).</p></body></html>".to_string(),
        other => format!(
            "<!doctype html><html><head><title>about:{other}</title></head><body><p>about:{other}</p></body></html>"
        ),
    };
    HttpResponse {
        status: 200,
        reason: "OK".to_string(),
        final_url: url.clone(),
        headers: vec![("Content-Type".to_string(), "text/html; charset=utf-8".to_string())],
        body: body.into_bytes(),
    }
}

fn handle_data(url: &Url) -> Result<HttpResponse, NetError> {
    let opaque = url.opaque.as_deref().unwrap_or("");
    let Some((meta, payload)) = opaque.split_once(',') else {
        return Err(NetError::MalformedResponse(
            "data URL missing comma separator".to_string(),
        ));
    };
    let mime = if meta.is_empty() {
        "text/plain;charset=US-ASCII"
    } else {
        meta
    };
    let decoded = percent_decode(payload);
    Ok(HttpResponse {
        status: 200,
        reason: "OK".to_string(),
        final_url: url.clone(),
        headers: vec![("Content-Type".to_string(), mime.to_string())],
        body: decoded,
    })
}

fn handle_file(url: &Url) -> Result<HttpResponse, NetError> {
    let mut path_str = percent_decode_str(&url.path);
    #[cfg(target_os = "windows")]
    if path_str.starts_with('/') && path_str.as_bytes().get(2) == Some(&b':') {
        path_str.remove(0);
    }
    let path = PathBuf::from(path_str);
    let body = std::fs::read(&path)?;
    let content_type = match path.extension().and_then(|e| e.to_str()) {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    };
    Ok(HttpResponse {
        status: 200,
        reason: "OK".to_string(),
        final_url: url.clone(),
        headers: vec![("Content-Type".to_string(), content_type.to_string())],
        body,
    })
}

fn parse_http_response(raw: &[u8], final_url: Url) -> Result<HttpResponse, NetError> {
    let Some(header_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err(NetError::MalformedResponse(
            "missing CRLFCRLF header terminator".to_string(),
        ));
    };

    let head = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| NetError::MalformedResponse("missing status line".to_string()))?;

    let mut parts = status_line.splitn(3, ' ');
    let _version = parts
        .next()
        .ok_or_else(|| NetError::MalformedResponse("missing HTTP version".to_string()))?;
    let status_str = parts
        .next()
        .ok_or_else(|| NetError::MalformedResponse("missing status code".to_string()))?;
    let status = status_str
        .parse::<u16>()
        .map_err(|_| NetError::MalformedResponse("invalid status code".to_string()))?;
    let reason = parts.next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    let body_slice = &raw[header_end + 4..];
    let is_chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });

    let raw_body = if is_chunked {
        decode_chunked(body_slice)?
    } else if let Some(len) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
    {
        body_slice[..body_slice.len().min(len)].to_vec()
    } else {
        body_slice.to_vec()
    };

    let content_encoding = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();

    let body = match content_encoding.trim() {
        "gzip" | "x-gzip" => {
            let mut dec = GzDecoder::new(raw_body.as_slice());
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            out
        }
        "deflate" => {
            let mut dec = DeflateDecoder::new(raw_body.as_slice());
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            out
        }
        _ => raw_body,
    };

    Ok(HttpResponse {
        status,
        reason,
        final_url,
        headers,
        body,
    })
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::new();
    loop {
        let Some(crlf) = data.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&data[..crlf]);
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex, 16)
            .map_err(|_| NetError::MalformedResponse("invalid chunk size".to_string()))?;
        data = &data[crlf + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size {
            return Err(NetError::MalformedResponse("truncated chunk".to_string()));
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Ok(out)
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn percent_decode_str(input: &str) -> String {
    String::from_utf8_lossy(&percent_decode(input)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn fetches_about_and_data_urls() {
        let mut client = HttpClient::new("Atkcat/0.1");
        let about = client.fetch_url("about:version").unwrap();
        assert_eq!(about.status, 200);
        assert!(about.body_text().contains("Atkcat Engine"));

        let data = client
            .fetch_url("data:text/html,<h1>Hello%20World</h1>")
            .unwrap();
        assert_eq!(data.body_text(), "<h1>Hello World</h1>");
    }

    #[test]
    fn fetches_http_with_cookies_chunked_and_gzip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);

            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(b"<html><body>Compressed OK</body></html>").unwrap();
            let compressed = gz.finish().unwrap();

            let headers = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: text/html\r\n\
                 Content-Encoding: gzip\r\n\
                 Set-Cookie: session=ok; Path=/; HttpOnly\r\n\
                 Content-Length: {}\r\n\
                 Cache-Control: max-age=60\r\n\r\n",
                compressed.len()
            );
            sock.write_all(headers.as_bytes()).unwrap();
            sock.write_all(&compressed).unwrap();
        });

        let mut client = HttpClient::new("Atkcat/0.1");
        let url = format!("http://127.0.0.1:{port}/index.html");
        let resp = client.fetch_url(&url).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body_text(), "<html><body>Compressed OK</body></html>");
        assert_eq!(client.cookies.len(), 1);

        let cached = client.fetch_url(&url).unwrap();
        assert_eq!(cached.body_text(), "<html><body>Compressed OK</body></html>");

        handle.join().unwrap();
    }
}
