//! A local stand-in for the API: discovery, the signed-in user, channel
//! history, files under `/files/`, and POSTed messages handed to the test.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, ensure};
use futures::channel::oneshot;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use crate::api::{Authenticated, Client};
use crate::runtime::RUNTIME;

/// Messages each channel has, oldest first, by channel id.
pub type History = Arc<Mutex<HashMap<String, Vec<Value>>>>;

/// File bodies and their content types, by path under `/files/`.
pub type Files = HashMap<String, (&'static str, Vec<u8>)>;

pub struct Post {
    pub channel: String,
    pub content_type: String,
    pub body: Vec<u8>,
    response: oneshot::Sender<(u16, Value)>,
}

impl Post {
    pub fn nonce(&self, content: &str) -> Result<String> {
        let payload: Value = serde_json::from_slice(&self.body)?;
        ensure!(payload["content"] == content, "unexpected POST: {payload}");
        Ok(payload["nonce"]
            .as_str()
            .context("missing nonce")?
            .to_owned())
    }

    pub fn respond(self, status: u16, body: Value) -> Result<()> {
        self.response
            .send((status, body))
            .map_err(|_| anyhow::anyhow!("client closed POST for channel {}", self.channel))
    }
}

/// Starts the server on a free port, signs in to it, and returns its origin.
pub fn start(
    history: History,
    files: Files,
    posts: mpsc::UnboundedSender<Post>,
) -> (String, Authenticated, tokio::task::JoinHandle<()>) {
    RUNTIME.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = RUNTIME.spawn(serve(listener, origin.clone(), history, files, posts));
        let auth = Client::connect(&origin)
            .await
            .unwrap()
            .resume("live-test")
            .await
            .unwrap();
        (origin, auth, server)
    })
}

async fn serve(
    listener: TcpListener,
    origin: String,
    history: History,
    files: Files,
    posts: mpsc::UnboundedSender<Post>,
) {
    let files = Arc::new(files);
    while let Ok((socket, _)) = listener.accept().await {
        let (origin, posts, history, files) = (
            origin.clone(),
            posts.clone(),
            history.clone(),
            files.clone(),
        );
        RUNTIME.spawn(async move {
            handle_request(socket, &origin, &posts, &history, &files)
                .await
                .ok();
        });
    }
}

async fn handle_request(
    socket: TcpStream,
    origin: &str,
    posts: &mpsc::UnboundedSender<Post>,
    history: &History,
    files: &Files,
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
    if let Some((kind, bytes)) = route
        .strip_prefix("/files/")
        .and_then(|name| files.get(name))
    {
        return respond(socket.get_mut(), 200, kind, bytes).await;
    }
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
    respond(
        socket.get_mut(),
        status,
        "application/json",
        body.to_string().as_bytes(),
    )
    .await
}

async fn respond(socket: &mut TcpStream, status: u16, kind: &str, body: &[u8]) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body).await?;
    Ok(())
}
