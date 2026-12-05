//! A voice call as the UI sees it: joined through the gateway, connected once
//! the server answers, and left by dropping it. Any component holding the
//! entity can read who is streaming, watch a stream, or leave.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt as _;
use gpui_kit::*;
use livekit::prelude::ParticipantIdentity;

use super::audio::StreamVolumes;
use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::Frame;
use super::playback::StreamAudio;
use super::screenshare::LiveStream;
use super::share::ShareId;
use super::share_settings::ShareSettings;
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
    /// Kept for the next share, and across reconnects.
    share_settings: ShareSettings,
    stream_volumes: StreamVolumes,
}

pub enum CallState {
    Joining,
    Live(Live),
    Failed(SharedString),
}

pub struct Live {
    connection: VoiceConnection,
    /// Ours, among everyone's in the channel.
    connection_id: String,
    streams: Vec<LiveStream>,
    watching: Option<Watching>,
    sharing: Sharing,
    /// The latest share asked for, whose events are the only ones that count.
    share_id: ShareId,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    Off,
    /// The screen picker is open, or the share is being published.
    Starting,
    Live,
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

    pub fn sharing(&self) -> Sharing {
        self.sharing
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
            share_settings: ShareSettings::default(),
            stream_volumes: StreamVolumes::default(),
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

    pub fn connection_id(&self) -> Option<&str> {
        match &self.state {
            CallState::Live(live) => Some(&live.connection_id),
            CallState::Joining | CallState::Failed(_) => None,
        }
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
                connection_id: server.connection_id,
                streams: Vec::new(),
                watching: None,
                sharing: Sharing::Off,
                share_id: ShareId::default(),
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
        // The newly watched stream plays at its own volume.
        self.sync_stream_audio();
        cx.notify();
    }

    /// Asks which screen to share, then shares it with the desktop audio.
    pub fn share(&mut self, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        if live.sharing == Sharing::Off {
            live.share_id = live.share_id.next();
            live.connection.share(live.share_id, self.share_settings);
            live.sharing = Sharing::Starting;
            cx.notify();
        }
    }

    pub fn share_settings(&self) -> ShareSettings {
        self.share_settings
    }

    /// Applies to the next share, and to the running one, which viewers see
    /// pause while it republishes.
    pub fn set_share_settings(&mut self, settings: ShareSettings, cx: &mut Context<Self>) {
        self.share_settings = settings;
        if let CallState::Live(live) = &self.state {
            live.connection.configure_share(settings);
        }
        cx.notify();
    }

    pub fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        live.connection.stop_sharing();
        set_sharing(&mut self.voice, live, Sharing::Off);
        cx.notify();
    }

    /// The watched stream's audio, `None` while nothing is watched.
    pub fn stream_audio(&self) -> Option<StreamAudio> {
        self.watched()
            .map(|streamer| self.stream_volumes.stream(streamer))
    }

    /// In percent.
    pub fn set_stream_volume(&mut self, volume: u8, cx: &mut Context<Self>) {
        let Some(streamer) = self.watched().cloned() else {
            return;
        };
        if self.stream_volumes.set_volume(&streamer, volume) {
            self.sync_stream_audio();
            cx.notify();
        }
    }

    pub fn toggle_stream_mute(&mut self, cx: &mut Context<Self>) {
        let Some(streamer) = self.watched().cloned() else {
            return;
        };
        self.stream_volumes.toggle_mute(&streamer);
        self.sync_stream_audio();
        cx.notify();
    }

    fn watched(&self) -> Option<&ParticipantIdentity> {
        match &self.state {
            CallState::Live(live) => live.watching.as_ref().map(|watching| &watching.streamer),
            _ => None,
        }
    }

    fn sync_stream_audio(&self) {
        if let CallState::Live(live) = &self.state {
            let audio = self.stream_audio().unwrap_or_default();
            live.connection.set_stream_audio(audio);
        }
    }

    fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        match event {
            // Events of a share stopped before, which already shows as off.
            VoiceEvent::ShareStarted(id) | VoiceEvent::ShareEnded(id)
                if id != live.share_id || live.sharing == Sharing::Off =>
            {
                return;
            }
            VoiceEvent::ShareStarted(_) => set_sharing(&mut self.voice, live, Sharing::Live),
            VoiceEvent::ShareEnded(_) => set_sharing(&mut self.voice, live, Sharing::Off),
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
        if let CallState::Live(live) = &mut self.state {
            self.speaking.clear();
            if live.watching.is_some() {
                self.voice.watch(None);
            }
            set_sharing(&mut self.voice, live, Sharing::Off);
        }
        self.state = state;
        cx.notify();
    }
}

/// The server lists our stream only while it is live.
fn set_sharing(voice: &mut VoiceSession, live: &mut Live, sharing: Sharing) {
    let was_live = live.sharing == Sharing::Live;
    live.sharing = sharing;
    if was_live != (sharing == Sharing::Live) {
        voice.stream(!was_live);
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
