//! Networking, URL parsing, HTTP/1.1+Keep-Alive & TLS transport, Brotli/Gzip, cookies, caching, and async loader.

pub mod cache;
pub mod cookie;
pub mod h2;
pub mod http;
pub mod loader;
pub mod url;

pub use cache::HttpCache;
pub use cookie::{Cookie, CookieJar, SameSite};
pub use http::{HttpClient, HttpMethod, HttpRequest, HttpResponse, NetError};
pub use loader::{AsyncResourceLoader, ResourceKind, ResourceRequest, ResourceResult};
pub use url::{Url, UrlError};
