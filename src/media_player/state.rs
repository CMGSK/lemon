use std::time::Duration;

use gpui_kit::SharedString;

/// How a clip plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    /// Muted and looping, with no controls, like an animated picture.
    Loop,
    /// Started by the viewer, with sound and controls.
    Watch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerState {
    /// Nothing opened yet.
    Idle,
    /// Waiting for the first frame, or for the network buffer to refill once
    /// playback has started.
    Loading(Option<Progress>),
    Playing(Progress),
    Paused(Progress),
    Ended,
    Failed(SharedString),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub position: Duration,
    pub duration: Option<Duration>,
}

/// What the viewer asks for, or what the pipeline reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Play,
    Pause,
    /// The pipeline reached its playing state.
    Started,
    /// Percent of the network buffer filled.
    Buffering(u8),
    Progress(Progress),
    Ended,
    Failed(SharedString),
}

/// What the pipeline must do after a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Build the pipeline and run it.
    Open,
    Run,
    Hold,
    /// Seek to the start and run.
    Rewind,
}

impl PlayerState {
    pub fn on(self, event: Event, playback: Playback) -> (Self, Option<Effect>) {
        use PlayerState::*;
        match (self, event) {
            (Failed(error), _) => (Failed(error), None),
            (_, Event::Failed(error)) => (Failed(error), None),

            (Idle, Event::Play) => (Loading(None), Some(Effect::Open)),
            (Idle, _) => (Idle, None),

            // A paused loop stays put: the hover that paused it is gone.
            (state @ (Playing(_) | Loading(_)), Event::Ended) if playback == Playback::Loop => {
                (state, Some(Effect::Rewind))
            }
            (_, Event::Ended) => (Ended, None),
            (Ended, Event::Play) => (Loading(None), Some(Effect::Rewind)),
            (Ended, _) => (Ended, None),

            (Paused(progress), Event::Play) => (Playing(progress), Some(Effect::Run)),
            (Playing(progress) | Loading(Some(progress)), Event::Pause) => {
                (Paused(progress), Some(Effect::Hold))
            }
            (Loading(None), Event::Pause) => (Paused(Progress::default()), Some(Effect::Hold)),

            (Playing(progress), Event::Buffering(percent)) if percent < 100 => {
                (Loading(Some(progress)), Some(Effect::Hold))
            }
            (Loading(progress), Event::Buffering(percent)) => {
                let effect = if percent < 100 {
                    Effect::Hold
                } else {
                    Effect::Run
                };
                (Loading(progress), Some(effect))
            }
            (Loading(progress), Event::Started) => (Playing(progress.unwrap_or_default()), None),

            (Playing(_), Event::Progress(progress)) => (Playing(progress), None),
            (Paused(_), Event::Progress(progress)) => (Paused(progress), None),
            (Loading(_), Event::Progress(progress)) => (Loading(Some(progress)), None),

            (state, _) => (state, None),
        }
    }

    pub fn progress(&self) -> Option<Progress> {
        match self {
            Self::Playing(progress) | Self::Paused(progress) | Self::Loading(Some(progress)) => {
                Some(*progress)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: impl IntoIterator<Item = Event>, playback: Playback) -> Vec<PlayerState> {
        let mut state = PlayerState::Idle;
        events
            .into_iter()
            .map(|event| {
                state = state.clone().on(event, playback).0;
                state.clone()
            })
            .collect()
    }

    #[test]
    fn a_network_stream_holds_while_it_buffers() {
        let at = |secs| Progress {
            position: Duration::from_secs(secs),
            duration: Some(Duration::from_secs(9)),
        };
        let mut state = PlayerState::Playing(at(3));
        let mut effects = Vec::new();
        for event in [Event::Buffering(20), Event::Buffering(100), Event::Started] {
            let (next, effect) = state.on(event, Playback::Watch);
            state = next;
            effects.extend(effect);
        }
        assert_eq!(effects, [Effect::Hold, Effect::Run]);
        assert_eq!(state, PlayerState::Playing(at(3)));
    }

    #[test]
    fn a_loop_rewinds_where_a_watched_video_ends() {
        let events = || [Event::Play, Event::Started, Event::Ended];
        assert!(matches!(
            run(events(), Playback::Loop).last(),
            Some(PlayerState::Playing(_))
        ));
        assert_eq!(
            run(events(), Playback::Watch).last(),
            Some(&PlayerState::Ended)
        );
        assert_eq!(
            PlayerState::Ended.on(Event::Play, Playback::Watch),
            (PlayerState::Loading(None), Some(Effect::Rewind))
        );
    }

    #[test]
    fn a_paused_loop_that_reaches_its_end_waits_for_play() {
        let states = run(
            [Event::Play, Event::Started, Event::Pause, Event::Ended],
            Playback::Loop,
        );
        assert_eq!(states.last(), Some(&PlayerState::Ended));
        assert_eq!(
            PlayerState::Ended.on(Event::Play, Playback::Loop),
            (PlayerState::Loading(None), Some(Effect::Rewind))
        );
    }

    #[test]
    fn a_failure_is_final() {
        let states = run(
            [Event::Play, Event::Failed("no decoder".into()), Event::Play],
            Playback::Watch,
        );
        assert_eq!(
            states.last(),
            Some(&PlayerState::Failed("no decoder".into()))
        );
    }
}
