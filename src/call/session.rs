use std::collections::HashSet;

use futures::StreamExt as _;
use gpui_kit::*;
use tokio::sync::watch;

use crate::call::muted_voice::MutedVoiceLevel;
use crate::call::self_view::SelfView;
use crate::call::stream_previews::StreamPreviews;
use crate::call::switches::VoiceSwitches;
use crate::runtime::RUNTIME;
use crate::settings::AppSettings;
use fluxer_client::{Gateway, Session, VoiceServer, VoiceSession};
use fluxer_model::{CallLimits, ChannelId, GuildId, StreamKey};
use lemon_video::{CaptureTarget, ShareSettings};
use lemon_voice::{
    AudioSettings, DeviceStatus, Frame, FrameSize, LiveStream, Microphone, ParticipantIdentity,
    PreviewUploader, ShareId, StreamAudio, StreamStats, StreamViewer, StreamVolumes,
    VoiceConnection, VoiceEvent,
};

pub struct VoiceCall {
    guild: GuildId,
    channel: ChannelId,
    name: SharedString,
    session: Session,
    voice: VoiceSession,
    state: CallState,
    speaking: Entity<SpeakingState>,
    muted_voice: Entity<MutedVoiceLevel>,
    stream_stats: Entity<StreamStatsState>,
    stream_audio: Entity<StreamAudioState>,
    switches: VoiceSwitches,
    share_settings: ShareSettings,
    audio: AudioSettings,
    mic_bitrate: u64,
    stream_volumes: StreamVolumes,
    previews: Entity<StreamPreviews>,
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
    connection_id: String,
    streams: Vec<LiveStream>,
    watching: Option<Watching>,
    sharing: Sharing,
    share_audio_failed: bool,
    remote_audio_failed: bool,
    microphone_unheard: bool,
    devices: Option<DeviceStatus>,
    share_id: ShareId,
    preview: Option<Box<PreviewUploader>>,
    frames: watch::Receiver<Option<Frame>>,
    sizes: watch::Receiver<FrameSize>,
    _events: Task<()>,
    _resized: Task<()>,
    _muted_voice: Task<()>,
}

pub struct Watching {
    pub streamer: ParticipantIdentity,
}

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
    Starting,
    Live,
}

pub enum CallEvent {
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
        if self.microphone_unheard {
            return Some("Others can't hear you");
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

    pub fn frame_size(&self) -> Option<(u32, u32)> {
        let watching = self.watching.as_ref()?;
        match &*self.sizes.borrow() {
            Some((streamer, size)) if *streamer == watching.streamer => Some(*size),
            _ => None,
        }
    }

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
        let mut voice = gateway.join_voice(guild, channel);
        if switches != VoiceSwitches::default() {
            voice.mute(switches.muted(), switches.deafened());
        }
        Self {
            voice,
            previews: cx.new(|cx| StreamPreviews::new(session.clone(), guild, channel, cx)),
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

    pub fn moved(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.channel = channel;
        self.set_state(CallState::Joining, cx);
        self.previews
            .update(cx, |previews, _| previews.set_channel(channel));
    }

    pub fn rename(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.name = name;
        cx.notify();
    }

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
            RUNTIME.handle(),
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
        let muted_voice = crate::call::muted_voice::follow(
            connection.muted_voice(),
            self.muted_voice.downgrade(),
            cx,
        );
        let sizes = lemon_voice::frame_sizes(RUNTIME.handle(), frames.clone());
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
                microphone_unheard: false,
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
        self.stream_stats.update(cx, |stats, cx| stats.clear(cx));
        self.sync_stream_audio(cx);
        cx.notify();
    }

    pub fn share(&mut self, target: CaptureTarget, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        if live.sharing == Sharing::Off {
            live.share_id = live.share_id.next();
            live.connection
                .share(live.share_id, self.share_settings, target);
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

    pub fn stream_audio(&self) -> Option<StreamAudio> {
        self.watched()
            .map(|streamer| self.stream_volumes.stream(streamer))
    }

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
                    RUNTIME.handle(),
                    self.session.clone(),
                    stream,
                    self.channel,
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
            VoiceEvent::MicrophoneUnheard(failed) => live.microphone_unheard = failed,
            VoiceEvent::Devices(status) => live.devices = Some(status),
            VoiceEvent::Speaking(speaking) => {
                self.speaking
                    .update(cx, |state, cx| state.set(speaking, cx));
                return;
            }
            VoiceEvent::Disconnected(reason) => {
                self.set_state(
                    CallState::Failed(format!("Disconnected: {reason}").into()),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn frame_resized(&mut self, cx: &mut Context<Self>) {
        let CallState::Live(live) = &mut self.state else {
            return;
        };
        let gone = live.frame_size().is_none();
        if live.watching.is_none() {
            return;
        }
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
