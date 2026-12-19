use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use bytes::Bytes;
use futures::future::BoxFuture;
use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Inner, Request, Response, Url};
use gpui_kit::{Context, Task, Window};

use crate::api;
use crate::disk_cache::{self, DiskCache};

/// In-memory hot cache for small repeated media fetches (avatars, icons, SVGs)
/// so cache hits avoid `spawn_blocking` and filesystem syscalls altogether.
const MEM_CACHE_BUDGET: usize = 4 * 1024 * 1024;
const MEM_CACHE_MAX_ITEM: usize = 64 * 1024;

pub(crate) static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8));
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("failed to start the tokio runtime")
});

/// Dropping the returned task drops the result unseen, so a view that keeps
/// only its latest task never applies a stale response.
pub fn spawn_request<V, T>(
    window: &Window,
    cx: &mut Context<V>,
    request: impl Future<Output = api::Result<T>> + Send + 'static,
    apply: impl FnOnce(&mut V, api::Result<T>, &mut Window, &mut Context<V>) + 'static,
) -> Task<()>
where
    V: 'static,
    T: Send + 'static,
{
    let handle = RUNTIME.spawn(request);
    cx.spawn_in(window, async move |view, cx| {
        let result = handle.await.unwrap_or_else(|error| Err(error.into()));
        view.update_in(cx, |view, window, cx| apply(view, result, window, cx))
            .ok();
    })
}

#[derive(Default)]
struct MemCacheInner {
    entries: HashMap<String, (Bytes, u64)>,
    used: usize,
    tick: u64,
}

#[derive(Default)]
struct MemCache(Mutex<MemCacheInner>);

impl MemCache {
    fn get(&self, key: &str) -> Option<Bytes> {
        let mut inner = self.0.lock().ok()?;
        let next_tick = inner.tick.wrapping_add(1);
        inner.tick = next_tick;
        let entry = inner.entries.get_mut(key)?;
        entry.1 = next_tick;
        Some(entry.0.clone())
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
        let tick = inner.tick.wrapping_add(1);
        inner.tick = tick;
        if let Some((prev, prev_tick)) = inner.entries.get_mut(&key) {
            inner.used = inner.used - prev.len() + len;
            *prev = bytes;
            *prev_tick = tick;
        } else {
            inner.used += len;
            inner.entries.insert(key, (bytes, tick));
        }
        while inner.used > MEM_CACHE_BUDGET {
            let Some(oldest) = inner
                .entries
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((evicted, _)) = inner.entries.remove(&oldest) {
                inner.used = inner.used.saturating_sub(evicted.len());
            }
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
            DiskCache::open_async(dir.join("lemon").join("media"), disk_cache::BUDGET).ok()
        });
        Arc::new(Self {
            http: reqwest::Client::new(),
            cache,
            mem: Arc::new(MemCache::default()),
        })
    }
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
        let response = tokio_util::task::AbortOnDropHandle::new(response);
        Box::pin(async move { response.await? })
    }
}

#[cfg(test)]
mod bench {
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::http_client::{AsyncBody, HttpClient as _, Request};

    use super::{ImageClient, MemCache, RUNTIME};
    use crate::disk_cache::{self, DiskCache};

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
}
