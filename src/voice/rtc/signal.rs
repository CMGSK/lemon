//! Lightweight LiveKit dual-PC WebSocket signaling client over
//! `tokio-tungstenite` and `livekit-protocol` (`prost`).

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, anyhow, bail};
use futures::{SinkExt as _, StreamExt as _};
use livekit_protocol as proto;
use prost::Message as _;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, HeaderValue};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_PING_TIMEOUT: Duration = Duration::from_secs(20);
const PROTOCOL_VERSION: u32 = 15;

pub(crate) fn voice_debug() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("LEMON_VOICE_DEBUG").as_deref() == Ok("1"))
}

pub type SignalEvents = mpsc::Receiver<SignalEvent>;

#[derive(Debug, thiserror::Error)]
#[error("LiveKit ended the session ({0:?})")]
pub(super) struct Terminated(proto::DisconnectReason);

pub enum SignalEvent {
    Message(Box<proto::signal_response::Message>),
    Close(String),
}

enum Outgoing {
    Signal(Box<proto::signal_request::Message>),
    Close(oneshot::Sender<()>),
}

pub struct SignalClient {
    tx: mpsc::Sender<Outgoing>,
    driver: tokio::task::AbortHandle,
}

impl SignalClient {
    pub async fn connect(
        url: &str,
        token: &str,
        auto_subscribe: bool,
    ) -> Result<(Arc<Self>, proto::JoinResponse, SignalEvents)> {
        let mut ws = open(build_rtc_url(url, auto_subscribe)?, token).await?;
        let join = tokio::time::timeout(JOIN_TIMEOUT, read_handshake(&mut ws, false))
            .await
            .context("LiveKit join timeout")??;
        if voice_debug() {
            eprintln!(
                "voice: received LiveKit JoinResponse ({} ICE servers)",
                join.ice_servers.len()
            );
        }
        let (client, events) = Self::start(ws, join.ping_interval, join.ping_timeout);
        Ok((client, join, events))
    }

    pub async fn resume(
        url: &str,
        token: &str,
        auto_subscribe: bool,
        sid: &str,
    ) -> Result<(Arc<Self>, SignalEvents)> {
        let mut url = reqwest::Url::parse(&build_rtc_url(url, auto_subscribe)?)?;
        url.query_pairs_mut()
            .append_pair("reconnect", "1")
            .append_pair("sid", sid);
        let mut ws = open(url.into(), token).await?;
        tokio::time::timeout(JOIN_TIMEOUT, read_handshake(&mut ws, true))
            .await
            .context("LiveKit resume timeout")??;
        Ok(Self::start(ws, 0, 0))
    }

    pub fn abort(&self) {
        self.driver.abort();
    }
    fn start(ws: WsStream, interval: i32, timeout: i32) -> (Arc<Self>, SignalEvents) {
        let ping_interval = if interval > 0 {
            Duration::from_secs(interval as u64)
        } else {
            DEFAULT_PING_INTERVAL
        };
        let ping_timeout = if timeout > 0 {
            Duration::from_secs(timeout as u64)
        } else {
            DEFAULT_PING_TIMEOUT
        };

        let (tx, rx) = mpsc::channel(128);
        let (events_tx, events_rx) = mpsc::channel(128);
        let driver =
            tokio::spawn(run_loop(ws, rx, events_tx, ping_interval, ping_timeout)).abort_handle();

        (Arc::new(Self { tx, driver }), events_rx)
    }

    pub async fn send(&self, msg: proto::signal_request::Message) -> Result<()> {
        match tokio::time::timeout(
            CONNECT_TIMEOUT,
            self.tx.send(Outgoing::Signal(Box::new(msg))),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            _ => {
                self.abort();
                bail!("LiveKit signaling queue stalled or closed")
            }
        }
    }

