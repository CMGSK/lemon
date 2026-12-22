use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use futures::{FutureExt as _, channel::oneshot, future::Either};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Entity, Task, WindowOptions, WindowingRequest,
    application, assets, init, open_window,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use super::super::ChannelView;
use crate::auth::sign_out_button::SignOutButton;
use crate::channel_list::ChannelSelected;
use crate::runtime::RUNTIME;
use crate::shell::main_view::MainView;
use fluxer_client::{Authenticated, Client};
use fluxer_model::ChannelKind;
use lemon_components::emoji;

pub(super) struct Fixture {
    pub(super) window: AnyWindowHandle,
    pub(super) main: Entity<MainView>,
    pub(super) posts: mpsc::UnboundedReceiver<Post>,
    pub(super) reactions: mpsc::UnboundedReceiver<Reacting>,
    pub(super) history: History,
    pub(super) guilds: Guilds,
    auth: Rc<Authenticated>,
}

pub(super) fn run(scenario: impl AsyncFnOnce(&mut Fixture, &mut AsyncApp) -> Result<()> + 'static) {
    let (sender, posts) = mpsc::unbounded_channel();
    let (reacting, reactions) = mpsc::unbounded_channel();
    let history = History::default();
    let guilds = Guilds::default();
    let served = (history.clone(), guilds.clone());
    let (auth, server) = RUNTIME.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = RUNTIME.spawn(serve(listener, origin.clone(), (sender, reacting), served));
        let auth = Client::connect(&origin)
            .await
            .unwrap()
            .resume("live-chat-test")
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
            let auth = Rc::new(auth);
            let window_task = open_main(auth.clone(), cx);
            cx.spawn(async move |cx| {
                let (window, main) = window_task.await.unwrap();
                let timeout = cx.background_executor().timer(Duration::from_secs(10));
                let mut fixture = Fixture {
                    window,
                    main,
                    posts,
                    reactions,
                    history,
                    guilds,
                    auth,
                };
                let scenario = scenario(&mut fixture, cx);
                let outcome = match futures::future::select(
                    Box::pin(std::panic::AssertUnwindSafe(scenario).catch_unwind()),
                    timeout,
                )
                .await
                {
                    Either::Left((outcome, _)) => outcome,
                    Either::Right(_) => Ok(Err(anyhow::anyhow!("the scenario timed out"))),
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

fn open_main(
    auth: Rc<Authenticated>,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<MainView>)>> {
    open_window(WindowOptions::default(), cx, move |window, cx| {
        let sign_out = cx.new(|_| SignOutButton::default());
        cx.new(|cx| MainView::new(&auth, sign_out, window, cx))
    })
}

impl Fixture {
    pub(super) fn instance(&self) -> &str {
        self.auth.session.instance()
    }

    pub(super) async fn restart(&mut self, cx: &mut AsyncApp) -> Result<()> {
        let auth = self.auth.clone();
        (self.window, self.main) = cx.update(|cx| open_main(auth, cx)).await?;
        Ok(())
    }
}

pub(super) fn select_channel(
    id: &str,
    name: &'static str,
    main: &Entity<MainView>,
    cx: &mut AsyncApp,
) {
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

pub(super) fn active_chat<'a>(main: &Entity<MainView>, cx: &'a App) -> &'a Entity<ChannelView> {
    main.read(cx)
        .active_chat_for_test()
        .expect("no active chat")
}

pub(super) async fn wait_for_deliveries(
    main: &Entity<MainView>,
    expected: &[&str],
    cx: &mut AsyncApp,
) {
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

pub(super) struct Reacting {
    pub(super) method: String,
    response: oneshot::Sender<u16>,
}

impl Reacting {
    pub(super) fn respond(self, status: u16) -> Result<()> {
        self.response
            .send(status)
            .map_err(|_| anyhow::anyhow!("client gave up on its reaction"))
    }
}

type Held = (mpsc::UnboundedSender<Post>, mpsc::UnboundedSender<Reacting>);

pub(super) struct Post {
    channel: String,
    pub(super) content_type: String,
    pub(super) body: Vec<u8>,
    response: oneshot::Sender<(u16, Value)>,
}

impl Post {
    pub(super) fn nonce(&self, content: &str) -> Result<String> {
        let payload: Value = serde_json::from_slice(&self.body)?;
        ensure!(payload["content"] == content, "unexpected POST: {payload}");
        Ok(payload["nonce"]
            .as_str()
            .context("missing nonce")?
            .to_owned())
    }

    pub(super) fn respond(self, status: u16, body: Value) -> Result<()> {
        self.response
            .send((status, body))
            .map_err(|_| anyhow::anyhow!("client closed POST for channel {}", self.channel))
    }
}

pub(super) async fn next_post(
    requests: &mut mpsc::UnboundedReceiver<Post>,
    channel: &str,
) -> Result<Post> {
    let post = requests.recv().await.context("test HTTP server stopped")?;
    ensure!(
        post.channel == channel,
        "expected POST for {channel}, got {}",
        post.channel
    );
    Ok(post)
}

pub(super) fn sent(id: &str, channel: &str, content: &str, nonce: &str) -> Value {
    json!({
        "id": id, "channel_id": channel, "type": 0, "timestamp": "2026-01-01T10:00:00Z",
        "author": {"id": "1", "username": "fixture"}, "content": content, "nonce": nonce,
    })
}

#[derive(Clone, Default)]
pub(super) struct History(Arc<Mutex<HashMap<String, Vec<Value>>>>);

impl History {
    pub(super) fn push(&self, channel: &str, message: Value) {
        let mut channels = self.0.lock().unwrap();
        channels
            .entry(channel.to_owned())
            .or_default()
            .push(message);
    }

    fn newest_first(&self, channel: &str) -> Vec<Value> {
        let channels = self.0.lock().unwrap();
        channels
            .get(channel)
            .into_iter()
            .flatten()
            .rev()
            .cloned()
            .collect()
    }
}

#[derive(Clone, Default)]
pub(super) struct Guilds(Arc<Mutex<Vec<Value>>>);

impl Guilds {
    pub(super) fn set(&self, guilds: Vec<Value>) {
        *self.0.lock().unwrap() = guilds;
    }

    fn list(&self) -> Vec<Value> {
        self.0.lock().unwrap().clone()
    }
}

async fn serve(listener: TcpListener, origin: String, held: Held, state: (History, Guilds)) {
    while let Ok((socket, _)) = listener.accept().await {
        let (origin, held, state) = (origin.clone(), held.clone(), state.clone());
        RUNTIME.spawn(async move {
            handle_request(socket, &origin, &held, &state).await.ok();
        });
    }
}

async fn handle_request(
    socket: TcpStream,
    origin: &str,
    (posts, reactions): &Held,
    (history, guilds): &(History, Guilds),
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
        ("GET", "/v1/users/@me/guilds", _) => (200, Value::Array(guilds.list())),
        ("GET", _, Some(channel)) => (200, Value::Array(history.newest_first(channel))),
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
                history.push(channel, body.clone());
            }
            (status, body)
        }
        ("PUT" | "DELETE", route, _) if route.contains("/reactions/") => {
            let (response, reply) = oneshot::channel();
            reactions.send(Reacting {
                method: method.clone(),
                response,
            })?;
            (reply.await?, json!({}))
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
