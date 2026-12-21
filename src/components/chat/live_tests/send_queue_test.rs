//! Runs the chat view against a local HTTP server with controlled send responses.
//!
//!     cargo test --bin lemon chat::live_tests::send_queue -- --ignored

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use futures::{FutureExt as _, channel::oneshot, future::Either};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Entity, WindowOptions, WindowingRequest,
    application, assets, init, open_window,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use super::super::ChannelView;
use crate::components::channel_list::ChannelSelected;
use crate::components::main_view::MainView;
use crate::components::sign_out_button::SignOutButton;
use crate::runtime::RUNTIME;
use fluxer_client::Client;
use fluxer_model::ChannelKind;
use lemon_components::emoji;

const FILE_BYTES: &[u8] = b"attachment contents for the send queue test";

#[test]
#[ignore = "runs the headless app and a local HTTP server"]
fn queued_messages_survive_switching_channels() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("upload.txt");
    std::fs::write(&path, FILE_BYTES).unwrap();
    let (posts, mut requests) = mpsc::unbounded_channel();
    let (auth, server) = RUNTIME.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = RUNTIME.spawn(serve(listener, origin.clone(), posts));
        let auth = Client::connect(&origin)
            .await
            .unwrap()
            .resume("send-queue-test")
            .await
            .unwrap();
        (auth, server)
    });

    let (done, result) = std::sync::mpsc::channel();
    application()
        .with_windowing(WindowingRequest::Headless)
        .with_assets(assets::AllAssets)
        .run(move |cx| {
            init(cx);
            emoji::init(cx);
            crate::settings::AppSettings::init(cx);
            let window_task = open_window(WindowOptions::default(), cx, move |window, cx| {
                let sign_out = cx.new(|cx| SignOutButton::new(cx));
                cx.new(|cx| MainView::new(&auth, sign_out, window, cx))
            });
            cx.spawn(async move |cx| {
                let (window, main) = window_task.await.unwrap();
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

fn select_channel(id: &str, name: &'static str, main: &Entity<MainView>, cx: &mut AsyncApp) {
    let channel = ChannelSelected {
        id: serde_json::from_value(json!(id)).unwrap(),
        kind: ChannelKind::Text,
        name: name.into(),
        bitrate: None,
        overwrites: std::sync::Arc::default(),
    };
    cx.update(|cx| {
        main.update(cx, |main, cx| main.select_channel_for_test(channel, cx));
    });
}

fn active_chat<'a>(main: &Entity<MainView>, cx: &'a App) -> &'a Entity<ChannelView> {
    main.read(cx)
        .active_chat_for_test()
        .expect("no active chat")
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

struct Post {
    channel: String,
    content_type: String,
    body: Vec<u8>,
    response: oneshot::Sender<(u16, Value)>,
}

impl Post {
    fn nonce(&self, content: &str) -> Result<String> {
        let payload: Value = serde_json::from_slice(&self.body)?;
        ensure!(payload["content"] == content, "unexpected POST: {payload}");
        Ok(payload["nonce"]
            .as_str()
            .context("missing nonce")?
            .to_owned())
    }

    fn respond(self, status: u16, body: Value) -> Result<()> {
        self.response
            .send((status, body))
            .map_err(|_| anyhow::anyhow!("client closed POST for channel {}", self.channel))
    }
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

type History = Arc<Mutex<HashMap<String, Vec<Value>>>>;

async fn serve(listener: TcpListener, origin: String, posts: mpsc::UnboundedSender<Post>) {
    let history = History::default();
    while let Ok((socket, _)) = listener.accept().await {
        let (origin, posts, history) = (origin.clone(), posts.clone(), history.clone());
        RUNTIME.spawn(async move {
            handle_request(socket, &origin, &posts, &history).await.ok();
        });
    }
}

async fn handle_request(
    socket: TcpStream,
    origin: &str,
    posts: &mpsc::UnboundedSender<Post>,
    history: &History,
) -> Result<()> {
    let mut socket = BufReader::new(socket);
    let mut line = String::new();
    socket.read_line(&mut line).await?;
    let mut request = line.split_whitespace();
    let method = request.next().context("missing method")?.to_owned();
    let path = request.next().context("missing path")?.to_owned();
    let mut length = 0;
    let mut content_type = String::new();
    loop {
        line.clear();
        if socket.read_line(&mut line).await? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.trim_end().split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse()?;
            }
            if name.eq_ignore_ascii_case("content-type") {
                content_type = value.trim().to_owned();
            }
        }
    }

    let route = path.split('?').next().unwrap();
    let channel = route
        .strip_prefix("/v1/channels/")
        .and_then(|route| route.strip_suffix("/messages"));
    let (status, body) = match (method.as_str(), route, channel) {
        ("GET", "/.well-known/fluxer", _) => (
            200,
            json!({"api_code_version":1, "endpoints":{"api":origin, "media":origin, "gateway":origin}}),
        ),
        ("GET", "/v1/users/@me", _) => (200, json!({"id":"1","username":"fixture"})),
        ("GET", "/v1/users/@me/guilds", _) => (200, json!([])),
        ("GET", _, Some(channel)) => (
            200,
            Value::Array(
                history
                    .lock()
                    .unwrap()
                    .get(channel)
                    .into_iter()
                    .flatten()
                    .rev()
                    .cloned()
                    .collect(),
            ),
        ),
        ("POST", _, Some(channel)) => {
            let mut body = vec![0; length];
            socket.read_exact(&mut body).await?;
            let (response, reply) = oneshot::channel();
            posts.send(Post {
                channel: channel.to_owned(),
                content_type,
                body,
                response,
            })?;
            let (status, body) = reply.await?;
            if status == 200 {
                history
                    .lock()
                    .unwrap()
                    .entry(channel.to_owned())
                    .or_default()
                    .push(body.clone());
            }
            (status, body)
        }
        _ => (404, json!({})),
    };
    let body = body.to_string();
    let response = format!(
        "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.get_mut().write_all(response.as_bytes()).await?;
    Ok(())
}
