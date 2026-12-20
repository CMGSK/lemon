//! A voice call as the UI sees it: joined through the gateway, connected once
//! the server answers, and left by dropping it. Any component holding the
//! entity can read who is streaming, watch a stream, or leave.

use std::collections::HashSet;

use futures::StreamExt as _;
use gpui_kit::*;
use tokio::sync::watch;

use super::audio::StreamVolumes;
use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::{self, Frame, FrameSize};
use super::muted_voice::MutedVoiceLevel;
use super::playback::StreamAudio;
use super::preview_uploader::PreviewUploader;
use super::screenshare::LiveStream;
use super::self_view::SelfView;
use super::share::ShareId;
use super::share_settings::ShareSettings;
use super::stats::StreamStats;
use super::stream_previews::StreamPreviews;
use super::switches::VoiceSwitches;
use super::types::ParticipantIdentity;
use super::viewers::StreamViewer;
use crate::api::{
    CallLimits, ChannelId, Gateway, GuildId, Session, StreamKey, VoiceServer, VoiceSession,
};
use crate::settings::{AppSettings, AudioSettings};

pub struct VoiceCall {
    guild: GuildId,
    channel: ChannelId,
    name: SharedString,
    session: Session,
    voice: VoiceSession,
    state: CallState,
    /// The voice connection ids talking right now. Isolated in its own entity
    /// so 5–20 Hz speaking toggles never invalidate `VoiceCall` observers.
    speaking: Entity<SpeakingState>,
    /// How loudly you talk while muted. Its own entity so only the mute
    /// buttons redraw, and only while you talk.
    muted_voice: Entity<MutedVoiceLevel>,
    /// Live stats for the watched stream. Isolated in its own entity so 1 Hz
    /// stats ticks only re-render the stats overlay.
    stream_stats: Entity<StreamStatsState>,
    /// Volume and mute state for the watched stream. Isolated in its own entity
    /// so 60 Hz slider drags only re-render `StreamVolume`.
    stream_audio: Entity<StreamAudioState>,
    /// The app's mic and headphone switches, as last applied to this call.
    switches: VoiceSwitches,
    /// The saved stream quality within this call's limits, kept for the
    /// next share and across reconnects.
    share_settings: ShareSettings,
    /// Last audio device/volume settings applied to this call so unrelated
    /// `AppSettings` updates (e.g. saving `last_chat`) don't reconfigure audio.
    audio: AudioSettings,
    /// The channel's, kept across reconnects.
    mic_bitrate: u64,
    stream_volumes: StreamVolumes,
    /// Of the others' streams while live.
    previews: Entity<StreamPreviews>,
    /// Our share, for our own tile while live.
    self_view: Entity<SelfView>,
    _settings: Subscription,
    _switches: Subscription,
}

pub enum CallState {
    Joining,
    Live(Live),
    Failed(SharedString),
}

pub struct Live {
    connection: VoiceConnection,
    connected: bool,
    /// Ours, among everyone's in the channel.
    connection_id: String,
    streams: Vec<LiveStream>,
    watching: Option<Watching>,
    sharing: Sharing,
    share_audio_failed: bool,
    remote_audio_failed: bool,
    devices: Option<super::audio_io::DeviceStatus>,
    /// The latest share asked for, whose events are the only ones that count.
    share_id: ShareId,
    /// Set while our share is live.
    preview: Option<Box<PreviewUploader>>,
    /// The decoded frames of the watched stream, for a presenter of its own.
    frames: watch::Receiver<Option<Frame>>,
    /// Their streamer and size, which the layout follows.
    sizes: watch::Receiver<FrameSize>,
    _events: Task<()>,
    _resized: Task<()>,
    _muted_voice: Task<()>,
}

pub struct Watching {
    pub streamer: ParticipantIdentity,
}

/// Who is currently speaking in a voice call.
#[derive(Default)]
pub struct SpeakingState {
    active: HashSet<String>,
}

impl SpeakingState {
    pub fn contains(&self, connection_id: &str) -> bool {
        self.active.contains(connection_id)
    }

    pub fn set(&mut self, active: HashSet<String>, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.active.is_empty() {
            self.active.clear();
            cx.notify();
        }
    }
}

/// Live WebRTC stats for the currently watched stream.
#[derive(Default)]
pub struct StreamStatsState {
    stats: Option<Box<StreamStats>>,
}

impl StreamStatsState {
    pub fn get(&self) -> Option<&StreamStats> {
        self.stats.as_deref()
    }

    pub fn set(&mut self, stats: Option<Box<StreamStats>>, cx: &mut Context<Self>) {
        self.stats = stats;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.stats.take().is_some() {
            cx.notify();
        }
    }
}

