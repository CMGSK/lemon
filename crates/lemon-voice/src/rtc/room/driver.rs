use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures::future::BoxFuture;
use livekit_protocol as proto;
use str0m::media::MediaData;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::connection::{Connection, ConnectionEvents};
use super::reconnect::ReconnectPolicy;
use super::remote_tracks::RemoteTracks;
use super::{RoomEvent, RoomShared, TrickleCandidateInit, negotiation, send_trickles};
use crate::rtc::peer::{MediaLease, PeerEvent};
use crate::rtc::session::Session;
use crate::rtc::signal::SignalEvent;
use crate::types::TrackKind;
use proto::leave_request::Action;
use proto::signal_response::Message;

enum Interruption {
    Lost(String),
    Ended(String),
}

type Step = ControlFlow<Interruption>;

fn lost(reason: impl Into<String>) -> Step {
    ControlFlow::Break(Interruption::Lost(reason.into()))
}

fn ended(reason: impl Into<String>) -> Step {
    ControlFlow::Break(Interruption::Ended(reason.into()))
}

pub(super) struct Driver {
    shared: Arc<RoomShared>,
    incoming: ConnectionEvents,
    events: mpsc::UnboundedSender<RoomEvent>,
    tracks: RemoteTracks,
    restoring: Option<BoxFuture<'static, Result<()>>>,
    policy: ReconnectPolicy,
    decrypt_failures: u64,
}

impl Driver {
    pub(super) fn new(
        shared: Arc<RoomShared>,
        incoming: ConnectionEvents,
        events: mpsc::UnboundedSender<RoomEvent>,
    ) -> Self {
        Self {
            shared,
            incoming,
            tracks: RemoteTracks::new(events.clone()),
            events,
            restoring: None,
            policy: ReconnectPolicy::default(),
            decrypt_failures: 0,
        }
    }

    pub(super) async fn run(mut self, cancel: CancellationToken) {
        cancel.run_until_cancelled(self.drive()).await;
    }

    async fn drive(&mut self) {
        let reason = loop {
            let reason = match self.serve().await {
                Interruption::Lost(reason) => reason,
                Interruption::Ended(reason) => break reason,
            };
            if let Err(reason) = self.rejoin(reason).await {
                break reason;
            }
        };
        self.shared.publisher.negotiation.cancel();
        self.send(RoomEvent::Disconnected(reason));
    }

    async fn serve(&mut self) -> Interruption {
        loop {
            let step = tokio::select! {
                result = async { self.restoring.as_mut().unwrap().await }, if self.restoring.is_some() => {
                    self.restored(result).await
                }
                event = self.incoming.subscriber.recv() => self.on_subscriber(event).await,
                event = self.incoming.publisher.recv() => self.on_publisher(event).await,
                event = self.incoming.signal.recv() => self.on_signal(event).await,
            };
            if let ControlFlow::Break(interruption) = step {
                return interruption;
            }
        }
    }

    async fn restored(&mut self, result: Result<()>) -> Step {
        if let Err(error) = result {
            return lost(format!("media restoration failed: {error:#}"));
        }
        self.restoring = None;
        self.policy.restored();
        self.send(RoomEvent::Reconnected);
        for participant in self.shared.participants.read().await.values() {
            for publication in participant.publications.values() {
                self.send(RoomEvent::TrackPublished {
                    participant: participant.clone(),
                    publication: publication.clone(),
                });
            }
        }
        Step::Continue(())
    }

    async fn on_subscriber(&mut self, event: Option<PeerEvent>) -> Step {
        let Some(event) = event else {
            return lost("subscriber peer closed");
        };
        match event {
            PeerEvent::LocalCandidate(candidate) => {
                self.shared
                    .trickle(candidate, proto::SignalTarget::Subscriber)
                    .await;
            }
            PeerEvent::MediaAdded(info) => self.tracks.added(&self.shared, info).await,
            PeerEvent::MediaResumed(info) => self.tracks.resumed(&self.shared, info).await,
            PeerEvent::MediaPaused { mid } => self.tracks.paused(mid),
            PeerEvent::MediaData(data, lease) => self.media(data, lease),
            PeerEvent::IngressStats(stats) => {
                if let Some(publication) = self.tracks.get(stats.mid) {
                    self.send(RoomEvent::SubscriberIngressStats {
                        track_sid: publication.sid.clone(),
                        stats,
                    });
                }
            }
            PeerEvent::PeerStats(stats, relayed) => {
                self.send(RoomEvent::SubscriberPeerStats(stats, relayed));
            }
            PeerEvent::Connected
            | PeerEvent::KeyframeRequest { .. }
            | PeerEvent::BweEstimate(_) => {}
        }
        Step::Continue(())
    }

    fn media(&mut self, mut data: Box<MediaData>, lease: MediaLease) {
        let Some(publication) = self.tracks.get(data.mid) else {
            return;
        };
        let track_sid = publication.sid.clone();
        if publication.kind != TrackKind::Video
            && let Some(cryptor) = &self.shared.e2ee
        {
            let codec = data.params.spec().codec;
            let Some(plain) = cryptor.decrypt(codec, &data.data) else {
                self.decrypt_failures += 1;
                if self.decrypt_failures.is_power_of_two() {
                    eprintln!(
                        "voice: {} frames failed to decrypt (last: {codec:?}, {} bytes from {})",
                        self.decrypt_failures,
                        data.data.len(),
                        track_sid.0,
                    );
                }
                return;
            };
            data.data = Arc::from(plain);
        }
        self.send(RoomEvent::MediaData {
            track_sid,
            data,
            lease,
        });
    }

