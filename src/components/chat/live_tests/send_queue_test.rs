//! Runs the chat view against a local HTTP server with controlled send responses.
//!
//!     cargo test --bin lemon chat::live_tests::send_queue -- --ignored

use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use futures::{FutureExt as _, future::Either};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, AsyncApp, Entity, WindowOptions, WindowingRequest,
    application, assets, init, open_window,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::fake_server::{self, Files, History, Post};
use super::{active_chat, select_channel};
use crate::components::main_view::MainView;
use crate::components::sign_out_button::SignOutButton;
use crate::emoji;

const FILE_BYTES: &[u8] = b"attachment contents for the send queue test";

#[test]
#[ignore = "runs the headless app and a local HTTP server"]
fn queued_messages_survive_switching_channels() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("upload.txt");
    std::fs::write(&path, FILE_BYTES).unwrap();
    let (posts, mut requests) = mpsc::unbounded_channel();
    let (_, auth, server) = fake_server::start(History::default(), Files::new(), posts);

    let (done, result) = std::sync::mpsc::channel();
    application()
        .with_windowing(WindowingRequest::Headless)
        .with_assets(assets::AllAssets)
        .run(move |cx| {
            init(cx);
            emoji::init(cx);
            crate::settings::AppSettings::init(cx);
            let (window, main) = open_window(WindowOptions::default(), cx, |window, cx| {
                let sign_out = cx.new(|cx| SignOutButton::new(cx));
                cx.new(|cx| MainView::new(&auth, sign_out, window, cx))
            })
            .unwrap();
            cx.spawn(async move |cx| {
                let timeout = cx.background_executor().timer(Duration::from_secs(10));
                let scenario = run_scenario(window, &main, &path, &mut requests, cx);
                let outcome = match futures::future::select(
                    Box::pin(std::panic::AssertUnwindSafe(scenario).catch_unwind()),
                    timeout,
                )
                .await
                {
                    Either::Left((outcome, _)) => outcome,
                    Either::Right(_) => Ok(Err(anyhow::anyhow!("send queue scenario timed out"))),
                };
                done.send(outcome).unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    server.abort();
    match result.recv().unwrap() {
        Ok(outcome) => outcome.unwrap(),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

async fn run_scenario(
    window: AnyWindowHandle,
    main: &Entity<MainView>,
    upload_path: &Path,
    requests: &mut mpsc::UnboundedReceiver<Post>,
    cx: &mut AsyncApp,
) -> Result<()> {
    select_channel("10", "alpha", main, cx);
    submit("upload", Some(upload_path), window, main, cx)?;
    let upload = next_post(requests, "10").await?;
    ensure!(upload.content_type.starts_with("multipart/form-data;"));
    ensure!(
        upload
            .body
            .windows(FILE_BYTES.len())
            .any(|part| part == FILE_BYTES)
    );
    let multipart = std::str::from_utf8(&upload.body)?;
    ensure!(multipart.contains("filename=\"upload.txt\""));
    ensure!(multipart.contains(r#""content":"upload""#));

    submit("first follow-up", None, window, main, cx)?;
    submit("second follow-up", None, window, main, cx)?;
    let alpha = cx.update(|cx| active_chat(main, cx).downgrade());
    select_channel("20", "beta", main, cx);
    submit("other channel", None, window, main, cx)?;
    submit("other follow-up", None, window, main, cx)?;

    // Alpha's response is held. Beta must reach the server first, and
    // neither alpha follow-up may go out early.
    let beta = next_post(requests, "20").await?;
    let beta_nonce = beta.nonce("other channel")?;
    beta.respond(200, sent("21", "20", "other channel", &beta_nonce))?;
    let beta_follow_up = next_post(requests, "20").await?;
    let beta_follow_up_nonce = beta_follow_up.nonce("other follow-up")?;
    beta_follow_up.respond(
        200,
        sent("22", "20", "other follow-up", &beta_follow_up_nonce),
    )?;
    wait_for_deliveries(main, &["sent", "sent"], cx).await;
    ensure!(
        alpha.upgrade().is_none(),
        "the original alpha view still exists"
    );

    upload.respond(200, sent("11", "10", "upload", ""))?;
    let first = next_post(requests, "10").await?;
    let first_nonce = first.nonce("first follow-up")?;
    first.respond(
        500,
        json!({"message":"test failure", "code":"TEST_FAILURE"}),
    )?;
    let second = next_post(requests, "10").await?;
    let second_nonce = second.nonce("second follow-up")?;

    // The failed send and the in-flight send both survive reopening alpha.
    select_channel("10", "alpha", main, cx);
    wait_for_deliveries(main, &["sent", "failed", "sending"], cx).await;
    second.respond(200, sent("12", "10", "second follow-up", &second_nonce))?;
    wait_for_deliveries(main, &["sent", "failed", "sent"], cx).await;

    cx.update(|cx| {
        active_chat(main, cx)
            .clone()
            .update(cx, |chat, cx| chat.retry_for_test(1, cx));
    });
    let retry = next_post(requests, "10").await?;
    ensure!(retry.nonce("first follow-up")? == first_nonce);
    retry.respond(200, sent("13", "10", "first follow-up", &first_nonce))?;
    wait_for_deliveries(main, &["sent", "sent", "sent"], cx).await;
    Ok(())
}

fn submit(
    text: &str,
    path: Option<&Path>,
    window: AnyWindowHandle,
    main: &Entity<MainView>,
    cx: &mut AsyncApp,
) -> Result<()> {
    window.update(cx, |_, window, cx| {
        active_chat(main, cx)
            .clone()
            .update(cx, |chat, cx| chat.submit_for_test(text, path, window, cx))
    })?
}

async fn wait_for_deliveries(main: &Entity<MainView>, expected: &[&str], cx: &mut AsyncApp) {
    for _ in 0..100 {
        let deliveries = cx.update(|cx| active_chat(main, cx).read(cx).deliveries_for_test());
        if deliveries == expected {
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    let deliveries = cx.update(|cx| active_chat(main, cx).read(cx).deliveries_for_test());
    assert_eq!(deliveries, expected);
}

async fn next_post(requests: &mut mpsc::UnboundedReceiver<Post>, channel: &str) -> Result<Post> {
    let post = requests.recv().await.context("test HTTP server stopped")?;
    ensure!(
        post.channel == channel,
        "expected POST for {channel}, got {}",
        post.channel
    );
    Ok(post)
}

fn sent(id: &str, channel: &str, content: &str, nonce: &str) -> Value {
    json!({
        "id": id, "channel_id": channel, "type": 0, "timestamp": "2026-01-01T10:00:00Z",
        "author": {"id": "1", "username": "fixture"}, "content": content, "nonce": nonce,
    })
}