/// Volume and mute state for the currently watched stream.
#[derive(Default)]
pub struct StreamAudioState {
    audio: Option<StreamAudio>,
}

impl StreamAudioState {
    pub fn get(&self) -> Option<StreamAudio> {
        self.audio
    }

    pub fn set(&mut self, audio: Option<StreamAudio>, cx: &mut Context<Self>) {
        if self.audio != audio {
            self.audio = audio;
            cx.notify();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    Off,
    /// The screen picker is open, or the share is being published.
    Starting,
    Live,
}

pub enum CallEvent {
    /// Whoever owns the call should drop it, which leaves the channel.
    Left,
}

pub struct StreamFrameChanged;

impl EventEmitter<StreamFrameChanged> for VoiceCall {}

impl EventEmitter<CallEvent> for VoiceCall {}

impl Live {
    pub fn audio_warning(&self) -> Option<&'static str> {
        if let Some(status) = self.devices {
            match (status.input, status.output) {
                (Some(false), false) => return Some("Microphone and speakers unavailable"),
                (Some(false), _) => return Some("Microphone unavailable"),
                (_, false) => return Some("Speakers unavailable"),
                _ => {}
            }
        }
        if self.share_audio_failed {
            return Some("Sharing without audio");
        }
        self.remote_audio_failed
            .then_some("Some call audio unavailable")
    }

    pub fn streams(&self) -> &[LiveStream] {
        &self.streams
    }

    pub fn watching(&self) -> Option<&Watching> {
        self.watching.as_ref()
    }

    pub fn sharing(&self) -> Sharing {
        self.sharing
    }

    pub fn frames(&self) -> watch::Receiver<Option<Frame>> {
        self.frames.clone()
    }

    /// The watched stream's frame size, `None` while it loads or is gone for
    /// now.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        let watching = self.watching.as_ref()?;
        match &*self.sizes.borrow() {
            Some((streamer, size)) if *streamer == watching.streamer => Some(*size),
            _ => None,
        }
    }

    /// The watched stream's video only comes in while a viewer is open.
    pub fn view_stream(&self) -> StreamViewer {
        self.connection.view_stream()
    }
}

