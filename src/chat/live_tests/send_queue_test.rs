//! Runs the chat view against a local HTTP server with controlled send responses.

use std::path::Path;

use anyhow::{Result, ensure};
use gpui_kit::{AnyWindowHandle, AsyncApp, Entity};
use serde_json::json;

use super::app::{Fixture, active_chat, next_post, run, select_channel, sent, wait_for_deliveries};
use crate::shell::main_view::MainView;

const FILE_BYTES: &[u8] = b"attachment contents for the send queue test";

#[test]
fn queued_messages_survive_switching_channels() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("upload.txt");
    std::fs::write(&path, FILE_BYTES).unwrap();
    run(async move |fixture, cx| run_scenario(fixture, &path, cx).await);
}

async fn run_scenario(fixture: &mut Fixture, upload_path: &Path, cx: &mut AsyncApp) -> Result<()> {
    let (window, main) = (fixture.window, &fixture.main);
    let requests = &mut fixture.posts;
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
    cx.update(|cx| main.update(cx, |main, _| main.evict_cached_chats_for_test()));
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
    // What was sent goes above what was not.
    second.respond(200, sent("12", "10", "second follow-up", &second_nonce))?;
    wait_for_deliveries(main, &["sent", "sent", "failed"], cx).await;

    cx.update(|cx| {
        active_chat(main, cx)
            .clone()
            .update(cx, |chat, cx| chat.retry_for_test(2, cx));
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
