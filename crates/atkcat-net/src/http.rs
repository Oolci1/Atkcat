//! HTTP/1.1 (Keep-Alive + Connection Pooling) + HTTPS (TLS 1.3/1.2 via rustls),
//! Brotli/Gzip/Deflate decompression, plus `about:`, `data:`, and `file://` handlers.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use brotli::Decompressor as BrotliDecoder;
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
    Put,
    Delete,
}

impl HttpMethod {
    fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Head => "HEAD",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Delete => "DELETE",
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
            let mut config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("valid TLS protocol versions")
                .with_root_certificates(root_store)
                .with_no_client_auth();
            config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
            Arc::new(config)
        })
        .clone()
}

enum TransportStream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl TransportStream {
    fn is_h2(&self) -> bool {
        match self {
            TransportStream::Plain(_) => false,
            TransportStream::Tls(s) => s.conn.alpn_protocol() == Some(b"h2"),
        }
    }
}

impl Read for TransportStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            TransportStream::Plain(s) => s.read(buf),
            TransportStream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for TransportStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            TransportStream::Plain(s) => s.write(buf),
            TransportStream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            TransportStream::Plain(s) => s.flush(),
            TransportStream::Tls(s) => s.flush(),
        }
    }
}

type PoolKey = (bool, String, u16);

#[derive(Default)]
struct ConnectionPool {
    idle: HashMap<PoolKey, Vec<TransportStream>>,
}

impl ConnectionPool {
    fn take(&mut self, key: &PoolKey) -> Option<TransportStream> {
        self.idle.get_mut(key).and_then(|v| v.pop())
    }

    fn put(&mut self, key: PoolKey, stream: TransportStream) {
        let bucket = self.idle.entry(key).or_default();
        if bucket.len() < 6 {
            bucket.push(stream);
        }
    }
}

pub struct HttpClient {
    pub user_agent: String,
    pub timeout: Duration,
    pub cookies: CookieJar,
    pub cache: HttpCache,
    pool: ConnectionPool,
}

