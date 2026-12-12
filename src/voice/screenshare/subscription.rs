//! Pure subscription decisions. Commit requested routes before issuing effects.
//! Only a confirmed MID may start a decoder. Visibility survives a peer change.
use std::collections::HashMap;

use super::*;
/// How long a watched share may be missing while its streamer is still in the
/// room, as when they republish after a codec change. Fluxer waits as long.
const REPUBLISH_GRACE: Duration = Duration::from_secs(4);

/// How long a watched share may be missing after its streamer left the room
/// or we reconnected, which both need the streamer to rejoin and republish.
const REJOIN_GRACE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct SubscriptionController {
    selected: Option<ParticipantIdentity>,
    shown: bool,
    recovering: bool,
    video: Option<RemotePublication>,
    audio: Option<RemotePublication>,
    confirmed: Option<Mid>,
    /// Tracks currently subscribed on the subscriber peer, so a `TrackSubscribed`
    /// arriving before `reconcile` (or across a rapid unwatch/rewatch) is never lost.
    available: HashMap<TrackSid, Mid>,
    deadline: Option<Instant>,
}

pub(super) enum Effect {
    Subscribe(RemotePublication, bool),
    Enable(TrackSid, bool),
    Clear,
    Start(Mid, TrackSid, ParticipantIdentity),
    End(ParticipantIdentity),
}

impl SubscriptionController {
    pub(super) fn selected(&self) -> Option<&ParticipantIdentity> {
        self.selected.as_ref()
    }

    pub(super) fn gives_up(&self) -> Option<Instant> {
        self.deadline
    }

    pub(super) fn audio_matches(&self, sid: &TrackSid) -> bool {
        self.audio.as_ref().is_some_and(|p| &p.sid == sid)
    }

    pub(super) fn select(
        &mut self,
        next: Option<ParticipantIdentity>,
        now: Instant,
    ) -> Vec<Effect> {
        if next == self.selected {
            return vec![];
        }
        self.selected = next;
        self.deadline =
            (self.selected.is_some() && !self.recovering).then_some(now + REPUBLISH_GRACE);
        self.confirmed = None;
        let mut effects = vec![Effect::Clear];
        for track in [self.video.take(), self.audio.take()].into_iter().flatten() {
            effects.push(Effect::Subscribe(track, false));
        }
        effects
    }

    pub(super) fn reconnecting(&mut self) {
        self.recovering = true;
        self.video = None;
        self.audio = None;
        self.confirmed = None;
        self.available.clear();
        self.deadline = None;
    }

    pub(super) fn reconnected(&mut self, now: Instant) {
        self.recovering = false;
        if self.selected.is_some() && self.video.is_none() {
            self.deadline = Some(now + REJOIN_GRACE);
        }
    }

    pub(super) fn reconcile(
        &mut self,
        streamer: &ParticipantIdentity,
        participant: Option<&RemoteParticipant>,
        now: Instant,
    ) -> Vec<Effect> {
        let publications = participant.map(|p| &p.publications);
        let videos = || {
            publications
                .into_iter()
                .flat_map(|tracks| tracks.values())
                .filter(|p| p.source == TrackSource::Screenshare)
        };
        if self.selected() != Some(streamer) {
            return if videos().next().is_none() {
                vec![Effect::End(streamer.clone())]
            } else {
                vec![]
            };
        }
        // The driver announces the replacement snapshot after restoration.
        // During backoff the room still exposes the previous peer's tracks.
        if self.recovering {
            return vec![];
        }
        let mut effects = Vec::new();
        let current = |p: &RemotePublication| {
            publications.and_then(|m| m.get(&p.sid)).is_some_and(|new| {
                new.participant_sid == p.participant_sid && new.source == p.source
            })
        };
        if !self.audio.as_ref().is_some_and(current) {
            self.audio = publications
                .and_then(|m| screenshare_audio(m.values().map(|p| (p.sid.clone(), p.source, p))))
                .cloned();
            if let Some(audio) = &self.audio {
                effects.push(Effect::Subscribe(audio.clone(), true));
            }
        }
        if self.video.as_ref().is_some_and(current) {
            return effects;
        }
        let lost = self.video.take().is_some();
        if lost {
            self.confirmed = None;
            effects.push(Effect::Clear);
        }
        if let Some(video) = videos().min_by(|a, b| a.sid.cmp(&b.sid)) {
            self.deadline = None;
            self.video = Some(video.clone());
            effects.push(Effect::Subscribe(video.clone(), true));
            if let Some(&mid) = self.available.get(&video.sid) {
                self.confirmed = Some(mid);
                effects.extend(self.visibility_effects());
            } else {
                effects.push(Effect::Enable(video.sid.clone(), self.shown));
            }
        } else if lost || self.deadline.is_some() {
            let grace = if participant.is_some() {
                REPUBLISH_GRACE
            } else {
                REJOIN_GRACE
            };
            self.deadline = self.deadline.max(Some(now + grace));
        }
        effects
    }

