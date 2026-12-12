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

/// How long a watched share may be missing while its streamer is still in the
/// room, as when they republish after a codec change. Fluxer waits as long.
const REPUBLISH_GRACE: Duration = Duration::from_secs(4);

/// How long a watched share may be missing after its streamer left the room
/// or we reconnected, which both need the streamer to rejoin and republish.
const REJOIN_GRACE: Duration = Duration::from_secs(15);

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
    watched: Option<Watched>,
    forwarder: Option<(TrackSid, VideoForwarder)>,
    subscribed: Option<(Mid, TrackSid, ParticipantIdentity)>,
    /// Whether a view shows the watched video. While none does, the server
    /// stops sending it, so nothing decodes it.
    shown: bool,
}

struct Watched {
    streamer: ParticipantIdentity,
    video: Video,
    /// Subscribed, so it plays until it is unsubscribed or unpublished.
    audio: Option<RemotePublication>,
}

#[derive(PartialEq)]
enum Video {
    Live(TrackSid),
    Missing { gives_up: Option<Instant> },
}

impl Screenshare {
    pub(super) fn new(
        events: UnboundedSender<VoiceEvent>,
        frames: watch::Sender<Option<Frame>>,
    ) -> Self {
        Self {
            events,
            frames,
            watched: None,
            forwarder: None,
            subscribed: None,
            shown: false,
        }
    }

    pub(super) fn gives_up(&self) -> Option<Instant> {
        match &self.watched {
            Some(Watched {
                video: Video::Missing { gives_up },
                ..
            }) => *gives_up,
            _ => None,
        }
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
                if self.is_watching(identity) {
                    self.sync(room, identity).await;
                }
            }
            RoomEvent::TrackSubscribed {
                mid, publication, ..
            } => {
                if self.is_watched(&publication.sid) {
                    self.start_forward(
                        room,
                        *mid,
                        publication.sid.clone(),
                        publication.participant_identity.clone(),
                    )
                    .await;
                }
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                if self.is_watched(&publication.sid) {
                    self.stop();
                }
            }
            RoomEvent::Reconnecting => self.invalidate_routes(),
            RoomEvent::Reconnected => self.set_gives_up(Some(Instant::now() + REJOIN_GRACE)),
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
        } else if self
            .watched
            .as_ref()
            .and_then(|w| w.audio.as_ref())
            .is_some_and(|a| a.sid == *track_sid)
        {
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
                        eprintln!("voice: ignoring a stream from unrecognized identity {identity}");
                    }
                }
            }
            TrackSource::ScreenshareAudio => {}
            _ => return,
        }
        self.sync(room, &participant.identity).await;
    }

    async fn sync(&mut self, room: &LiveKitRoom, streamer: &ParticipantIdentity) {
        let mut participants = room.remote_participants().await;
        let participant = participants.remove(streamer);
        let publications = participant
            .as_ref()
            .map(|p| p.publications.clone())
            .unwrap_or_default();

        let Some(watched) = self
            .watched
            .as_mut()
            .filter(|watched| watched.streamer == *streamer)
        else {
            if !publications
                .values()
                .any(|p| p.source == TrackSource::Screenshare)
            {
                self.events
                    .unbounded_send(VoiceEvent::StreamEnded(streamer.clone()))
                    .ok();
            }
            return;
        };

        if watched
            .audio
            .as_ref()
            .is_some_and(|audio| !publications.contains_key(&audio.sid))
        {
            watched.audio = None;
        }
        if watched.audio.is_none() {
            watched.audio =
                screenshare_audio(publications.values().map(|p| (p.sid.clone(), p.source, p)))
                    .cloned();
            if let Some(audio) = &watched.audio {
                room.set_subscribed(&audio.participant_sid, &audio.sid, true)
                    .await;
            }
        }

        if let Video::Live(current) = &watched.video
            && publications.contains_key(current)
        {
            return;
        }
        let share = publications
            .into_values()
            .find(|p| p.source == TrackSource::Screenshare);
        match (share, participant) {
            (Some(share), Some(_)) => {
                room.set_subscribed(&share.participant_sid, &share.sid, true)
                    .await;
                room.set_track_enabled(&share.sid, self.shown).await;
                watched.video = Video::Live(share.sid);
            }
            (_, participant) => {
                let grace = if participant.is_some() {
                    REPUBLISH_GRACE
                } else {
                    REJOIN_GRACE
                };
                let gives_up = Instant::now() + grace;
                match &mut watched.video {
                    Video::Live(_) => {
                        watched.video = Video::Missing {
                            gives_up: Some(gives_up),
                        };
                        self.stop();
                    }
                    Video::Missing { gives_up: Some(at) } => *at = (*at).max(gives_up),
                    Video::Missing { gives_up: None } => {}
                }
            }
        }
    }

    fn invalidate_routes(&mut self) {
        self.stop();
        if let Some(watched) = &mut self.watched {
            watched.video = Video::Missing { gives_up: None };
            watched.audio = None;
        }
    }

    fn set_gives_up(&mut self, at: Option<Instant>) {
        if let Some(Watched {
            video: Video::Missing { gives_up },
            ..
        }) = &mut self.watched
        {
            *gives_up = at;
        }
    }

    pub(super) async fn give_up(&mut self, room: &LiveKitRoom) {
        let Some(watched) = self.watched.take() else {
            return;
        };
        if let Some(audio) = watched.audio {
            room.set_subscribed(&audio.participant_sid, &audio.sid, false)
                .await;
        }
        self.events
            .unbounded_send(VoiceEvent::StreamEnded(watched.streamer))
            .ok();
    }

    fn is_watching(&self, streamer: &ParticipantIdentity) -> bool {
        self.watched
            .as_ref()
            .is_some_and(|watched| watched.streamer == *streamer)
    }

    fn is_watched(&self, track: &TrackSid) -> bool {
        self.watched
            .as_ref()
            .is_some_and(|watched| watched.video == Video::Live(track.clone()))
    }

    pub(super) async fn watch(
        &mut self,
        room: &LiveKitRoom,
        streamer: Option<ParticipantIdentity>,
    ) {
        if self.watched.as_ref().map(|w| &w.streamer) == streamer.as_ref() {
            return;
        }
        if let Some(previous) = self.watched.take() {
            if let Video::Live(video_sid) = &previous.video
                && let Some(participant) = room.remote_participants().await.get(&previous.streamer)
                && let Some(pub_info) = participant.publications.get(video_sid)
            {
                room.set_subscribed(&pub_info.participant_sid, &pub_info.sid, false)
                    .await;
            }
            if let Some(audio) = previous.audio {
                room.set_subscribed(&audio.participant_sid, &audio.sid, false)
                    .await;
            }
        }
        self.stop();
        let Some(streamer) = streamer else {
            return;
        };
        self.watched = Some(Watched {
            streamer: streamer.clone(),
            video: Video::Missing {
                gives_up: Some(Instant::now() + REPUBLISH_GRACE),
            },
            audio: None,
        });
        self.sync(room, &streamer).await;
    }

    async fn start_forward(
        &mut self,
        room: &LiveKitRoom,
        mid: Mid,
        track_sid: TrackSid,
        streamer: ParticipantIdentity,
    ) {
        self.clear_video();
        self.subscribed = Some((mid, track_sid.clone(), streamer.clone()));
        room.set_track_enabled(&track_sid, self.shown).await;
        if !self.shown {
            return;
        }
        room.request_keyframe(mid);
        let fwd = VideoForwarder::spawn(
            room.clone(),
            mid,
            track_sid.clone(),
            streamer.clone(),
            self.frames.clone(),
            self.events.clone(),
        );
        match fwd {
            Ok(fwd) => self.forwarder = Some((track_sid, fwd)),
            Err(error) => {
                eprintln!("voice: starting video decoder thread: {error}");
                self.watch(room, None).await;
                let _ = self
                    .events
                    .unbounded_send(VoiceEvent::StreamEnded(streamer));
            }
        }
    }

    pub(super) async fn show(&mut self, room: &LiveKitRoom, shown: bool) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        if !shown {
            self.clear_video();
        }
        if let Some((mid, sid, streamer)) = self.subscribed.clone()
            && shown
        {
            self.start_forward(room, mid, sid, streamer).await;
        } else if let Some(Watched {
            video: Video::Live(sid),
            ..
        }) = &self.watched
        {
            room.set_track_enabled(sid, shown).await;
        }
    }

    fn clear_video(&mut self) {
        self.forwarder = None;
        self.frames.send_replace(None);
    }

    pub(super) fn stop(&mut self) {
        self.subscribed = None;
        self.clear_video();
    }
}

