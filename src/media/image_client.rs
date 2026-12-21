use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures::future::BoxFuture;
use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Inner, Request, Response, Url};
use hashlink::LinkedHashMap;
use tokio_util::task::AbortOnDropHandle;

use crate::runtime::RUNTIME;
use lemon_storage::{DiskCache, disk_cache};

/// In-memory hot cache for small repeated media fetches (avatars, icons, SVGs)
/// so cache hits avoid `spawn_blocking` and filesystem syscalls altogether.
const MEM_CACHE_BUDGET: usize = 4 * 1024 * 1024;
const MEM_CACHE_MAX_ITEM: usize = 64 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a download may go without a byte arriving. A slow one that keeps
/// moving has no limit.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Least recently used first, so eviction pops the front.
#[derive(Default)]
struct MemCacheInner {
    entries: LinkedHashMap<String, Bytes>,
    used: usize,
}

#[derive(Default)]
struct MemCache(Mutex<MemCacheInner>);

impl MemCache {
    fn get(&self, key: &str) -> Option<Bytes> {
        self.0.lock().ok()?.entries.to_back(key).cloned()
    }

    fn put(&self, key: String, bytes: Bytes) {
        let len = bytes.len();
        if len == 0 || len > MEM_CACHE_MAX_ITEM {
            return;
        }
        let Ok(mut guard) = self.0.lock() else {
            return;
        };
        let inner = &mut *guard;
        inner.used += len;
        if let Some(previous) = inner.entries.insert(key, bytes) {
            inner.used -= previous.len();
        }
        while inner.used > MEM_CACHE_BUDGET {
            let Some((_, evicted)) = inner.entries.pop_front() else {
                break;
            };
            inner.used -= evicted.len();
        }
    }
}

/// Lets GPUI's `img` load `https://` sources, such as avatars, through
/// reqwest on the same runtime as the API.
pub struct ImageClient {
    http: reqwest::Client,
    cache: Option<Arc<DiskCache>>,
    mem: Arc<MemCache>,
}

impl ImageClient {
    pub fn new() -> Arc<Self> {
        let cache = dirs::cache_dir().and_then(|dir| {
            DiskCache::open_in_background(dir.join("lemon").join("media"), disk_cache::BUDGET).ok()
        });
        Arc::new(Self {
            http: http_client(STALL_TIMEOUT),
            cache,
            mem: Arc::new(MemCache::default()),
        })
    }
}

fn http_client(stall: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(stall)
        .build()
        .expect("the TLS backend starts")
}

impl HttpClient for ImageClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let (parts, body) = request.into_parts();
        let url = parts.uri.to_string();
        let cache = match (&self.cache, &body.0) {
            (Some(cache), Inner::Empty) if parts.method == Method::GET => {
                let key = disk_cache::cache_key(&url);
                if let Some(bytes) = self.mem.get(&key) {
                    return Box::pin(std::future::ready(
                        Response::builder()
                            .body(AsyncBody::from_bytes(bytes))
                            .map_err(Into::into),
                    ));
                }
                Some((cache.clone(), key))
            }
            _ => None,
        };
        let body = match body.0 {
            Inner::Empty => reqwest::Body::default(),
            Inner::Bytes(cursor) => cursor.into_inner().into(),
            Inner::AsyncReader(_) => {
                return Box::pin(async {
                    anyhow::bail!("streamed request bodies are unsupported")
                });
            }
        };
        let http = self.http.clone();
        let mem = self.mem.clone();
        let method = parts.method;
        let headers = parts.headers;
        let response = RUNTIME.spawn(async move {
            if let Some((cache, key)) = &cache {
                let (cache, key_for_io) = (cache.clone(), key.clone());
                if let Ok(Some(bytes)) =
                    tokio::task::spawn_blocking(move || cache.get(&key_for_io)).await
                {
                    let bytes = Bytes::from(bytes);
                    mem.put(key.clone(), bytes.clone());
                    return anyhow::Ok(Response::builder().body(AsyncBody::from_bytes(bytes))?);
                }
            }
            let response = http
                .request(method, url)
                .headers(headers)
                .body(body)
                .send()
                .await?;
            let status = response.status();
            let mut builder = Response::builder().status(status);
            if let Some(headers) = builder.headers_mut() {
                *headers = response.headers().clone();
            }
            let bytes = response.bytes().await?;
            if let Some((cache, key)) = cache
                && status.is_success()
            {
                mem.put(key.clone(), bytes.clone());
                let bytes = bytes.clone();
                tokio::task::spawn_blocking(move || cache.put(&key, &bytes));
            }
            anyhow::Ok(builder.body(AsyncBody::from_bytes(bytes))?)
        });
        // An evicted GPUI load must also stop its Tokio download.
        let response = AbortOnDropHandle::new(response);
        Box::pin(async move { response.await? })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::sync::Arc;
    use std::time::Duration;

    use bytes::Bytes;
    use gpui_kit::http_client::{AsyncBody, HttpClient as _, Request};

    use super::{ImageClient, MEM_CACHE_BUDGET, MEM_CACHE_MAX_ITEM, MemCache, http_client};
    use crate::runtime::RUNTIME;

    fn item(fill: u8) -> Bytes {
        Bytes::from(vec![fill; MEM_CACHE_MAX_ITEM])
    }

    #[test]
    fn the_memory_cache_evicts_the_least_recently_used_item_first() {
        let cache = MemCache::default();
        let fits = MEM_CACHE_BUDGET / MEM_CACHE_MAX_ITEM;
        for key in 0..fits {
            cache.put(key.to_string(), item(1));
        }
        assert!(cache.get("0").is_some());
        cache.put("2".into(), item(2));

        cache.put("new".into(), item(3));

        assert!(
            cache.get("1").is_none(),
            "the least recently used item survived"
        );
        for kept in ["0", "2", "3", "new"] {
            assert!(cache.get(kept).is_some(), "{kept} was evicted");
        }
        assert_eq!(cache.get("2").unwrap()[0], 2);
    }

    #[test]
    fn a_download_that_stalls_fails() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cat.png", listener.local_addr().unwrap());
        let client = ImageClient {
            http: http_client(Duration::from_millis(50)),
            cache: None,
            mem: Arc::default(),
        };
        let request = Request::get(url).body(AsyncBody::empty()).unwrap();
        let download = client.send(request);
        let mut socket = BufReader::new(listener.accept().unwrap().0);
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            socket.read_line(&mut line).unwrap();
        }
        socket
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf")
            .unwrap();

        let answer = RUNTIME
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), download).await });
        assert!(answer.expect("the download never gave up").is_err());
    }

    #[test]
    fn the_memory_cache_stays_within_its_budget() {
        let cache = MemCache::default();
        let fits = MEM_CACHE_BUDGET / MEM_CACHE_MAX_ITEM;
        for key in 0..fits * 3 {
            cache.put(key.to_string(), item(1));
        }
        let held = (0..fits * 3)
            .filter(|key| cache.get(&key.to_string()).is_some())
            .count();
        assert_eq!(held, fits);

        cache.put("big".into(), Bytes::from(vec![0; MEM_CACHE_MAX_ITEM + 1]));
        cache.put("empty".into(), Bytes::new());
        assert!(cache.get("big").is_none() && cache.get("empty").is_none());
    }
}

