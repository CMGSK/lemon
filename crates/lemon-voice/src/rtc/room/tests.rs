use super::*;
use futures::{SinkExt, StreamExt};
use prost::Message as _;
use proto::participant_info::State;
use proto::{
    leave_request::Action, signal_request::Message as Request, signal_response::Message as Response,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, accept_async, accept_hdr_async,
    tungstenite::{Message, handshake::server::Request as Handshake},
};

type Server = WebSocketStream<TcpStream>;

async fn send(ws: &mut Server, msg: Response) {
    let bytes = proto::SignalResponse { message: Some(msg) }.encode_to_vec();
    ws.send(Message::Binary(bytes.into())).await.unwrap();
}
async fn next(ws: &mut Server) -> Request {
    loop {
        let bytes = ws.next().await.unwrap().unwrap().into_data();
        let msg = proto::SignalRequest::decode(bytes)
            .unwrap()
            .message
            .unwrap();
        match msg {
            Request::Trickle(_) => {}
            Request::PingReq(ping) => send(ws, Response::Pong(ping.timestamp)).await,
            _ => return msg,
        }
    }
}
async fn join(listener: &TcpListener) -> Server {
    let mut ws = accept_async(listener.accept().await.unwrap().0)
        .await
        .unwrap();
    send(
        &mut ws,
        Response::Join(proto::JoinResponse {
            participant: Some(proto::ParticipantInfo {
                sid: "PA_local".into(),
                identity: "local".into(),
                ..Default::default()
            }),
            ..Default::default()
        }),
    )
    .await;
    ws
}
fn leave(action: Action) -> Response {
    Response::Leave(proto::LeaveRequest {
        action: action as i32,
        ..Default::default()
    })
}

#[tokio::test]
#[expect(
    clippy::result_large_err,
    reason = "tungstenite fixes the handshake callback error type"
)]
async fn resume_uses_rotated_credentials_and_disconnect_is_terminal() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "old", false, None),
            join(&listener)
        );
        let (room, mut events) = connected.unwrap();
        assert!(matches!(
            events.recv().await,
            Some(RoomEvent::Connected { .. })
        ));
        room.set_subscribed("remote", &TrackSid("screen".into()), true)
            .await;
        assert!(matches!(next(&mut ws).await, Request::Subscription(_)));
        send(&mut ws, Response::RefreshToken("rotated".into())).await;
        send(&mut ws, leave(Action::Resume)).await;
        let mut resumed = accept_hdr_async(
            listener.accept().await.unwrap().0,
            |req: &Handshake, res| {
                assert_eq!(req.headers()["authorization"], "Bearer rotated");
                let query = req.uri().query().unwrap();
                assert!(query.contains("reconnect=1") && query.contains("sid=PA_local"));
                Ok(res)
            },
        )
        .await
        .unwrap();
        send(&mut resumed, Response::Reconnect(Default::default())).await;
        let Request::SyncState(sync) = next(&mut resumed).await else {
            panic!("expected SyncState")
        };
        assert_eq!(sync.subscription.unwrap().track_sids, ["screen"]);
        send(&mut resumed, leave(Action::Disconnect)).await;
        assert!(matches!(
            events.recv().await,
            Some(RoomEvent::Disconnected(_))
        ));
        room.close().await;
    })
    .await
    .unwrap();
}

async fn answer_publication(ws: &mut Server, add: proto::AddTrackRequest, sid: &str) {
    send(
        ws,
        Response::TrackPublished(proto::TrackPublishedResponse {
            cid: add.cid,
            track: Some(proto::TrackInfo {
                sid: sid.into(),
                muted: add.muted,
                ..Default::default()
            }),
        }),
    )
    .await;
    let Request::Offer(desc) = next(ws).await else {
        panic!("expected offer")
    };
    let mut peer = str0m::Rtc::new(Instant::now());
    let offer = str0m::change::SdpOffer::from_sdp_string(&desc.sdp).unwrap();
    let answer = peer.sdp_api().accept_offer(offer).unwrap();
    send(
        ws,
        Response::Answer(proto::SessionDescription {
            r#type: "answer".into(),
            sdp: answer.to_sdp_string(),
            ..Default::default()
        }),
    )
    .await;
}

