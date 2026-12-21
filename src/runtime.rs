use std::sync::{Arc, LazyLock, Mutex};

use bytes::Bytes;
use futures::future::BoxFuture;
use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Inner, Request, Response, Url};
use gpui_kit::{Context, Task, Window};
use hashlink::LinkedHashMap;
use tokio::task::JoinError;
use tokio_util::task::AbortOnDropHandle;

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

/// Runs a read on Tokio and hands its result to the view. Dropping the
/// returned task cancels the request, so a view that keeps only its latest
/// task neither applies a stale response nor leaves the old request running.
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
    let request = AbortOnDropHandle::new(RUNTIME.spawn(request));
    apply_when_done(window, cx, request, apply)
}

/// Like [`spawn_request`], for a change the server should see through even if
/// the view goes away: dropping the task skips `apply` but the request runs on.
pub fn spawn_mutation<V, T>(
    window: &Window,
    cx: &mut Context<V>,
    request: impl Future<Output = api::Result<T>> + Send + 'static,
    apply: impl FnOnce(&mut V, api::Result<T>, &mut Window, &mut Context<V>) + 'static,
) -> Task<()>
where
    V: 'static,
    T: Send + 'static,
{
    apply_when_done(window, cx, RUNTIME.spawn(request), apply)
}

fn apply_when_done<V, T>(
    window: &Window,
    cx: &mut Context<V>,
    request: impl Future<Output = Result<api::Result<T>, JoinError>> + 'static,
    apply: impl FnOnce(&mut V, api::Result<T>, &mut Window, &mut Context<V>) + 'static,
) -> Task<()>
where
    V: 'static,
    T: 'static,
{
    cx.spawn_in(window, async move |view, cx| {
        let result = request.await.unwrap_or_else(|error| Err(error.into()));
        view.update_in(cx, |view, window, cx| apply(view, result, window, cx))
            .ok();
    })
}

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
        let response = AbortOnDropHandle::new(response);
        Box::pin(async move { response.await? })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window, div};
    use tokio::sync::oneshot;

    use bytes::Bytes;

    use super::{
        MEM_CACHE_BUDGET, MEM_CACHE_MAX_ITEM, MemCache, RUNTIME, spawn_mutation, spawn_request,
    };
    use crate::api;

    struct Idle;

    impl Render for Idle {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// Resolves once the sender is dropped, or gives up after a generous bound.
    fn dropped(receiver: oneshot::Receiver<()>) -> bool {
        RUNTIME
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), receiver).await })
            .is_ok()
    }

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

        assert!(cache.get("1").is_none(), "the oldest untouched item stays");
        for kept in ["0", "2", "3", "new"] {
            assert!(cache.get(kept).is_some(), "{kept} was evicted");
        }
        assert_eq!(cache.get("2").unwrap()[0], 2);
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

    #[gpui_kit::test]
    fn dropping_a_request_task_cancels_the_request(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Idle);
        let (alive, gone) = oneshot::channel::<()>();
        let task = cx.update(|window, cx| {
            view.update(cx, |_, cx| {
                spawn_request(
                    window,
                    cx,
                    async move {
                        let _alive = alive;
                        std::future::pending::<api::Result<()>>().await
                    },
                    |_, _, _, _| {},
                )
            })
        });
        drop(task);
        cx.run_until_parked();
        assert!(
            dropped(gone),
            "the request kept running after its task was dropped"
        );
    }

    #[gpui_kit::test]
    fn a_mutation_finishes_after_its_task_is_dropped(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Idle);
        let (release, released) = oneshot::channel::<()>();
        let (finish, finished) = oneshot::channel::<()>();
        let task = cx.update(|window, cx| {
            view.update(cx, |_, cx| {
                spawn_mutation(
                    window,
                    cx,
                    async move {
                        released.await.ok();
                        finish.send(()).ok();
                        Ok(())
                    },
                    |_, _, _, _| {},
                )
            })
        });
        drop(task);
        cx.run_until_parked();
        release.send(()).expect("the mutation was cancelled");
        let outcome = RUNTIME
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), finished).await });
        assert!(matches!(outcome, Ok(Ok(()))), "the mutation did not finish");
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