#[cfg(test)]
mod bench {
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::http_client::{AsyncBody, HttpClient as _, Request};

    use super::{ImageClient, MemCache};
    use crate::runtime::RUNTIME;
    use lemon_storage::{DiskCache, disk_cache};

    #[test]
    #[ignore]
    fn image_client_cache_benchmark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = DiskCache::open(dir.path().to_path_buf(), disk_cache::BUDGET).expect("cache");
        let blob = vec![0xABu8; 16 * 1024];
        let urls: Vec<String> = (0..50)
            .map(|i| format!("https://cdn.example.test/avatars/user_{i}.webp?size=80"))
            .collect();
        for url in &urls {
            let _ = cache.put(&disk_cache::cache_key(url), &blob);
        }
        let client = Arc::new(ImageClient {
            http: reqwest::Client::new(),
            cache: Some(cache),
            mem: Arc::new(MemCache::default()),
        });

        // Warm once so an in-memory cache layer is populated on the hot-hit pass.
        RUNTIME.block_on(async {
            for url in &urls {
                let req = Request::get(url).body(AsyncBody::empty()).unwrap();
                let resp = client.send(req).await.expect("warm hit");
                assert!(resp.status().is_success());
            }
        });

        let requests = 1_000usize;
        let t0 = Instant::now();
        RUNTIME.block_on(async {
            for i in 0..requests {
                let url = &urls[i % urls.len()];
                let req = Request::get(url).body(AsyncBody::empty()).unwrap();
                let resp = client.send(req).await.expect("cache hit");
                assert!(resp.status().is_success());
            }
        });
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        let per_req_us = (elapsed_ms * 1e3) / requests as f64;
        println!(
            "BENCH {{\"requests\":{requests},\"total_ms\":{:.3},\"per_req_us\":{:.3}}}",
            elapsed_ms, per_req_us
        );
    }

    /// Small items fill the 4 MiB budget with thousands of entries, which is
    /// where eviction cost shows.
    #[test]
    #[ignore]
    fn mem_cache_benchmark() {
        let cache = MemCache::default();
        let blob = bytes::Bytes::from(vec![0xABu8; 1024]);
        let keys: Vec<String> = (0..16_384)
            .map(|i| format!("https://cdn.example.test/emojis/{i}.webp?size=48"))
            .collect();
        let resident = super::MEM_CACHE_BUDGET / blob.len();

        let t0 = Instant::now();
        for key in &keys {
            cache.put(key.clone(), blob.clone());
        }
        let evicting_puts = keys.len() - resident;
        let put_us = t0.elapsed().as_secs_f64() * 1e6 / keys.len() as f64;

        let hot = &keys[keys.len() - resident / 2..];
        let gets = 200_000usize;
        let t0 = Instant::now();
        for i in 0..gets {
            assert!(cache.get(&hot[i % hot.len()]).is_some());
        }
        let get_ns = t0.elapsed().as_secs_f64() * 1e9 / gets as f64;
        println!(
            "BENCH {{\"resident\":{resident},\"evicting_puts\":{evicting_puts},\"put_us\":{put_us:.3},\"get_ns\":{get_ns:.1}}}"
        );
    }
}
