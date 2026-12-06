//! Who in the room is sharing their screen, and following the one share
//! being watched as its streamer republishes, leaves and rejoins, or as our
//! own connection reconnects.

use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use livekit::prelude::*;
use livekit::track::VideoQuality;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::connection::VoiceEvent;
use super::forward::{self, Frame};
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
    forwarder: Option<JoinHandle<()>>,
    /// Whether a view shows the watched video. While none does, the server
    /// stops sending it, so nothing decodes it.
    shown: bool,
}

struct Watched {
    streamer: ParticipantIdentity,
    video: Video,
    /// Subscribed, so it plays until it is unsubscribed or unpublished.
    audio: Option<RemoteTrackPublication>,
}

#[derive(PartialEq)]
enum Video {
    /// Subscribed to this share.
    Live(TrackSid),
    /// The streamer has no share, and the watch ends at `gives_up` unless one
    /// comes back. It does not end while the room is reconnecting.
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
            shown: false,
        }
    }

    /// When a missing watched share stops being waited for.
    pub(super) fn gives_up(&self) -> Option<Instant> {
        match &self.watched {
            Some(Watched {
                video: Video::Missing { gives_up },
                ..
            }) => *gives_up,
            _ => None,
        }
    }

    pub(super) fn handle(&mut self, room: &Room, event: RoomEvent) {
        match event {
            RoomEvent::Connected {
                participants_with_tracks,
            } => {
                for (participant, publications) in participants_with_tracks {
                    for publication in publications {
                        self.published(room, &participant, &publication);
                    }
                }
            }
            RoomEvent::TrackPublished {
                publication,
                participant,
            } => self.published(room, &participant, &publication),
            RoomEvent::TrackUnpublished {
                publication,
                participant,
            } => {
                if matches!(
                    publication.source(),
                    TrackSource::Screenshare | TrackSource::ScreenshareAudio
                ) {
                    self.sync(room, &participant.identity());
                }
            }
            // Its tracks were unpublished just before, but a watched share
            // now has longer to come back.
            RoomEvent::ParticipantDisconnected(participant) => {
                if self.is_watching(&participant.identity()) {
                    self.sync(room, &participant.identity());
                }
            }
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Video(track),
                publication,
                participant,
            } => {
                if self.is_watched(&publication.sid()) {
                    self.forward(track, publication.sid(), participant);
                }
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                if self.is_watched(&publication.sid()) {
                    self.stop();
                }
            }
            RoomEvent::Reconnecting => self.set_gives_up(None),
            RoomEvent::Reconnected => self.set_gives_up(Some(Instant::now() + REJOIN_GRACE)),
            _ => {}
        }
    }

    fn published(
        &mut self,
        room: &Room,
        participant: &RemoteParticipant,
        publication: &RemoteTrackPublication,
    ) {
        match publication.source() {
            TrackSource::Screenshare => {
                let identity = participant.identity();
                match parse_identity(identity.as_str()) {
                    Some((user_id, connection_id)) => {
                        let stream = LiveStream {
                            streamer: identity,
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
        self.sync(room, &participant.identity());
    }

    /// Brings the watch up to date with what a streamer publishes now, or ends
    /// their stream if they publish none and it is not watched. Events arrive
    /// after the room has changed, so this reads the room rather than them.
    fn sync(&mut self, room: &Room, streamer: &ParticipantIdentity) {
        let participant = room.remote_participants().remove(streamer);
        let publications = participant
            .as_ref()
            .map(|participant| participant.track_publications())
            .unwrap_or_default();
        let Some(watched) = self
            .watched
            .as_mut()
            .filter(|watched| watched.streamer == *streamer)
        else {
            if !publications
                .values()
                .any(|publication| publication.source() == TrackSource::Screenshare)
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
            .is_some_and(|audio| !publications.contains_key(&audio.sid()))
        {
            watched.audio = None;
        }
        if watched.audio.is_none() {
            watched.audio = screenshare_audio(
                publications
                    .values()
                    .map(|publication| (publication.sid(), publication.source(), publication)),
            )
            .cloned();
            if let Some(audio) = &watched.audio {
                audio.set_subscribed(true);
            }
        }

        if let Video::Live(current) = &watched.video
            && publications.contains_key(current)
        {
            return;
        }
        let share = publications
            .into_values()
            .find(|publication| publication.source() == TrackSource::Screenshare);
        match (share, participant) {
            (Some(share), Some(participant)) => {
                share.set_subscribed(true);
                share.set_video_quality(VideoQuality::High);
                watched.video = Video::Live(share.sid());
                // Already subscribed, so no TrackSubscribed event will follow.
                if let Some(RemoteTrack::Video(video)) = share.track() {
                    self.forward(video, share.sid(), participant);
                }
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

    /// Reconnecting pauses the wait for a missing share, as only the room can
    /// bring it back.
    fn set_gives_up(&mut self, at: Option<Instant>) {
        if let Some(Watched {
            video: Video::Missing { gives_up },
            ..
        }) = &mut self.watched
        {
            *gives_up = at;
        }
    }

    pub(super) fn give_up(&mut self) {
        let Some(watched) = self.watched.take() else {
            return;
        };
        // The audio can outlive its video when only the video is stopped.
        if let Some(audio) = watched.audio {
            audio.set_subscribed(false);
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

    pub(super) fn watch(&mut self, room: &Room, streamer: Option<ParticipantIdentity>) {
        if self.watched.as_ref().map(|watched| &watched.streamer) == streamer.as_ref() {
            return;
        }
        if let Some(previous) = self.watched.take() {
            if let Video::Live(video) = &previous.video
                && let Some(participant) = room.remote_participants().get(&previous.streamer)
                && let Some(video) = participant.track_publications().get(video)
            {
                video.set_subscribed(false);
            }
            if let Some(audio) = previous.audio {
                audio.set_subscribed(false);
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
        self.sync(room, &streamer);
    }

    /// Forwards the watched stream's frames and polls its stats.
    fn forward(
        &mut self,
        track: RemoteVideoTrack,
        track_sid: TrackSid,
        streamer: RemoteParticipant,
    ) {
        self.stop();
        if let Some(publication) = streamer.track_publications().get(&track_sid) {
            publication.set_enabled(self.shown);
        }
        self.forwarder = Some(forward::spawn(
            track,
            track_sid,
            streamer,
            self.frames.clone(),
            self.events.clone(),
        ));
    }

    pub(super) fn show(&mut self, room: &Room, shown: bool) {
        self.shown = shown;
        if let Some(Watched {
            streamer,
            video: Video::Live(video),
            ..
        }) = &self.watched
            && let Some(participant) = room.remote_participants().get(streamer)
            && let Some(publication) = participant.track_publications().get(video)
        {
            publication.set_enabled(shown);
        }
    }

    /// Stops forwarding frames, and tells the UI the share is gone for now.
    pub(super) fn stop(&mut self) {
        if let Some(forwarder) = self.forwarder.take() {
            forwarder.abort();
        }
        self.frames.send_replace(None);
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
        TrackSid::try_from(sid.to_owned()).unwrap()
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