impl VoiceCall {
    pub fn new(
        gateway: &Gateway,
        session: Session,
        guild: GuildId,
        channel: ChannelId,
        name: SharedString,
        limits: CallLimits,
        cx: &mut Context<Self>,
    ) -> Self {
        let switches = VoiceSwitches::get(cx);
        let mut voice = gateway.join_voice(guild.clone(), channel.clone());
        if switches != VoiceSwitches::default() {
            voice.mute(switches.muted(), switches.deafened());
        }
        Self {
            voice,
            previews: cx
                .new(|cx| StreamPreviews::new(session.clone(), guild.clone(), channel.clone(), cx)),
            self_view: cx.new(SelfView::new),
            session,
            guild,
            channel,
            name,
            state: CallState::Joining,
            speaking: cx.new(|_| SpeakingState::default()),
            muted_voice: cx.new(|_| MutedVoiceLevel::default()),
            stream_stats: cx.new(|_| StreamStatsState::default()),
            stream_audio: cx.new(|_| StreamAudioState::default()),
            switches,
            share_settings: ShareSettings::new(AppSettings::get(cx).stream, limits.share),
            audio: AppSettings::get(cx).audio.clone(),
            mic_bitrate: limits.mic_bitrate,
            stream_volumes: StreamVolumes::default(),
            _settings: cx.observe_global::<AppSettings>(|this, cx| {
                let settings = AppSettings::get(cx);
                if settings.audio != this.audio {
                    this.audio = settings.audio.clone();
                    if let CallState::Live(live) = &this.state {
                        live.connection.set_audio(this.audio.clone());
                    }
                }
                let share = ShareSettings::new(settings.stream, this.share_settings.limits);
                this.configure_share(share, cx);
            }),
            _switches: cx.observe_global::<VoiceSwitches>(|this, cx| {
                let switches = VoiceSwitches::get(cx);
                if this.switches != switches {
                    this.switches = switches;
                    this.update_mute(cx);
                }
            }),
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

    pub fn speaking_state(&self) -> &Entity<SpeakingState> {
        &self.speaking
    }

    pub fn muted_voice(&self) -> &Entity<MutedVoiceLevel> {
        &self.muted_voice
    }

    pub fn stream_stats(&self) -> &Entity<StreamStatsState> {
        &self.stream_stats
    }

    pub fn stream_audio_state(&self) -> &Entity<StreamAudioState> {
        &self.stream_audio
    }

    pub fn self_view(&self) -> &Entity<SelfView> {
        &self.self_view
    }

    pub fn previews(&self) -> &Entity<StreamPreviews> {
        &self.previews
    }

    /// Our voice connection, while our share is live.
    pub fn live_share(&self) -> Option<&str> {
        match &self.state {
            CallState::Live(live) if live.sharing == Sharing::Live => Some(&live.connection_id),
            _ => None,
        }
    }

    pub fn connection_id(&self) -> Option<&str> {
        match &self.state {
            CallState::Live(live) => Some(&live.connection_id),
            CallState::Joining | CallState::Failed(_) => None,
        }
    }

    pub fn connected_connection_id(&self) -> Option<&str> {
        match &self.state {
            CallState::Live(live) if live.connected => Some(&live.connection_id),
            _ => None,
        }
    }

    pub fn leave(&mut self, cx: &mut Context<Self>) {
        cx.emit(CallEvent::Left);
    }

    /// A moderator moved us. Leaves the old room right away, since the server
    /// does not, and connects once the new channel's voice server answers.
    pub fn moved(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.channel = channel;
        self.set_state(CallState::Joining, cx);
    }

    pub fn rename(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.name = name;
        cx.notify();
    }

    /// Deafened also mutes.
    pub fn muted(&self) -> bool {
        self.switches.muted()
    }

    pub fn deafened(&self) -> bool {
        self.switches.deafened()
    }

    fn update_mute(&mut self, cx: &mut Context<Self>) {
        self.voice.mute(self.muted(), self.deafened());
        if let CallState::Live(live) = &self.state {
            live.connection.mute(self.muted(), self.deafened());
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
        self.audio = AppSettings::get(cx).audio.clone();
        let (connection, mut events, frames) = VoiceConnection::connect(
            &server,
            Microphone::Publish {
                bitrate: self.mic_bitrate,
            },
            self.audio.clone(),
            self.muted(),
            self.deafened(),
        );
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.apply(event, cx)).is_err() {
                    break;
                }
            }
        });
        let muted_voice = connection
            .muted_voice()
            .follow(self.muted_voice.downgrade(), cx);
        let sizes = forward::sizes(frames.clone());
        let mut changes = sizes.clone();
        let resized = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |this, cx| this.frame_resized(cx)).is_err() {
                    break;
                }
            }
        });
        self.set_state(
            CallState::Live(Live {
                connection,
                connected: false,
                connection_id: server.connection_id,
                streams: Vec::new(),
                watching: None,
                sharing: Sharing::Off,
                share_audio_failed: false,
                remote_audio_failed: false,
                devices: None,
                share_id: ShareId::default(),
                preview: None,
                frames,
                sizes,
                _events: events,
                _resized: resized,
                _muted_voice: muted_voice,
            }),
            cx,
        );
    }

    /// Only a join the server turned down fails the call. A refused update,
    /// such as watching a stream, leaves the call as it is.
    pub fn refused(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        tracing::warn!("voice: refused ({code}): {message}");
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
        self.stream_stats.update(cx, |stats, cx| stats.clear(cx));
        // The newly watched stream plays at its own volume.
        self.sync_stream_audio(cx);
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

    pub fn set_limits(&mut self, limits: CallLimits, cx: &mut Context<Self>) {
        if self.mic_bitrate != limits.mic_bitrate {
            self.mic_bitrate = limits.mic_bitrate;
            if let CallState::Live(live) = &self.state {
                live.connection.set_mic_bitrate(limits.mic_bitrate);
            }
        }
        let wish = AppSettings::get(cx).stream;
        self.configure_share(ShareSettings::new(wish, limits.share), cx);
    }

    /// Applies to the next share, and to the running one, which viewers see
    /// pause while it republishes.
    fn configure_share(&mut self, settings: ShareSettings, cx: &mut Context<Self>) {
        if self.share_settings == settings {
            return;
        }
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
        self.sync_share_views(cx);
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
            self.sync_stream_audio(cx);
        }
    }

    pub fn toggle_stream_mute(&mut self, cx: &mut Context<Self>) {
        let Some(streamer) = self.watched().cloned() else {
            return;
        };
        self.stream_volumes.toggle_mute(&streamer);
        self.sync_stream_audio(cx);
    }

    fn watched(&self) -> Option<&ParticipantIdentity> {
        match &self.state {
            CallState::Live(live) => live.watching.as_ref().map(|watching| &watching.streamer),
            _ => None,
        }
    }

    fn sync_stream_audio(&self, cx: &mut Context<Self>) {
        let current = self.stream_audio();
        if let CallState::Live(live) = &self.state {
            live.connection
                .set_stream_audio(current.unwrap_or_default());
        }
        self.stream_audio
            .update(cx, |state, cx| state.set(current, cx));
    }

    fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        match event {
            VoiceEvent::Connected => live.connected = true,
            // Events of a share stopped before, which already shows as off.
            VoiceEvent::ShareStarted(id, _)
            | VoiceEvent::ShareEnded(id)
            | VoiceEvent::ShareAudioUnavailable(id, _)
                if id != live.share_id || live.sharing == Sharing::Off =>
            {
                return;
            }
            VoiceEvent::ShareStarted(_, frames) => {
                set_sharing(&mut self.voice, live, Sharing::Live);
                let stream = StreamKey::new(&self.guild, &self.channel, &live.connection_id);
                live.preview = Some(Box::new(PreviewUploader::start(
                    self.session.clone(),
                    stream,
                    self.channel.clone(),
                    frames.clone(),
                )));
                self.self_view.update(cx, |view, cx| view.start(frames, cx));
                self.sync_share_views(cx);
            }
            VoiceEvent::ShareEnded(_) => {
                set_sharing(&mut self.voice, live, Sharing::Off);
                self.sync_share_views(cx);
            }
            VoiceEvent::StreamStarted(stream) => {
                if live
                    .streams
                    .iter()
                    .any(|known| known.streamer == stream.streamer)
                {
                    return;
                }
                live.streams.push(stream);
                self.sync_share_views(cx);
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
                self.sync_share_views(cx);
            }
            VoiceEvent::Stats(streamer, stats) => {
                // Stats of a stream watched before are stale. Updating the
                // child `StreamStatsState` entity avoids notifying `VoiceCall`
                // observers (such as the 300-channel sidebar) every second.
                if live
                    .watching
                    .as_ref()
                    .is_some_and(|w| w.streamer == streamer)
                {
                    self.stream_stats
                        .update(cx, |state, cx| state.set(Some(stats), cx));
                }
                return;
            }
            VoiceEvent::ShareAudioUnavailable(_, failed) => live.share_audio_failed = failed,
            VoiceEvent::RemoteAudioUnavailable(failed) => live.remote_audio_failed = failed,
            VoiceEvent::Devices(status) => live.devices = Some(status),
            VoiceEvent::Speaking(speaking) => {
                // Updating the child `SpeakingState` entity avoids notifying
                // `VoiceCall` observers on 5–20 Hz speaking activity changes.
                self.speaking
                    .update(cx, |state, cx| state.set(speaking, cx));
                return;
            }
            VoiceEvent::Disconnected(reason) => {
                tracing::error!(
                    was_connected = live.connected,
                    "Voice connection ended unexpectedly"
                );
                self.set_state(
                    CallState::Failed(format!("Disconnected: {reason}").into()),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// The watched stream came, went, or changed size.
    fn frame_resized(&mut self, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        let gone = live.frame_size().is_none();
        if live.watching.is_none() {
            return;
        }
        // The stream is gone for now, so its stats are stale.
        if gone {
            self.stream_stats.update(cx, |state, cx| state.clear(cx));
        }
        cx.emit(StreamFrameChanged);
    }

    fn set_state(&mut self, state: CallState, cx: &mut Context<Self>) {
        if let CallState::Live(live) = &mut self.state {
            self.speaking.update(cx, |state, cx| state.clear(cx));
            self.muted_voice.update(cx, |state, cx| state.set(0., cx));
            self.stream_stats.update(cx, |state, cx| state.clear(cx));
            self.stream_audio
                .update(cx, |state, cx| state.set(None, cx));
            if live.watching.is_some() {
                self.voice.watch(None);
            }
            set_sharing(&mut self.voice, live, Sharing::Off);
        }
        self.state = state;
        self.sync_share_views(cx);
        cx.notify();
    }

    /// Keeps the others' previews and our self view to the streams that are
    /// live.
    fn sync_share_views(&self, cx: &mut Context<Self>) {
        let streams = match &self.state {
            CallState::Live(live) => live
                .streams
                .iter()
                .map(|stream| stream.connection_id.clone())
                .filter(|connection_id| *connection_id != live.connection_id)
                .collect(),
            CallState::Joining | CallState::Failed(_) => HashSet::new(),
        };
        self.previews
            .update(cx, |previews, cx| previews.sync(streams, cx));
        if self.live_share().is_none() {
            self.self_view.update(cx, |view, cx| view.stop(cx));
        }
    }
}

/// The server lists our stream, and keeps its preview, only while it is live.
fn set_sharing(voice: &mut VoiceSession, live: &mut Live, sharing: Sharing) {
    let was_live = live.sharing == Sharing::Live;
    live.sharing = sharing;
    if sharing == Sharing::Off {
        live.share_audio_failed = false;
    }
    if sharing != Sharing::Live {
        live.preview = None;
    }
    if was_live != (sharing == Sharing::Live) {
        voice.stream(!was_live);
    }
}

impl Watching {
    fn new(streamer: ParticipantIdentity) -> Self {
        Self { streamer }
    }
}