#[tokio::test]
async fn failed_republication_retries_and_mute_targets_the_replacement_sid() {
    timeout(Duration::from_secs(8), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, mut events) = connected.unwrap();
        let _ = events.recv().await;
        let (track, ()) = tokio::join!(
            room.publish_audio_track("microphone", TrackSource::Microphone, true, "mic", true),
            async {
                let Request::AddTrack(add) = next(&mut ws).await else {
                    panic!("expected microphone")
                };
                assert!(add.muted);
                answer_publication(&mut ws, add, "first").await;
            }
        );
        let track = track.unwrap();
        send(&mut ws, leave(Action::Reconnect)).await;
        let mut failed = join(&listener).await;
        let Request::AddTrack(add) = next(&mut failed).await else {
            panic!("expected republish")
        };
        send(
            &mut failed,
            Response::TrackPublished(proto::TrackPublishedResponse {
                cid: add.cid,
                track: None,
            }),
        )
        .await;
        let mut retry = join(&listener).await;
        let Request::AddTrack(add) = next(&mut retry).await else {
            panic!("expected retry")
        };
        assert!(add.muted);
        send(
            &mut retry,
            Response::TrackPublished(proto::TrackPublishedResponse {
                cid: format!("stale-{}", add.cid),
                track: Some(proto::TrackInfo {
                    sid: "stale".into(),
                    ..Default::default()
                }),
            }),
        )
        .await;
        tokio::join!(
            room.set_track_muted(track, false),
            answer_publication(&mut retry, add, "replacement")
        );
        let Request::Mute(mute) = next(&mut retry).await else {
            panic!("expected mute")
        };
        assert_eq!(mute.sid, "replacement");
        assert!(!mute.muted);
        for _ in 0..2 {
            assert!(matches!(events.recv().await, Some(RoomEvent::Reconnecting)));
        }
        assert!(matches!(events.recv().await, Some(RoomEvent::Reconnected)));
        room.close().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn add_track_rejection_reports_the_server_reason_and_keeps_signaling_open() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, _events) = connected.unwrap();
        let (result, ()) = tokio::join!(
            room.publish_audio_track("microphone", TrackSource::Microphone, true, "mic", false),
            async {
                let Request::AddTrack(add) = next(&mut ws).await else {
                    panic!("expected microphone AddTrack");
                };
                send(
                    &mut ws,
                    Response::RequestResponse(proto::RequestResponse {
                        reason: proto::request_response::Reason::LimitExceeded as i32,
                        message: "track limit reached".into(),
                        request: Some(proto::request_response::Request::AddTrack(add)),
                        ..Default::default()
                    }),
                )
                .await;
            }
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "LiveKit rejected AddTrack (LIMIT_EXCEEDED): track limit reached"
        );
        room.set_subscribed("remote", &TrackSid::from("mic"), true)
            .await;
        assert!(matches!(next(&mut ws).await, Request::Subscription(_)));
        room.close().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn missing_track_ack_keeps_subscriptions_and_allows_microphone_retry() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, _events) = connected.unwrap();
        let publish_mic =
            || room.publish_audio_track("microphone", TrackSource::Microphone, true, "mic", false);
        let (result, first_cid) = tokio::join!(publish_mic(), async {
            let Request::AddTrack(add) = next(&mut ws).await else {
                panic!("expected first microphone request");
            };
            room.set_subscribed("remote", &TrackSid::from("remote-mic"), true)
                .await;
            assert!(matches!(next(&mut ws).await, Request::Subscription(_)));
            add.cid
        });
        assert!(result.unwrap_err().to_string().contains("timed out"));
        let (result, ()) = tokio::join!(publish_mic(), async {
            let Request::AddTrack(retry) = next(&mut ws).await else {
                panic!("expected microphone retry");
            };
            assert_ne!(retry.cid, first_cid);
            send(
                &mut ws,
                Response::TrackPublished(proto::TrackPublishedResponse {
                    cid: first_cid,
                    track: Some(proto::TrackInfo {
                        sid: "late".into(),
                        ..Default::default()
                    }),
                }),
            )
            .await;
            answer_publication(&mut ws, retry, "microphone").await;
        });
        room.set_track_muted(result.unwrap(), true).await;
        assert!(matches!(next(&mut ws).await, Request::Mute(mute) if mute.sid == "microphone"));
        room.close().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn closing_during_publication_wakes_the_waiter() {
    timeout(Duration::from_secs(3), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, _events) = connected.unwrap();
        let (result, ()) = tokio::join!(
            room.publish_audio_track("microphone", TrackSource::Microphone, true, "mic", true),
            async {
                assert!(matches!(next(&mut ws).await, Request::AddTrack(_)));
                room.close().await;
            }
        );
        assert!(result.is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn media_only_failure_rejoins_but_a_server_rejection_stops_retries() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, _open_socket) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, mut events) = connected.unwrap();
        assert!(matches!(
            events.recv().await,
            Some(RoomEvent::Connected { .. })
        ));
        room.shared.state.read().await.subscriber.shutdown();
        assert!(matches!(events.recv().await, Some(RoomEvent::Reconnecting)));
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        send(&mut ws, leave(Action::Disconnect)).await;
        assert!(matches!(
            events.recv().await,
            Some(RoomEvent::Disconnected(_))
        ));
        room.close().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn resume_includes_subscription_and_visibility_edits_during_handshake() {
    timeout(Duration::from_secs(8), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "old", false, None),
            join(&listener)
        );
        let (room, mut events) = connected.unwrap();
        let _ = events.recv().await;
        let sid = TrackSid("screen".into());
        room.set_subscribed("remote", &sid, true).await;
        assert!(matches!(next(&mut ws).await, Request::Subscription(_)));
        send(&mut ws, leave(Action::Resume)).await;
        let mut resumed = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        room.set_subscribed("remote", &sid, false).await;
        let next_sid = TrackSid("new".into());
        room.set_subscribed("remote", &next_sid, true).await;
        room.set_track_enabled(&next_sid, false).await;
        send(&mut resumed, Response::Reconnect(Default::default())).await;
        let Request::SyncState(sync) = next(&mut resumed).await else {
            panic!("expected SyncState")
        };
        assert_eq!(sync.subscription.unwrap().track_sids, ["new"]);
        assert_eq!(sync.track_sids_disabled, ["new"]);
        room.set_track_enabled(&next_sid, true).await;
        assert!(
            matches!(next(&mut resumed).await,Request::TrackSetting(settings) if !settings.disabled)
        );
        room.close().await;
    })
    .await
    .unwrap();
}

