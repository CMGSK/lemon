use std::collections::HashMap;

use livekit_protocol as proto;
use str0m::media::{MediaKind, Mid};
use tokio::sync::mpsc;

use super::{RemoteParticipant, RemotePublication, RoomEvent, RoomShared, participant_from_proto};
use crate::rtc::peer::AddedMediaInfo;
use crate::types::{ParticipantIdentity, TrackKind, TrackSid, TrackSource};
use proto::participant_info::State;

pub(super) struct RemoteTracks {
    by_mid: HashMap<Mid, RemotePublication>,
    events: mpsc::UnboundedSender<RoomEvent>,
}

impl RemoteTracks {
    pub(super) fn new(events: mpsc::UnboundedSender<RoomEvent>) -> Self {
        Self {
            by_mid: HashMap::new(),
            events,
        }
    }

    pub(super) fn get(&self, mid: Mid) -> Option<&RemotePublication> {
        self.by_mid.get(&mid)
    }

    pub(super) async fn replace(
        &mut self,
        shared: &RoomShared,
        next: HashMap<ParticipantIdentity, RemoteParticipant>,
    ) {
        self.by_mid.clear();
        let previous = std::mem::replace(&mut *shared.participants.write().await, next.clone());
        for (identity, participant) in &previous {
            let current = next.get(identity);
            for (sid, publication) in &participant.publications {
                if !current.is_some_and(|current| current.publications.contains_key(sid)) {
                    self.unpublished(current.unwrap_or(participant), publication);
                }
            }
        }
    }

    pub(super) async fn added(&mut self, shared: &RoomShared, info: AddedMediaInfo) {
        let publication = match shared.publication(&info).await {
            Some(publication) => publication,
            None => unannounced(&info),
        };
        if info.kind == MediaKind::Video {
            let subscriber = shared.state.read().await.subscriber.clone();
            subscriber.request_keyframe(info.mid);
        }
        if let Some(previous) = self.by_mid.insert(info.mid, publication.clone()) {
            self.unsubscribed(previous);
        }
        self.send(RoomEvent::TrackSubscribed {
            mid: info.mid,
            publication,
        });
    }

    pub(super) async fn resumed(&mut self, shared: &RoomShared, info: AddedMediaInfo) {
        let known = self.get(info.mid).is_some_and(|publication| {
            !info.track_id.is_empty() && publication.sid.as_str() == info.track_id
        });
        if !known {
            self.added(shared, info).await;
        }
    }

    pub(super) fn paused(&mut self, mid: Mid) {
        if let Some(publication) = self.by_mid.remove(&mid) {
            self.unsubscribed(publication);
        }
    }

    pub(super) async fn update(
        &mut self,
        shared: &RoomShared,
        updates: Vec<proto::ParticipantInfo>,
    ) {
        for update in updates {
            if update.identity == shared.local_identity {
                continue;
            }
            if State::try_from(update.state) == Ok(State::Disconnected) {
                let identity = ParticipantIdentity::from(update.identity.as_str());
                self.left(shared, identity).await;
            } else {
                self.changed(shared, participant_from_proto(&update)).await;
            }
        }
    }

    async fn left(&mut self, shared: &RoomShared, identity: ParticipantIdentity) {
        let Some(participant) = shared.participants.write().await.remove(&identity) else {
            return;
        };
        for publication in participant.publications.values() {
            self.unpublished(&participant, publication);
        }
        self.send(RoomEvent::ParticipantDisconnected(identity));
    }

    async fn changed(&mut self, shared: &RoomShared, next: RemoteParticipant) {
        let previous = shared
            .participants
            .write()
            .await
            .insert(next.identity.clone(), next.clone())
            .map_or_default(|participant| participant.publications);
        for (sid, publication) in &next.publications {
            if !previous.contains_key(sid) {
                self.send(RoomEvent::TrackPublished {
                    participant: next.clone(),
                    publication: publication.clone(),
                });
            }
        }
        for (sid, publication) in &previous {
            if !next.publications.contains_key(sid) {
                self.unpublished(&next, publication);
            }
        }
    }

    fn unpublished(&mut self, participant: &RemoteParticipant, publication: &RemotePublication) {
        for (_, track) in self
            .by_mid
            .extract_if(|_, track| track.sid == publication.sid)
        {
            let _ = self
                .events
                .send(RoomEvent::TrackUnsubscribed { publication: track });
        }
        self.send(RoomEvent::TrackUnpublished {
            participant: participant.clone(),
            publication: publication.clone(),
        });
    }

    fn unsubscribed(&self, publication: RemotePublication) {
        self.send(RoomEvent::TrackUnsubscribed { publication });
    }

    fn send(&self, event: RoomEvent) {
        let _ = self.events.send(event);
    }
}

impl RoomShared {
    async fn publication(&self, info: &AddedMediaInfo) -> Option<RemotePublication> {
        let (_, stream_track) = split_msid(&info.stream_id);
        let sids = [info.track_id.as_str(), stream_track];
        self.participants
            .read()
            .await
            .values()
            .flat_map(|participant| participant.publications.values())
            .find(|publication| {
                let sid = publication.sid.as_str();
                !sid.is_empty() && sids.contains(&sid)
            })
            .cloned()
    }
}

// The msid is `<participant_sid>|<track_sid>`, or the track id is the sid.
fn split_msid(stream_id: &str) -> (&str, &str) {
    stream_id.split_once('|').unwrap_or((stream_id, ""))
}

fn unannounced(info: &AddedMediaInfo) -> RemotePublication {
    let (participant_sid, _) = split_msid(&info.stream_id);
    RemotePublication {
        participant_sid: participant_sid.to_owned(),
        participant_identity: ParticipantIdentity::from(info.stream_id.as_str()),
        sid: TrackSid::from(if info.track_id.is_empty() {
            format!("mid-{}", info.mid)
        } else {
            info.track_id.clone()
        }),
        kind: match info.kind {
            MediaKind::Video => TrackKind::Video,
            MediaKind::Audio => TrackKind::Audio,
        },
        source: TrackSource::Unknown,
    }
}