    pub(super) fn subscribed(&mut self, sid: &TrackSid, mid: Mid) -> Vec<Effect> {
        if self.recovering {
            return vec![];
        }
        self.available.insert(sid.clone(), mid);
        if self.video.as_ref().is_none_or(|p| &p.sid != sid) || self.confirmed == Some(mid) {
            return vec![];
        }
        self.confirmed = Some(mid);
        self.visibility_effects()
    }

    pub(super) fn paused(&mut self, sid: &TrackSid) -> bool {
        self.available.remove(sid);
        self.video.as_ref().is_some_and(|p| &p.sid == sid) && self.confirmed.take().is_some()
    }

    pub(super) fn show(&mut self, shown: bool) -> Vec<Effect> {
        if self.shown == shown {
            return vec![];
        }
        self.shown = shown;
        self.visibility_effects()
    }

    fn visibility_effects(&self) -> Vec<Effect> {
        let Some(video) = &self.video else {
            return vec![];
        };
        let mut effects = Vec::new();
        if !self.shown {
            effects.push(Effect::Clear);
        }
        effects.push(Effect::Enable(video.sid.clone(), self.shown));
        if self.shown
            && let Some(mid) = self.confirmed
        {
            effects.push(Effect::Start(
                mid,
                video.sid.clone(),
                video.participant_identity.clone(),
            ));
        }
        effects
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::types::TrackKind;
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

    fn participant(name: &str) -> RemoteParticipant {
        let identity = ParticipantIdentity::from(name);
        let mut publications = std::collections::HashMap::new();
        for (id, kind, source) in [
            ("screen", TrackKind::Video, TrackSource::Screenshare),
            ("sound", TrackKind::Audio, TrackSource::ScreenshareAudio),
        ] {
            let track = RemotePublication {
                sid: sid(id),
                participant_sid: name.into(),
                participant_identity: identity.clone(),
                kind,
                source,
            };
            publications.insert(track.sid.clone(), track);
        }
        RemoteParticipant {
            identity,
            publications,
        }
    }

    #[test]
    fn rejoining_forgets_routes_but_preserves_viewing_intent() {
        let now = Instant::now();
        let mut c = SubscriptionController::default();
        let p = participant("alice");
        c.select(Some(p.identity.clone()), now);
        c.show(true);
        for _ in 0..2 {
            let changes = c.reconcile(&p.identity, Some(&p), now);
            assert!(matches!(
                changes.as_slice(),
                [
                    Effect::Subscribe(_, true),
                    Effect::Subscribe(_, true),
                    Effect::Enable(_, true)
                ]
            ));
            assert!(c.reconcile(&p.identity, Some(&p), now).is_empty());
            let mid = Mid::new();
            assert!(matches!(
                c.subscribed(&sid("screen"), mid).last(),
                Some(Effect::Start(..))
            ));
            assert!(c.subscribed(&sid("screen"), mid).is_empty());
            c.reconnecting();
            assert!(c.gives_up().is_none());
            assert!(c.subscribed(&sid("screen"), mid).is_empty());
            c.reconnected(now);
            assert_eq!(c.gives_up(), Some(now + REJOIN_GRACE));
        }
    }

    #[test]
    fn hidden_confirmations_wait_for_visibility_and_switch_discards_old_routes() {
        let now = Instant::now();
        let mut c = SubscriptionController::default();
        let mut p = participant("alice");
        c.select(Some(p.identity.clone()), now);
        let video = p.publications.remove(&sid("screen")).unwrap();
        assert!(matches!(
            c.reconcile(&p.identity, Some(&p), now).as_slice(),
            [Effect::Subscribe(_, true)]
        ));
        p.publications.insert(video.sid.clone(), video);
        assert!(matches!(
            c.reconcile(&p.identity, Some(&p), now).as_slice(),
            [Effect::Subscribe(_, true), Effect::Enable(_, false)]
        ));
        let mid = Mid::new();
        assert!(matches!(
            c.subscribed(&sid("screen"), mid).as_slice(),
            [Effect::Clear, Effect::Enable(_, false)]
        ));
        assert!(matches!(c.show(true).last(), Some(Effect::Start(..))));
        assert!(c.paused(&sid("screen")));
        assert!(!c.paused(&sid("screen")));
        let effects = c.select(Some(ParticipantIdentity::from("bob")), now);
        assert!(matches!(
            effects.as_slice(),
            [
                Effect::Clear,
                Effect::Subscribe(_, false),
                Effect::Subscribe(_, false)
            ]
        ));
        assert!(c.subscribed(&sid("screen"), mid).is_empty());
        assert_eq!(c.gives_up(), Some(now + REPUBLISH_GRACE));
    }

    #[test]
    fn switching_during_recovery_waits_for_the_replacement_snapshot() {
        let now = Instant::now();
        let mut c = SubscriptionController::default();
        let alice = participant("alice");
        let bob = participant("bob");
        c.select(Some(alice.identity.clone()), now);
        c.reconnecting();
        c.select(Some(bob.identity.clone()), now);
        assert!(c.reconcile(&bob.identity, Some(&bob), now).is_empty());
        assert_eq!(c.gives_up(), None);
        c.reconnected(now);
        assert!(c.reconcile(&alice.identity, Some(&alice), now).is_empty());
        assert!(
            matches!(c.reconcile(&bob.identity,Some(&bob),now).first(),Some(Effect::Subscribe(p,true)) if p.participant_identity==bob.identity)
        );
        assert_eq!(c.gives_up(), None);
    }

    #[test]
    fn replacement_video_clears_the_old_decoder_before_requesting_the_new_track() {
        let now = Instant::now();
        let mut c = SubscriptionController::default();
        let mut p = participant("alice");
        c.select(Some(p.identity.clone()), now);
        c.show(true);
        c.reconcile(&p.identity, Some(&p), now);
        c.subscribed(&sid("screen"), Mid::new());
        let mut replacement = p.publications.remove(&sid("screen")).unwrap();
        replacement.sid = sid("next");
        p.publications.insert(replacement.sid.clone(), replacement);
        assert!(matches!(
            c.reconcile(&p.identity, Some(&p), now).as_slice(),
            [
                Effect::Clear,
                Effect::Subscribe(_, true),
                Effect::Enable(_, true)
            ]
        ));
        assert!(c.subscribed(&sid("screen"), Mid::new()).is_empty());
        assert!(matches!(
            c.subscribed(&sid("next"), Mid::new()).last(),
            Some(Effect::Start(..))
        ));
    }

    #[test]
    fn early_subscription_confirmation_is_preserved_for_reconcile() {
        let now = Instant::now();
        let mut c = SubscriptionController::default();
        let p = participant("alice");
        let mid = Mid::new();
        c.show(true);
        // TrackSubscribed arrives before reconcile selects the video track.
        assert!(c.subscribed(&sid("screen"), mid).is_empty());
        c.select(Some(p.identity.clone()), now);
        let effects = c.reconcile(&p.identity, Some(&p), now);
        assert!(matches!(
            effects.last(),
            Some(Effect::Start(m, s, _)) if *m == mid && *s == sid("screen")
        ));
    }
}