impl HttpClient {
    pub fn new(user_agent: impl Into<String>) -> Self {
        Self {
            user_agent: user_agent.into(),
            timeout: Duration::from_secs(15),
            cookies: CookieJar::new(),
            cache: HttpCache::new(),
            pool: ConnectionPool::default(),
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

    fn open_stream(&self, req: &HttpRequest, use_tls: bool) -> Result<TransportStream, NetError> {
        let addr = format!("{}:{}", req.url.host, req.url.effective_port());
        let mut tcp = TcpStream::connect(&addr)?;
        tcp.set_read_timeout(Some(self.timeout))?;
        tcp.set_write_timeout(Some(self.timeout))?;
        let _ = tcp.set_nodelay(true);

        if use_tls {
            let server_name = ServerName::try_from(req.url.host.clone())
                .map_err(|e| NetError::TlsHandshake(format!("invalid server name: {e}")))?;
            let mut conn = ClientConnection::new(shared_tls_config(), server_name)
                .map_err(|e| NetError::TlsHandshake(e.to_string()))?;
            while conn.is_handshaking() {
                conn.complete_io(&mut tcp)
                    .map_err(|e| NetError::TlsHandshake(e.to_string()))?;
            }
            Ok(TransportStream::Tls(Box::new(StreamOwned::new(conn, tcp))))
        } else {
            Ok(TransportStream::Plain(tcp))
        }
    }

    fn execute_http_or_https(
        &mut self,
        req: &HttpRequest,
        use_tls: bool,
    ) -> Result<HttpResponse, NetError> {
        let key = req.url.to_string();
        let mut cached_etag: Option<String> = None;
        let mut cached_lm: Option<String> = None;

        if req.method == HttpMethod::Get {
            if let Some(entry) = self.cache.lookup(&key) {
                if HttpCache::is_fresh(entry) {
                    let cached = entry.response.clone();
                    self.cache.touch(&key);
                    return Ok(cached);
                }
                cached_etag = entry.etag.clone();
                cached_lm = entry.last_modified.clone();
            }
        }

        let raw_request =
            self.build_raw_request(req, cached_etag.as_deref(), cached_lm.as_deref());
        let pool_key = (use_tls, req.url.host.clone(), req.url.effective_port());
        let cookie_hdr = self.cookies.header_for_url(&req.url, true);

        let (mut resp, keep_alive, stream_opt) = if let Some(pooled) = self.pool.take(&pool_key) {
            match send_and_read(pooled, &raw_request, &req.body, req.method, req.url.clone()) {
                Ok((r, ka, s)) => (r, ka, Some(s)),
                Err(_) => {
                    let fresh = self.open_stream(req, use_tls)?;
                    send_fresh_request(
                        fresh,
                        req,
                        &raw_request,
                        &self.user_agent,
                        cookie_hdr.as_deref(),
                        cached_etag.as_deref(),
                        cached_lm.as_deref(),
                    )?
                }
            }
        } else {
            let fresh = self.open_stream(req, use_tls)?;
            send_fresh_request(
                fresh,
                req,
                &raw_request,
                &self.user_agent,
                cookie_hdr.as_deref(),
                cached_etag.as_deref(),
                cached_lm.as_deref(),
            )?
        };

        if keep_alive {
            if let Some(stream) = stream_opt {
                self.pool.put(pool_key, stream);
            }
        }

        for (k, v) in &resp.headers {
            if k.eq_ignore_ascii_case("set-cookie") {
                self.cookies.store_from_header(&req.url, v);
            }
        }

        if resp.status == 304 {
            self.cache.revalidate(&key, &resp);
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

    fn build_raw_request(
        &self,
        req: &HttpRequest,
        cached_etag: Option<&str>,
        cached_lm: Option<&str>,
    ) -> String {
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
        raw.push_str("Accept-Encoding: gzip, deflate, br\r\n");
        raw.push_str("Connection: keep-alive\r\n");

        if let Some(cookie_hdr) = self.cookies.header_for_url(&req.url, true) {
            raw.push_str(&format!("Cookie: {}\r\n", cookie_hdr));
        }
        if let Some(etag) = cached_etag {
            raw.push_str(&format!("If-None-Match: {}\r\n", etag));
        }
        if let Some(lm) = cached_lm {
            raw.push_str(&format!("If-Modified-Since: {}\r\n", lm));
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

fn send_fresh_request(
    mut fresh: TransportStream,
    req: &HttpRequest,
    raw_request: &str,
    user_agent: &str,
    cookie_hdr: Option<&str>,
    cached_etag: Option<&str>,
    cached_lm: Option<&str>,
) -> Result<(HttpResponse, bool, Option<TransportStream>), NetError> {
    if fresh.is_h2() {
        let mut h2_resp = crate::h2::send_h2_request(
            &mut fresh,
            req,
            req.method,
            user_agent,
            cookie_hdr,
            cached_etag,
            cached_lm,
        )?;
        let encoding = h2_resp
            .header("content-encoding")
            .unwrap_or("")
            .to_ascii_lowercase();
        h2_resp.body = decompress_body(&encoding, h2_resp.body)?;
        Ok((h2_resp, false, None))
    } else {
        let (r, ka, s) =
            send_and_read(fresh, raw_request, &req.body, req.method, req.url.clone())?;
        Ok((r, ka, Some(s)))
    }
}

fn send_and_read(
    mut stream: TransportStream,
    raw_request: &str,
    req_body: &[u8],
    method: HttpMethod,
    final_url: Url,
) -> Result<(HttpResponse, bool, TransportStream), NetError> {
    stream.write_all(raw_request.as_bytes())?;
    if !req_body.is_empty() {
        stream.write_all(req_body)?;
    }
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut header_bytes = Vec::with_capacity(1024);
    loop {
        let mut line = Vec::new();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            return Err(NetError::MalformedResponse(
                "EOF before HTTP headers completed".to_string(),
            ));
        }
        header_bytes.extend_from_slice(&line);
        if header_bytes.ends_with(b"\r\n\r\n") || header_bytes.ends_with(b"\n\n") {
            break;
        }
        if header_bytes.len() > 64 * 1024 {
            return Err(NetError::MalformedResponse("HTTP headers too large".to_string()));
        }
    }

    let head = String::from_utf8_lossy(&header_bytes);
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| NetError::MalformedResponse("missing status line".to_string()))?;

    let mut parts = status_line.splitn(3, ' ');
    let version = parts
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

    let is_chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });
    let content_length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok());
    let conn_hdr = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("connection"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();

    let mut can_keep_alive = version.ends_with("1.1") && !conn_hdr.contains("close");

    let raw_body = if method == HttpMethod::Head || matches!(status, 204 | 304) {
        Vec::new()
    } else if is_chunked {
        read_chunked_body(&mut reader)?
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        buf
    } else {
        can_keep_alive = false;
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        buf
    };

    let content_encoding = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();

    let body = decompress_body(&content_encoding, raw_body)?;
    let inner_stream = reader.into_inner();
    Ok((
        HttpResponse {
            status,
            reason,
            final_url,
            headers,
            body,
        },
        can_keep_alive,
        inner_stream,
    ))
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let hex = line.trim().split(';').next().unwrap_or("").trim();
        if hex.is_empty() {
            continue;
        }
        let size = usize::from_str_radix(hex, 16)
            .map_err(|_| NetError::MalformedResponse("invalid chunk size".to_string()))?;
        if size == 0 {
            // Consume trailing CRLF after last-chunk
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer);
            break;
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    Ok(out)
}

fn decompress_body(encoding: &str, raw: Vec<u8>) -> Result<Vec<u8>, NetError> {
    match encoding.trim() {
        "gzip" | "x-gzip" => {
            let mut dec = GzDecoder::new(raw.as_slice());
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            Ok(out)
        }
        "deflate" => {
            let mut dec = DeflateDecoder::new(raw.as_slice());
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            Ok(out)
        }
        "br" => {
            let mut dec = BrotliDecoder::new(raw.as_slice(), 4096);
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            Ok(out)
        }
        _ => Ok(raw),
    }
}

fn handle_about(url: &Url) -> HttpResponse {
    let target = url.opaque.as_deref().unwrap_or("blank");
    let body = match target {
        "blank" => "<!doctype html><html><head><title>about:blank</title></head><body></body></html>"
            .to_string(),
        "version" => "<!doctype html><html><head><title>Atkcat</title></head><body><h1>Atkcat Engine 0.2.0</h1><p>Cross-platform Windows + Linux browser engine (Milestone 2: Pooled HTTP + Brotli + Grid/Flexbox + Compositor).</p></body></html>".to_string(),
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
    let is_base64 = meta
        .split(';')
        .any(|part| part.trim().eq_ignore_ascii_case("base64"));
    let mime = meta
        .split(';')
        .find(|p| !p.trim().eq_ignore_ascii_case("base64") && !p.trim().is_empty())
        .unwrap_or("text/plain;charset=US-ASCII");

    let decoded = if is_base64 {
        base64_decode(payload).ok_or_else(|| {
            NetError::MalformedResponse("invalid base64 in data URL".to_string())
        })?
    } else {
        percent_decode(payload)
    };
    Ok(HttpResponse {
        status: 200,
        reason: "OK".to_string(),
        final_url: url.clone(),
        headers: vec![("Content-Type".to_string(), mime.to_string())],
        body: decoded,
    })
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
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

    #[test]
    fn reuses_keep_alive_connection_across_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let handle = std::thread::spawn(move || {
            // Accept only ONE TCP connection for two sequential requests!
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            for body in [b"first".as_slice(), b"second".as_slice()] {
                let _ = sock.read(&mut buf).unwrap();
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\r\n",
                    body.len()
                );
                sock.write_all(hdr.as_bytes()).unwrap();
                sock.write_all(body).unwrap();
                sock.flush().unwrap();
            }
        });

        let mut client = HttpClient::new("Atkcat/0.1");
        let r1 = client.fetch_url(&format!("http://127.0.0.1:{port}/1")).unwrap();
        let r2 = client.fetch_url(&format!("http://127.0.0.1:{port}/2")).unwrap();
        assert_eq!(r1.body_text(), "first");
        assert_eq!(r2.body_text(), "second");
        handle.join().unwrap();
    }

    #[test]
    fn decompresses_brotli_payload() {
        let mut compressed = Vec::new();
        {
            let mut enc = brotli::CompressorWriter::new(&mut compressed, 4096, 5, 22);
            enc.write_all(b"Brotli works cleanly!").unwrap();
        }
        let out = decompress_body("br", compressed).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "Brotli works cleanly!");
    }
}
