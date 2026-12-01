use std::sync::LazyLock;

use gpui_kit::{Context, Task, Window};

use crate::api;

static RUNTIME: LazyLock<tokio::runtime::Runtime> =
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