/// Picks a streamer's screen share audio among their publications, the lowest
/// SID if there are several so the choice is stable.
pub(super) fn screenshare_audio<T>(
    publications: impl IntoIterator<Item = (TrackSid, TrackSource, T)>,
) -> Option<T> {
    publications
        .into_iter()
        .filter(|(_, source, _)| *source == TrackSource::ScreenshareAudio)
        .min_by(|(a, ..), (b, ..)| a.cmp(b))
        .map(|(.., publication)| publication)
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

    fn sid(sid: &str) -> TrackSid {
        TrackSid::from(sid)
    }

    #[test]
    fn screenshare_audio_is_picked_over_other_tracks() {
        let publications = [
            (sid("TR_mic"), TrackSource::Microphone, "mic"),
            (sid("TR_video"), TrackSource::Screenshare, "video"),
            (sid("TR_audio"), TrackSource::ScreenshareAudio, "audio"),
            (sid("TR_camera"), TrackSource::Camera, "camera"),
        ];
        assert_eq!(screenshare_audio(publications), Some("audio"));
    }

    #[test]
    fn microphones_are_never_picked() {
        let publications = [
            (sid("TR_mic"), TrackSource::Microphone, "mic"),
            (sid("TR_video"), TrackSource::Screenshare, "video"),
        ];
        assert_eq!(screenshare_audio(publications), None);
    }

    #[test]
    fn the_lowest_screenshare_audio_sid_wins() {
        let publications = [
            (sid("TR_b"), TrackSource::ScreenshareAudio, "b"),
            (sid("TR_a"), TrackSource::ScreenshareAudio, "a"),
        ];
        assert_eq!(screenshare_audio(publications), Some("a"));
    }
}

#[cfg(test)]
#[test]
fn rejoining_forgets_routes_but_preserves_viewing_intent() {
    let (events, _) = futures::channel::mpsc::unbounded();
    let (frames, _) = watch::channel(None);
    let mut share = Screenshare::new(events, frames);
    share.shown = true;
    share.watched = Some(Watched {
        streamer: ParticipantIdentity::from("alice".to_owned()),
        video: Video::Live(TrackSid::from("old".to_owned())),
        audio: None,
    });
    share.invalidate_routes();
    assert!(share.shown);
    let watched = share.watched.unwrap();
    assert_eq!(watched.streamer.as_str(), "alice");
    assert!(matches!(watched.video, Video::Missing { gives_up: None }));
}
