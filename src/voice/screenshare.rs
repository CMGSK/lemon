//! Who in the room is sharing their screen, and following the one share
//! being watched as its streamer republishes, leaves and rejoins, or as our
//! own connection reconnects.

use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use str0m::media::{MediaData, Mid};
use str0m::stats::{MediaIngressStats, PeerStats};
use tokio::sync::watch;

use super::connection::VoiceEvent;
use super::forward::{Frame, VideoForwarder};
use super::rtc::room::{LiveKitRoom, RemoteParticipant, RemotePublication, RoomEvent};
use super::types::{ParticipantIdentity, TrackSid, TrackSource};
use crate::api::UserId;

mod subscription;
use subscription::{Effect, SubscriptionController};
/// A streamer has at most one stream, which outlives the tracks they publish
/// it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStream {
    pub streamer: ParticipantIdentity,
    pub user_id: UserId,
    /// The streamer's voice connection, which names the stream to the gateway.
    pub connection_id: String,
}

pub(super) struct Screenshare {
    events: UnboundedSender<VoiceEvent>,
    frames: watch::Sender<Option<Frame>>,
    subscriptions: SubscriptionController,
    forwarder: Option<(TrackSid, VideoForwarder)>,
}

impl Screenshare {
    pub(super) fn new(
        events: UnboundedSender<VoiceEvent>,
        frames: watch::Sender<Option<Frame>>,
    ) -> Self {
        Self {
            events,
            frames,

            subscriptions: Default::default(),
            forwarder: None,
        }
    }
    pub(super) fn gives_up(&self) -> Option<Instant> {
        self.subscriptions.gives_up()
    }
    pub(super) async fn handle(&mut self, room: &LiveKitRoom, event: &RoomEvent) {
        match event {
            RoomEvent::Connected { participants } => {
                for participant in participants {
                    for publication in participant.publications.values() {
                        self.published(room, participant, publication).await;
                    }
                }
            }
            RoomEvent::TrackPublished {
                participant,
                publication,
            } => self.published(room, participant, publication).await,
            RoomEvent::TrackUnpublished {
                participant,
                publication,
            } => {
                if matches!(
                    publication.source,
                    TrackSource::Screenshare | TrackSource::ScreenshareAudio
                ) {
                    self.sync(room, &participant.identity).await;
                }
            }
            RoomEvent::ParticipantDisconnected(identity) => {
                if self.subscriptions.selected() == Some(identity) {
                    self.sync(room, identity).await;
                }
            }

            RoomEvent::TrackSubscribed {
                mid, publication, ..
            } => {
                let effects = self.subscriptions.subscribed(&publication.sid, *mid);
                self.apply(room, effects).await;
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                if self.subscriptions.paused(&publication.sid) {
                    self.clear_video();
                }
            }
            RoomEvent::Reconnecting => self.stop(),
            RoomEvent::Reconnected => self.subscriptions.reconnected(Instant::now()),
            _ => {}
        }
    }

    /// Routes an incoming video `MediaData` packet to the active forwarder if it
    /// belongs to the watched screen share.
    pub(super) fn push_video_media(
        &self,
        track_sid: &TrackSid,
        data: Box<MediaData>,
        lease: super::rtc::peer::MediaLease,
    ) {
        if let Some((sid, fwd)) = &self.forwarder
            && sid == track_sid
        {
            fwd.push_media(data, lease);
        }
    }

    pub(super) fn update_ingress_stats(&self, track_sid: &TrackSid, stats: &MediaIngressStats) {
        let Some((video_sid, fwd)) = &self.forwarder else {
            return;
        };
        if video_sid == track_sid {
            fwd.metrics.update_video_ingress(stats);
        } else if self.subscriptions.audio_matches(track_sid) {
            fwd.metrics.update_audio_ingress(stats);
        }
    }

    pub(super) fn update_peer_stats(&self, stats: &PeerStats, relayed: bool) {
        if let Some((_, fwd)) = &self.forwarder {
            fwd.metrics.update_peer_stats(stats, relayed);
        }
    }