    pub async fn close(&self) {
        let (done_tx, done_rx) = oneshot::channel();
        if self.tx.try_send(Outgoing::Close(done_tx)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(2), done_rx).await;
        }
        self.driver.abort();
    }
}

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open(ws_url: String, token: &str) -> Result<WsStream> {
    let mut request = ws_url
        .into_client_request()
        .context("build LiveKit WebSocket request")?;
    let auth = HeaderValue::from_str(&format!("Bearer {token}"))
        .context("invalid LiveKit token header")?;
    request.headers_mut().insert(AUTHORIZATION, auth);

    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| anyhow!("LiveKit WebSocket connect timed out"))?
        .context("LiveKit WebSocket connect failed")?;

    Ok(ws)
}

async fn write(ws: &mut WsStream, frame: WsMessage) -> Result<()> {
    tokio::time::timeout(CONNECT_TIMEOUT, ws.send(frame))
        .await
        .context("LiveKit socket write timeout")??;
    Ok(())
}

async fn read_handshake(ws: &mut WsStream, resuming: bool) -> Result<proto::JoinResponse> {
    while let Some(frame) = ws.next().await {
        match frame.context("LiveKit signal read failed")? {
            WsMessage::Binary(bytes) => {
                let resp = proto::SignalResponse::decode(bytes.as_ref())
                    .context("decode LiveKit SignalResponse")?;
                match resp.message {
                    Some(proto::signal_response::Message::Join(join)) if !resuming => {
                        return Ok(join);
                    }
                    Some(proto::signal_response::Message::Reconnect(_)) if resuming => {
                        return Ok(Default::default());
                    }
                    Some(proto::signal_response::Message::Join(_)) => {
                        bail!("server requires fresh session")
                    }
                    Some(proto::signal_response::Message::Leave(leave)) => {
                        if super::session::leave_action(&leave)
                            == proto::leave_request::Action::Disconnect
                        {
                            return Err(Terminated(leave.reason()).into());
                        }
                        bail!("server rejected join (reason={})", leave.reason);
                    }
                    _ => {}
                }
            }
            WsMessage::Ping(payload) => {
                write(ws, WsMessage::Pong(payload)).await?;
            }
            WsMessage::Close(frame) => {
                bail!("LiveKit closed before JoinResponse: {frame:?}");
            }
            _ => {}
        }
    }
    bail!("LiveKit WebSocket closed before JoinResponse")
}

