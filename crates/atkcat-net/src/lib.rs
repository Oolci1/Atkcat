//! Networking, URL parsing, HTTP/1.1 transport, cookies, and caching for Atkcat.

pub mod cache;
pub mod cookie;
pub mod http;
pub mod url;

pub use cache::HttpCache;
pub use cookie::{Cookie, CookieJar, SameSite};
pub use http::{HttpClient, HttpMethod, HttpRequest, HttpResponse, NetError};
pub use url::{Url, UrlError};
