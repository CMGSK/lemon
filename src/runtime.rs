use std::sync::{Arc, LazyLock};

use futures::future::BoxFuture;
use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Inner, Request, Response, Url};
use gpui_kit::{Context, Task, Window};

use crate::api;
use crate::disk_cache::{self, DiskCache};

pub(crate) static RUNTIME: LazyLock<tokio::runtime::Runtime> =
    LazyLock::new(|| tokio::runtime::Runtime::new().expect("failed to start the tokio runtime"));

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

/// Lets GPUI's `img` load `https://` sources, such as avatars, through
/// reqwest on the same runtime as the API.
pub struct ImageClient {
    http: reqwest::Client,
    cache: Option<Arc<DiskCache>>,
}

impl ImageClient {
    pub fn new() -> Arc<Self> {
        let cache = dirs::cache_dir().and_then(|dir| {
            DiskCache::open(dir.join("lemon").join("media"), disk_cache::BUDGET).ok()
        });
        Arc::new(Self {
            http: reqwest::Client::new(),
            cache,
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
        let cache = match (&self.cache, &body.0) {
            (Some(cache), Inner::Empty) if parts.method == Method::GET => {
                Some((cache.clone(), disk_cache::cache_key(&parts.uri.to_string())))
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
        let request = self
            .http
            .request(parts.method, parts.uri.to_string())
            .headers(parts.headers)
            .body(body);
        let response = RUNTIME.spawn(async move {
            if let Some((cache, key)) = &cache {
                let (cache, key) = (cache.clone(), key.clone());
                if let Ok(Some(bytes)) = tokio::task::spawn_blocking(move || cache.get(&key)).await
                {
                    return anyhow::Ok(
                        Response::builder().body(AsyncBody::from_bytes(bytes.into()))?,
                    );
                }
            }
            let response = request.send().await?;
            let status = response.status();
            let mut builder = Response::builder().status(status);
            if let Some(headers) = builder.headers_mut() {
                *headers = response.headers().clone();
            }
            let bytes = response.bytes().await?;
            if let Some((cache, key)) = cache
                && status.is_success()
            {
                let bytes = bytes.clone();
                tokio::task::spawn_blocking(move || cache.put(&key, &bytes));
            }
            anyhow::Ok(builder.body(AsyncBody::from_bytes(bytes))?)
        });
        Box::pin(async move { response.await? })
    }
}