    async fn published(
        &mut self,
        room: &LiveKitRoom,
        participant: &RemoteParticipant,
        publication: &RemotePublication,
    ) {
        match publication.source {
            TrackSource::Screenshare => {
                let identity = &participant.identity;
                match parse_identity(identity.as_str()) {
                    Some((user_id, connection_id)) => {
                        let stream = LiveStream {
                            streamer: identity.clone(),
                            user_id,
                            connection_id,
                        };
                        self.events
                            .unbounded_send(VoiceEvent::StreamStarted(stream))
                            .ok();
                    }
                    None => {
                        tracing::warn!(
                            "voice: ignoring a stream from unrecognized identity {identity}"
                        );
                    }
                }
            }
            TrackSource::ScreenshareAudio => {}
            _ => return,
        }
        self.sync(room, &participant.identity).await;
    }

    async fn sync(&mut self, room: &LiveKitRoom, streamer: &ParticipantIdentity) {
        let participant = room.remote_participant(streamer).await;
        let effects = self
            .subscriptions
            .reconcile(streamer, participant.as_ref(), Instant::now());
        self.apply(room, effects).await;
    }
    pub(super) async fn watch(
        &mut self,
        room: &LiveKitRoom,
        streamer: Option<ParticipantIdentity>,
    ) {
        if self.subscriptions.selected() == streamer.as_ref() {
            return;
        }
        let effects = self.subscriptions.select(streamer.clone(), Instant::now());
        self.apply(room, effects).await;
        if let Some(streamer) = streamer {
            self.sync(room, &streamer).await;
        }
    }
    pub(super) async fn show(&mut self, room: &LiveKitRoom, shown: bool) {
        let effects = self.subscriptions.show(shown);
        self.apply(room, effects).await;
    }
    pub(super) async fn give_up(&mut self, room: &LiveKitRoom) {
        if let Some(streamer) = self.subscriptions.selected().cloned() {
            self.watch(room, None).await;
            let _ = self
                .events
                .unbounded_send(VoiceEvent::StreamEnded(streamer));
        }
    }

    async fn apply(&mut self, room: &LiveKitRoom, effects: Vec<Effect>) {
        let mut pending = std::collections::VecDeque::from(effects);
        while let Some(effect) = pending.pop_front() {
            match effect {
                Effect::Clear => self.clear_video(),
                Effect::Subscribe(track, enabled) => {
                    room.set_subscribed(&track.participant_sid, &track.sid, enabled)
                        .await
                }
                Effect::Enable(sid, enabled) => room.set_track_enabled(&sid, enabled).await,
                Effect::End(streamer) => {
                    let _ = self
                        .events
                        .unbounded_send(VoiceEvent::StreamEnded(streamer));
                }
                Effect::Start(mid, sid, streamer) => {
                    self.clear_video();
                    room.request_keyframe(mid);
                    match VideoForwarder::spawn(
                        room.clone(),
                        mid,
                        sid.clone(),
                        streamer.clone(),
                        self.frames.clone(),
                        self.events.clone(),
                    ) {
                        Ok(fwd) => self.forwarder = Some((sid, fwd)),
                        Err(error) => {
                            tracing::error!("voice: starting video decoder thread: {error}");
                            pending.extend(self.subscriptions.select(None, Instant::now()));
                            pending.push_back(Effect::End(streamer));
                        }
                    }
                }
            }
        }
    }
    fn clear_video(&mut self) {
        self.forwarder = None;
        self.frames.send_replace(None);
    }

    pub(super) fn stop(&mut self) {
        self.subscriptions.reconnecting();
        self.clear_video();
    }
}
/// LiveKit identities look like `user_{user id}_{connection id}`.
pub(super) fn parse_identity(identity: &str) -> Option<(UserId, String)> {
    let (user, connection) = identity.strip_prefix("user_")?.split_once('_')?;
    if user.is_empty() || !user.bytes().all(|byte| byte.is_ascii_digit()) || connection.is_empty() {
        return None;
    }
    Some((UserId::new(user), connection.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_name_the_user_and_connection() {
        let (user, connection) = parse_identity("user_1234_abc_def").unwrap();
        assert_eq!(user, UserId::new("1234"));
        assert_eq!(connection, "abc_def");
    }

    #[test]
    fn malformed_identities_are_rejected() {
        for identity in [
            "",
            "user_",
            "user__abc",
            "user_1234",
            "user_1234_",
            "user_12a4_abc",
            "bot_1234_abc",
            "1234_abc",
        ] {
            assert_eq!(parse_identity(identity), None, "{identity:?}");
        }
    }
}
