//! Asynchronous multi-threaded resource loader (CSS, images, scripts, fonts)
//! using a lightweight worker pool with zero async-runtime overhead.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::http::{HttpClient, HttpResponse, NetError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Stylesheet,
    Image,
    Script,
    Font,
    Fetch,
}

#[derive(Debug, Clone)]
pub struct ResourceRequest {
    pub id: u64,
    pub kind: ResourceKind,
    pub url: String,
}

#[derive(Debug)]
pub struct ResourceResult {
    pub id: u64,
    pub kind: ResourceKind,
    pub url: String,
    pub response: Result<HttpResponse, NetError>,
}

pub struct AsyncResourceLoader {
    tx: Option<Sender<ResourceRequest>>,
    rx: Receiver<ResourceResult>,
    workers: Vec<JoinHandle<()>>,
}

impl AsyncResourceLoader {
    pub fn new(user_agent: impl Into<String>, num_workers: usize) -> Self {
        let ua = user_agent.into();
        let (req_tx, req_rx) = mpsc::channel::<ResourceRequest>();
        let (res_tx, res_rx) = mpsc::channel::<ResourceResult>();
        let shared_rx = Arc::new(Mutex::new(req_rx));

        let count = num_workers.max(1).min(8);
        let mut workers = Vec::with_capacity(count);
        for _ in 0..count {
            let rx = Arc::clone(&shared_rx);
            let tx = res_tx.clone();
            let worker_ua = ua.clone();
            workers.push(thread::spawn(move || {
                let mut client = HttpClient::new(worker_ua);
                loop {
                    let job = {
                        let guard = match rx.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        guard.recv()
                    };
                    let Ok(req) = job else {
                        break;
                    };
                    let response = client.fetch_url(&req.url);
                    if tx
                        .send(ResourceResult {
                            id: req.id,
                            kind: req.kind,
                            url: req.url,
                            response,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }

        Self {
            tx: Some(req_tx),
            rx: res_rx,
            workers,
        }
    }

    pub fn enqueue(&self, req: ResourceRequest) -> bool {
        self.tx.as_ref().map(|t| t.send(req).is_ok()).unwrap_or(false)
    }

    pub fn try_recv(&self) -> Option<ResourceResult> {
        self.rx.try_recv().ok()
    }

    /// Fetches a batch of resources concurrently across the worker pool and collects all results.
    pub fn fetch_batch(&self, requests: Vec<ResourceRequest>) -> Vec<ResourceResult> {
        let total = requests.len();
        if total == 0 {
            return Vec::new();
        }
        for req in requests {
            let _ = self.enqueue(req);
        }
        let mut results = Vec::with_capacity(total);
        for _ in 0..total {
            if let Ok(res) = self.rx.recv() {
                results.push(res);
            }
        }
        results
    }
}

impl Drop for AsyncResourceLoader {
    fn drop(&mut self) {
        self.tx.take();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn fetches_multiple_resources_concurrently() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf);
                let body = b"body { color: #111; }";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).unwrap();
                sock.write_all(body).unwrap();
            }
        });

        let loader = AsyncResourceLoader::new("Atkcat/0.1", 2);
        let results = loader.fetch_batch(vec![
            ResourceRequest {
                id: 1,
                kind: ResourceKind::Stylesheet,
                url: format!("http://127.0.0.1:{port}/a.css"),
            },
            ResourceRequest {
                id: 2,
                kind: ResourceKind::Stylesheet,
                url: format!("http://127.0.0.1:{port}/b.css"),
            },
        ]);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.response.as_ref().unwrap().status == 200));
        server.join().unwrap();
    }
}
