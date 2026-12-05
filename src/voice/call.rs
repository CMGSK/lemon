//! A voice call as the UI sees it: joined through the gateway, connected once
//! the server answers, and left by dropping it. Any component holding the
//! entity can read who is streaming, watch a stream, or leave.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt as _;
use gpui_kit::*;
use livekit::prelude::ParticipantIdentity;

use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::Frame;
use super::screenshare::LiveStream;
use super::stats::{ShownRate, StreamStats};
use crate::api::{ChannelId, Gateway, GuildId, UserId, VoiceServer, VoiceSession};

pub struct VoiceCall {
    channel: ChannelId,
    name: SharedString,
    voice: VoiceSession,
    state: CallState,
    /// The voice connection ids talking right now. Empty unless live.
    speaking: HashSet<String>,
    /// Kept apart from deafened, so undeafening restores it.
    muted: bool,
    deafened: bool,
}

pub enum CallState {
    Joining,
    Live(Live),
    Failed(SharedString),
}

pub struct Live {
    connection: VoiceConnection,
    streams: Vec<LiveStream>,
    watching: Option<Watching>,
    _events: Task<()>,
    _frames: Task<()>,
}

pub struct Watching {
    pub streamer: ParticipantIdentity,
    /// `None` while the stream is loading or gone for now.
    pub frame: Option<Arc<RenderImage>>,
    pub stats: Option<Box<StreamStats>>,
    pub shown: ShownRate,
}

pub enum CallEvent {
    StreamStarted(UserId),
    /// Whoever owns the call should drop it, which leaves the channel.
    Left,
}

impl EventEmitter<CallEvent> for VoiceCall {}

impl Live {
    pub fn streams(&self) -> &[LiveStream] {
        &self.streams
    }

    pub fn watching(&self) -> Option<&Watching> {
        self.watching.as_ref()
    }
}

impl VoiceCall {
    pub fn new(gateway: &Gateway, guild: GuildId, channel: ChannelId, name: SharedString) -> Self {
        Self {
            voice: gateway.join_voice(guild, channel.clone()),
            channel,
            name,
            state: CallState::Joining,
            speaking: HashSet::new(),
            muted: false,
            deafened: false,
        }
    }

    pub fn channel_id(&self) -> &ChannelId {
        &self.channel
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn state(&self) -> &CallState {
        &self.state
    }

    pub fn speaking(&self) -> &HashSet<String> {
        &self.speaking
    }

    pub fn leave(&mut self, cx: &mut Context<Self>) {
        cx.emit(CallEvent::Left);
    }

    /// Deafened also mutes.
    pub fn muted(&self) -> bool {
        self.muted || self.deafened
    }

    pub fn deafened(&self) -> bool {
        self.deafened
    }

    /// Unmuting also undeafens.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted();
        self.deafened = false;
        self.update_mute(cx);
    }

    pub fn toggle_deafen(&mut self, cx: &mut Context<Self>) {
        self.deafened = !self.deafened;
        self.update_mute(cx);
    }

    fn update_mute(&mut self, cx: &mut Context<Self>) {
        self.voice.mute(self.muted(), self.deafened);
        if let CallState::Live(live) = &self.state {
            live.connection.mute(self.muted(), self.deafened);
        }
        cx.notify();
    }

    /// Each voice server update means the room moved, so the call starts over.
    pub fn connect(&mut self, server: VoiceServer, cx: &mut Context<Self>) {
        if server
            .channel_id
            .as_ref()
            .is_some_and(|channel| *channel != self.channel)
        {
            return;
        }
        let (connection, mut events, mut frames) =
            VoiceConnection::connect(&server, Microphone::Publish);
        connection.mute(self.muted(), self.deafened);
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.apply(event, cx)).is_err() {
                    break;
                }
            }
        });
        let frames = cx.spawn(async move |this, cx| {
            while frames.changed().await.is_ok() {
                let frame = frames.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.show(frame, cx)).is_err() {
                    break;
                }
            }
        });
        self.set_state(
            CallState::Live(Live {
                connection,
                streams: Vec::new(),
                watching: None,
                _events: events,
                _frames: frames,
            }),
            cx,
        );
    }

    /// Only a join the server turned down fails the call. A refused update,
    /// such as watching a stream, leaves the call as it is.
    pub fn refused(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        eprintln!("voice: refused ({code}): {message}");
        if matches!(self.state, CallState::Joining) {
            self.set_state(CallState::Failed(message.to_owned().into()), cx);
        }
    }

    pub fn watch(&mut self, streamer: Option<ParticipantIdentity>, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        let connection = streamer.as_ref().and_then(|streamer| {
            live.streams
                .iter()
                .find(|stream| stream.streamer == *streamer)
                .map(|stream| stream.connection_id.as_str())
        });
        self.voice.watch(connection);
        live.connection.watch(streamer.clone());
        live.watching = streamer.map(Watching::new);
        cx.notify();
    }

    fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        match event {
            VoiceEvent::StreamStarted(stream) => {
                if live
                    .streams
                    .iter()
                    .any(|known| known.streamer == stream.streamer)
                {
                    return;
                }
                cx.emit(CallEvent::StreamStarted(stream.user_id.clone()));
                live.streams.push(stream);
            }
            VoiceEvent::StreamEnded(streamer) => {
                live.streams.retain(|stream| stream.streamer != streamer);
                if live
                    .watching
                    .as_ref()
                    .is_some_and(|watching| watching.streamer == streamer)
                {
                    self.watch(None, cx);
                }
            }
            VoiceEvent::Stats(streamer, stats) => {
                // Stats of a stream watched before are stale.
                let Some(watching) = live.watching.as_mut().filter(|w| w.streamer == streamer)
                else {
                    return;
                };
                watching.shown.sample(Instant::now());
                watching.stats = Some(stats);
            }
            VoiceEvent::Speaking(speaking) => self.speaking = speaking,
            VoiceEvent::Disconnected(reason) => {
                self.set_state(
                    CallState::Failed(format!("Disconnected: {reason}").into()),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn show(&mut self, frame: Option<Frame>, cx: &mut Context<Self>) {
        let CallState::Live(Live {
            watching: Some(watching),
            ..
        }) = &mut self.state
        else {
            return;
        };
        match frame {
            Some(frame) if frame.streamer == watching.streamer => {
                watching.shown.count();
                watching.frame = Some(frame.image);
            }
            Some(_) => return,
            // The stream is gone for now, so its stats are stale.
            None => {
                watching.frame = None;
                watching.stats = None;
            }
        }
        cx.notify();
    }

    fn set_state(&mut self, state: CallState, cx: &mut Context<Self>) {
        if let CallState::Live(live) = &self.state {
            self.speaking.clear();
            if live.watching.is_some() {
                self.voice.watch(None);
            }
        }
        self.state = state;
        cx.notify();
    }
}

impl Watching {
    fn new(streamer: ParticipantIdentity) -> Self {
        Self {
            streamer,
            frame: None,
            stats: None,
            shown: ShownRate::default(),
        }
    }
}