    async fn on_publisher(&mut self, event: Option<PeerEvent>) -> Step {
        let Some(event) = event else {
            return lost("publisher peer closed");
        };
        match event {
            PeerEvent::LocalCandidate(candidate) => {
                self.shared
                    .trickle(candidate, proto::SignalTarget::Publisher)
                    .await;
            }
            PeerEvent::KeyframeRequest { mid } => {
                if let Some(track) = self.shared.publisher.by_mid(mid) {
                    self.send(RoomEvent::KeyframeRequested(track));
                }
            }
            PeerEvent::BweEstimate(bps) => self.shared.publisher.estimate(bps),
            _ => {}
        }
        Step::Continue(())
    }

    async fn on_signal(&mut self, event: Option<SignalEvent>) -> Step {
        let message = match event {
            Some(SignalEvent::Message(message)) => *message,
            Some(SignalEvent::Close(reason)) => return lost(reason),
            None => return lost("signal stream closed"),
        };
        let publisher = &self.shared.publisher;
        match message {
            Message::RefreshToken(token) => self.shared.session.lock().unwrap().refresh(token),
            Message::Leave(leave) => return self.on_leave(leave).await,
            Message::Offer(offer) => negotiation::accept_offer(&self.shared, offer).await,
            Message::Answer(answer) => publisher.negotiation.answer(answer.sdp),
            Message::Trickle(trickle) => self.shared.add_candidate(&trickle).await,
            Message::TrackPublished(response) => publisher.negotiation.published(response),
            Message::RequestResponse(response) => publisher.negotiation.request_response(response),
            Message::Update(update) => {
                self.tracks.update(&self.shared, update.participants).await;
            }
            _ => {}
        }
        Step::Continue(())
    }

    async fn on_leave(&mut self, leave: proto::LeaveRequest) -> Step {
        let reason = format!("{:?}", leave.reason());
        match self.policy.leave(&leave, self.restoring.is_some()) {
            Action::Disconnect => ended(reason),
            Action::Resume => match self.shared.resume().await {
                Ok(signal) => {
                    self.incoming.signal = signal;
                    Step::Continue(())
                }
                Err(error) if ReconnectPolicy::terminal(&error) => ended(format!("{error:#}")),
                Err(_) => lost(reason),
            },
            Action::Reconnect => lost(reason),
        }
    }

    async fn rejoin(&mut self, reason: String) -> Result<(), String> {
        let retrying = self.restoring.take().is_some();
        self.shared.publisher.negotiation.cancel();
        let Some(delays) = self.policy.rejoin(retrying) else {
            return Err(reason);
        };
        let _ = self.events.send(RoomEvent::Reconnecting);
        self.shared.hang_up().await;
        self.shared.publisher.estimate(0);

        let connection = match self.shared.reconnect(delays).await {
            Ok(Some(connection)) => connection,
            Ok(None) => return Err(reason),
            Err(error) => return Err(format!("{error:#}")),
        };
        let participants = connection.participants();
        self.restoring = Some(self.shared.publisher.replace(connection.state).await);
        {
            let mut session = self.shared.session.lock().unwrap();
            *session = Session::joined(&connection.join, std::mem::take(&mut session.token));
        }
        self.tracks.clear();
        *self.shared.participants.write().await = participants;
        self.incoming = connection.events;
        Ok(())
    }

    fn send(&self, event: RoomEvent) {
        let _ = self.events.send(event);
    }
}

impl RoomShared {
    async fn trickle(&self, candidate: String, target: proto::SignalTarget) {
        let signal = self.state.read().await.signal.clone();
        send_trickles(&signal, &[candidate], target).await;
    }

    async fn reconnect(
        &self,
        delays: impl Iterator<Item = Duration>,
    ) -> Result<Option<Connection>> {
        for delay in delays {
            tokio::time::sleep(delay).await;
            let token = self.session.lock().unwrap().token.clone();
            match Connection::open(&self.url, &token, self.auto_subscribe).await {
                Ok(connection) => return Ok(Some(connection)),
                Err(error) if ReconnectPolicy::terminal(&error) => return Err(error),
                Err(_) => {}
            }
        }
        Ok(None)
    }

    async fn add_candidate(&self, trickle: &proto::TrickleRequest) {
        let Ok(init) = serde_json::from_str::<TrickleCandidateInit>(&trickle.candidate_init) else {
            return;
        };
        let state = self.state.read().await;
        let peer = match proto::SignalTarget::try_from(trickle.target) {
            Ok(proto::SignalTarget::Publisher) => &state.publisher,
            Ok(proto::SignalTarget::Subscriber) => &state.subscriber,
            Err(_) => return,
        };
        peer.add_remote_candidate(init.candidate);
    }
}
