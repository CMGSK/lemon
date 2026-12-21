use std::sync::LazyLock;

use gpui_kit::{Context, Task, Window};
use tokio::task::JoinError;
use tokio_util::task::AbortOnDropHandle;

use fluxer_client as api;

pub(crate) static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8));
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("failed to start the tokio runtime")
});

/// Runs `future` on Tokio for a GPUI task to await. Dropping the handle, or
/// the task awaiting it, cancels the future. A plain `RUNTIME.spawn` would
/// keep running after the task that awaits it is gone.
pub fn spawn_cancellable<F>(future: F) -> AbortOnDropHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    AbortOnDropHandle::new(RUNTIME.spawn(future))
}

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
    apply_when_done(window, cx, spawn_cancellable(request), apply)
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window, div};
    use tokio::sync::oneshot;

    use super::{RUNTIME, spawn_mutation, spawn_request};
    use fluxer_client as api;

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