async fn run_loop(
    mut ws: WsStream,
    mut rx: mpsc::Receiver<Outgoing>,
    events_tx: mpsc::Sender<SignalEvent>,
    ping_interval: Duration,
    ping_timeout: Duration,
) {
    let mut ping_tick = tokio::time::interval(ping_interval);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping_tick.tick().await; // skip immediate tick

    let mut pong_deadline: Option<Instant> = None;
    let mut last_ping_sent: Option<Instant> = None;
    let mut rtt_ms: i64 = 0;

    let close_reason = loop {
        tokio::select! {
            outgoing = rx.recv() => match outgoing {
                Some(Outgoing::Signal(msg)) => {
                    let add_track = match msg.as_ref() {
                        proto::signal_request::Message::AddTrack(track) if voice_debug() => {
                            Some(track.cid.clone())
                        }
                        _ => None,
                    };
                    let bytes = proto::SignalRequest { message: Some(*msg) }.encode_to_vec();
                    if let Err(e) = write(&mut ws, WsMessage::Binary(bytes.into())).await {
                        break format!("signal write error: {e}");
                    }
                    if let Some(cid) = add_track {
                        eprintln!("voice: sent AddTrack (CID {cid})");
                    }
                }
                Some(Outgoing::Close(done)) => {
                    let leave = proto::SignalRequest {
                        message: Some(proto::signal_request::Message::Leave(
                            proto::LeaveRequest {
                                can_reconnect: false,
                                reason: proto::DisconnectReason::ClientInitiated as i32,
                                action: proto::leave_request::Action::Disconnect as i32,
                                regions: None,
                            },
                        )),
                    }
                    .encode_to_vec();
                    let _ = write(&mut ws, WsMessage::Binary(leave.into())).await;
                    let _ = write(&mut ws, WsMessage::Close(None)).await;
                    let _ = done.send(());
                    return;
                }
                None => return,
            },
            incoming = ws.next() => match incoming {
                Some(Ok(WsMessage::Binary(bytes))) => {
                    let resp = match proto::SignalResponse::decode(bytes.as_ref()) {
                        Ok(resp) => resp,
                        Err(error) => {
                            if voice_debug() {
                                eprintln!("voice: could not decode LiveKit SignalResponse: {error}");
                            }
                            continue;
                        }
                    };
                    match resp.message {
                        Some(
                            proto::signal_response::Message::Pong(_)
                            | proto::signal_response::Message::PongResp(_),
                        ) => {
                            pong_deadline = None;
                            if let Some(sent) = last_ping_sent.take() {
                                rtt_ms = sent.elapsed().as_millis() as i64;
                            }
                        }
                        Some(msg) => {
                            if voice_debug() && let proto::signal_response::Message::TrackPublished(track) = &msg {
                                eprintln!("voice: received TrackPublished (CID {}, has track info: {})", track.cid, track.track.is_some());
                            }
                            if events_tx.try_send(SignalEvent::Message(Box::new(msg))).is_err() {
                                if voice_debug() {
                                    eprintln!("voice: LiveKit signal event queue full or closed");
                                }
                                return;
                            }
                        }
                        None => {}
                    }
                }
                Some(Ok(WsMessage::Ping(payload))) => {
                    if let Err(e) = write(&mut ws, WsMessage::Pong(payload)).await {
                        break format!("signal pong write error: {e}");
                    }
                }
                Some(Ok(WsMessage::Pong(_))) => {
                    pong_deadline = None;
                }
                Some(Ok(WsMessage::Close(_))) => break "server closed signal stream".to_owned(),
                Some(Ok(_)) => {}
                Some(Err(e)) => break format!("signal read error: {e}"),
                None => break "signal stream ended".to_owned(),
            },
            _ = ping_tick.tick() => {
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                let ping = proto::SignalRequest {
                    message: Some(proto::signal_request::Message::PingReq(proto::Ping {
                        timestamp: now_ms,
                        rtt: rtt_ms,
                    })),
                }
                .encode_to_vec();
                if let Err(e) = write(&mut ws, WsMessage::Binary(ping.into())).await {
                    break format!("signal ping error: {e}");
                }
                last_ping_sent = Some(Instant::now());
                pong_deadline.get_or_insert_with(|| Instant::now() + ping_timeout);
            },
            () = sleep_until(pong_deadline) => {
                break "signal ping timed out".to_owned();
            },
        }
    };

    let _ = events_tx.try_send(SignalEvent::Close(close_reason));
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}

fn build_rtc_url(raw: &str, auto_subscribe: bool) -> Result<String> {
    let raw = raw.trim();
    let (scheme, rest) = if let Some(r) = raw.strip_prefix("https://") {
        ("wss://", r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        ("ws://", r)
    } else if let Some(r) = raw.strip_prefix("wss://") {
        ("wss://", r)
    } else if let Some(r) = raw.strip_prefix("ws://") {
        ("ws://", r)
    } else {
        bail!("unsupported LiveKit URL scheme: {raw}");
    };

    let rest = rest.split('#').next().unwrap_or(rest);
    let (base, existing_query) = match rest.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (rest, None),
    };
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        bail!("missing host in LiveKit URL");
    }

    let auto_sub = if auto_subscribe { "1" } else { "0" };
    let params =
        format!("sdk=rust&protocol={PROTOCOL_VERSION}&auto_subscribe={auto_sub}&adaptive_stream=0");
    match existing_query.filter(|q| !q.is_empty()) {
        Some(q) => Ok(format!("{scheme}{base}/rtc?{q}&{params}")),
        None => Ok(format!("{scheme}{base}/rtc?{params}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rtc_websocket_url() {
        assert_eq!(
            build_rtc_url("https://livekit.example.com/", false).unwrap(),
            "wss://livekit.example.com/rtc?sdk=rust&protocol=15&auto_subscribe=0&adaptive_stream=0"
        );
        assert_eq!(
            build_rtc_url("ws://127.0.0.1:7880", true).unwrap(),
            "ws://127.0.0.1:7880/rtc?sdk=rust&protocol=15&auto_subscribe=1&adaptive_stream=0"
        );
    }
}