pub(crate) async fn loopback_room() -> (LiveKitRoom, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (connected, ws) = tokio::join!(
        LiveKitRoom::connect(&url, "test", false, None),
        join(&listener)
    );
    (connected.unwrap().0, ws)
}

#[tokio::test]
async fn dropping_the_room_without_closing_it_still_leaves() {
    timeout(Duration::from_secs(5), async {
        let (room, mut ws) = loopback_room().await;
        drop(room);
        while let Some(Ok(message)) = ws.next().await {
            if message.is_close() {
                break;
            }
        }
    })
    .await
    .expect("the signaling socket stays open after the room is dropped");
}

fn participant(state: State, tracks: &[&str]) -> Response {
    let tracks = tracks.iter().map(|sid| proto::TrackInfo {
        sid: (*sid).to_owned(),
        ..Default::default()
    });
    Response::Update(proto::ParticipantUpdate {
        participants: vec![proto::ParticipantInfo {
            identity: "remote".into(),
            state: state as i32,
            tracks: tracks.collect(),
            ..Default::default()
        }],
    })
}

#[tokio::test]
async fn participant_updates_announce_only_what_changed() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connected, mut ws) = tokio::join!(
            LiveKitRoom::connect(&url, "token", false, None),
            join(&listener)
        );
        let (room, mut events) = connected.unwrap();
        let _ = events.recv().await;

        send(&mut ws, participant(State::Active, &["mic"])).await;
        send(&mut ws, participant(State::Active, &["mic", "screen"])).await;
        send(&mut ws, participant(State::Active, &["screen"])).await;
        send(&mut ws, participant(State::Disconnected, &["screen"])).await;

        let mut seen = Vec::new();
        while seen.len() < 5 {
            seen.push(match events.recv().await.unwrap() {
                RoomEvent::TrackPublished { publication, .. } => format!("+{}", publication.sid.0),
                RoomEvent::TrackUnpublished { publication, .. } => {
                    format!("-{}", publication.sid.0)
                }
                RoomEvent::ParticipantDisconnected(identity) => format!("left {}", identity.0),
                _ => continue,
            });
        }
        assert_eq!(seen, ["+mic", "+screen", "-mic", "-screen", "left remote"]);
        assert!(room.remote_participants().await.is_empty());
        room.close().await;
    })
    .await
    .unwrap();
}
