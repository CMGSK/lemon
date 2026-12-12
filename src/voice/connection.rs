//! The LiveKit room behind a voice call (`str0m`, PipeWire, and GStreamer).
//! Publishes our microphone, decodes & plays everyone else's audio, and hands
//! screen share events to [`Screenshare`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use str0m::media::{Frequency, MediaTime};
use tokio::sync::{mpsc as tokio_mpsc, watch};

use super::audio_io::AudioEngine;
use super::forward::Frame;
use super::lifecycle::MicrophoneGate;
use super::opus::{OpusDecoder, OpusEncoder};
use super::playback::{self, StreamAudio};
use super::rtc::room::{LiveKitRoom, PublishedTrack, RemotePublication, RoomEvent};
use super::screen_capture::PreviewFrames;
use super::screenshare::{LiveStream, Screenshare, parse_identity};
use super::share::{Share, ShareId};
use super::share_settings::ShareSettings;
use super::speaking::Speaking;
use super::stats::StreamStats;
use super::types::{ParticipantIdentity, TrackKind, TrackSid, TrackSource};
use super::viewers::{StreamViewer, Viewers};
use crate::api::VoiceServer;
use crate::runtime::RUNTIME;
use crate::settings::AudioSettings;
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub enum VoiceEvent {
    /// Sent again when a streamer republishes.
    StreamStarted(LiveStream),
    /// A watched stream only ends once it has had time to come back.
    StreamEnded(ParticipantIdentity),
    /// The watched streamer's, about once a second while frames arrive.
    Stats(ParticipantIdentity, Box<StreamStats>),
    /// The voice connection ids talking right now, ours included.
    Speaking(HashSet<String>),
    /// Our share went live, once the first frame was published. Its frames
    /// can be copied for a preview.
    ShareStarted(ShareId, PreviewFrames),
    /// Our share ended without being asked to: the picker was cancelled, the
    /// capture ended, or publishing failed.
    ShareEnded(ShareId),
    Disconnected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microphone {
    /// At most `bitrate` bits per second, the channel's.
    Publish { bitrate: u64 },
    /// Listen only, so the live tests never record.
    #[cfg(test)]
    Off,
}

/// Dropping the connection leaves the room.
pub struct VoiceConnection {
    requests: UnboundedSender<Request>,
    viewers: Arc<Viewers>,
    gate: MicrophoneGate,
    cancel: CancellationToken,
    sharing: std::sync::Mutex<Option<CancellationToken>>,
}

impl Drop for VoiceConnection {
    fn drop(&mut self) {
        self.gate.set_muted(true);
        self.cancel.cancel();
    }
}

enum Request {
    Watch(Option<ParticipantIdentity>),
    ShowStream(bool),
    Mute { muted: bool, deafened: bool },
    StartShare(ShareId, ShareSettings, CancellationToken),
    ConfigureShare(ShareSettings),
    StopSharing,
    StreamAudio(StreamAudio),
    Audio(AudioSettings),
    MicBitrate(u64),
}

impl VoiceConnection {
    pub fn connect(
        server: &VoiceServer,
        microphone: Microphone,
        settings: AudioSettings,
        muted: bool,
        deafened: bool,
    ) -> (
        Self,
        UnboundedReceiver<VoiceEvent>,
        watch::Receiver<Option<Frame>>,
    ) {
        let (sender, requests) = mpsc::unbounded();
        let (events, received) = mpsc::unbounded();
        let (frames, latest) = watch::channel(None);
        let endpoint = server.endpoint.clone();
        let token = server.token.clone();
        let e2ee_key = server.e2ee_key.clone();
        let me = server.connection_id.clone();

        super::denoise::enable();

        let gate = MicrophoneGate::new(muted || deafened);
        let capture_gate = gate.clone();
        let cancel = CancellationToken::new();
        let closing = cancel.clone();
        RUNTIME.spawn(async move {
            let capture_mic = matches!(microphone, Microphone::Publish { .. });
            let (audio, mic_pcm_rx) = match AudioEngine::start(
                capture_mic,
                settings.input.device.clone(),
                settings.output.device.clone(),
                settings.input.volume, capture_gate.clone(),
            ) {
                Ok((engine, rx)) => (Some(Arc::new(engine)), Some(rx)),
                Err(error) => {
                    eprintln!("voice: no PipeWire audio device: {error}");
                    (None, None)
                }
            };

            let connected = tokio::select! {
                biased;
                _ = closing.cancelled() => return,
                result = LiveKitRoom::connect(&endpoint, &token, false, e2ee_key.as_deref()) => result,
            };
            match connected {
                Ok((room, room_events)) => {
                    let mic_bitrate = Arc::new(AtomicU64::new(match microphone {
                        Microphone::Publish { bitrate } => bitrate,
                        #[cfg(test)]
                        Microphone::Off => 64_000,
                    }));
                    let mic_muted = Arc::new(AtomicBool::new(capture_gate.muted()));
                    let mic_stop = Arc::new(AtomicBool::new(false));

                    let mic_track = if capture_mic {
                        tokio::select! {
                            biased;
                            _ = closing.cancelled() => { room.close().await; return; }
                            track = publish_microphone(&room, mic_pcm_rx, &mic_bitrate, &mic_stop, capture_gate.muted()) => track,
                        }
                    } else {
                        None
                    };

                    let screenshare = Screenshare::new(events.clone(), frames);
                    let live = Live {
                        room,
                        events,
                        screenshare,
                        mic: mic_track.map(|track| MicState {
                            track,
                            connection_id: me,
                            bitrate: mic_bitrate,
                            muted: mic_muted,
                            stop: mic_stop,
                        }),
                        remote_audio: HashMap::new(),
                        speaking: Speaking::default(),
                        deafened,
                        share: None,
                        stream_audio: StreamAudio::default(),
                        audio,
                        settings,
                    };
                    live.run(room_events, requests, closing).await;
                }
                Err(error) => {
                    events
                        .unbounded_send(VoiceEvent::Disconnected(error.to_string()))
                        .ok();
                }
            }
        });

        let viewers = Viewers::new({
            let requests = sender.clone();
            move |shown| {
                requests.unbounded_send(Request::ShowStream(shown)).ok();
            }
        });

        (
            Self {
                requests: sender,
                gate,
                cancel,
                sharing: Default::default(),
                viewers,
            },
            received,
            latest,
        )
    }

    pub fn watch(&self, streamer: Option<ParticipantIdentity>) {
        self.requests.unbounded_send(Request::Watch(streamer)).ok();
    }

    pub fn view_stream(&self) -> StreamViewer {
        self.viewers.open()
    }

    pub fn mute(&self, muted: bool, deafened: bool) {
        let muted = muted || deafened;
        self.gate.set_muted(muted);
        self.requests
            .unbounded_send(Request::Mute { muted, deafened })
            .ok();
    }

    pub fn share(&self, id: ShareId, settings: ShareSettings) {
        let token = self.cancel.child_token();
        if let Some(old) = self.sharing.lock().unwrap().replace(token.clone()) {
            old.cancel();
        }
        self.requests
            .unbounded_send(Request::StartShare(id, settings, token))
            .ok();
    }

    pub fn configure_share(&self, settings: ShareSettings) {
        self.requests
            .unbounded_send(Request::ConfigureShare(settings))
            .ok();
    }

    pub fn stop_sharing(&self) {
        if let Some(old) = self.sharing.lock().unwrap().take() {
            old.cancel();
        }
        self.requests.unbounded_send(Request::StopSharing).ok();
    }

    pub fn set_mic_bitrate(&self, bitrate: u64) {
        self.requests
            .unbounded_send(Request::MicBitrate(bitrate))
            .ok();
    }

    pub fn set_audio(&self, settings: AudioSettings) {
        self.requests.unbounded_send(Request::Audio(settings)).ok();
    }

    pub(super) fn set_stream_audio(&self, audio: StreamAudio) {
        self.requests
            .unbounded_send(Request::StreamAudio(audio))
            .ok();
    }
}

struct MicState {
    track: PublishedTrack,
    connection_id: String,
    bitrate: Arc<AtomicU64>,
    muted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Drop for MicState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct RemoteAudioDecoder {
    packet_tx: tokio_mpsc::Sender<(Arc<[u8]>, u64, Instant)>,
    active: Arc<std::sync::Mutex<bool>>,
    connection_id: Option<String>,
}

async fn publish_microphone(
    room: &LiveKitRoom,
    mic_pcm_rx: Option<tokio_mpsc::Receiver<super::audio_io::MicFrame>>,
    bitrate: &Arc<AtomicU64>,
    stop: &Arc<AtomicBool>,
    muted: bool,
) -> Option<PublishedTrack> {
    let mut pcm_rx = mic_pcm_rx?;
    let track = match room
        .publish_audio_track(
            "microphone",
            TrackSource::Microphone,
            true,
            "microphone",
            muted,
        )
        .await
    {
        Ok(track) => track,
        Err(error) => {
            eprintln!("voice: listening only: {error}");
            return None;
        }
    };

    let enc_room = room.clone();
    let enc_track = track;
    let enc_bitrate = bitrate.clone();
    let enc_stop = stop.clone();

    if let Err(error) = std::thread::Builder::new()
        .name("lemon-mic-opus".into())
        .spawn(move || {
            let mut applied_br = enc_bitrate.load(Ordering::Relaxed);
            let encoder = match OpusEncoder::new(1, applied_br, true) {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("voice: mic opus encoder failed: {e}");
                    RUNTIME.spawn(async move {
                        let _ = enc_room.unpublish_track(enc_track).await;
                    });
                    return;
                }
            };
            while !enc_stop.load(Ordering::Relaxed) {
                let Some(mut frame) = pcm_rx.blocking_recv() else {
                    break;
                };
                let Some(pcm) = frame.process() else { continue };
                let want_br = enc_bitrate.load(Ordering::Relaxed);
                if want_br != applied_br {
                    encoder.set_bitrate(want_br);
                    applied_br = want_br;
                }
                if let Ok((pkt, ts)) = encoder.encode_20ms(&pcm)
                    && frame.current()
                    && !enc_stop.load(Ordering::Acquire)
                {
                    enc_room.write_frame(
                        &enc_track,
                        MediaTime::new(ts, Frequency::FORTY_EIGHT_KHZ),
                        pkt,
                        frame.permission(),
                    );
                }
            }
        })
    {
        eprintln!("voice: starting microphone thread: {error}");
        let _ = room.unpublish_track(track).await;
        return None;
    }

    Some(track)
}

async fn subscribe_microphone(room: &LiveKitRoom, publication: &RemotePublication) {
    if publication.source == TrackSource::Microphone {
        room.set_subscribed(&publication.participant_sid, &publication.sid, true)
            .await;
    }
}

struct Live {
    room: LiveKitRoom,
    events: UnboundedSender<VoiceEvent>,
    screenshare: Screenshare,
    mic: Option<MicState>,
    remote_audio: HashMap<TrackSid, RemoteAudioDecoder>,
    speaking: Speaking,
    deafened: bool,
    share: Option<Share>,
    stream_audio: StreamAudio,
    audio: Option<Arc<AudioEngine>>,
    settings: AudioSettings,
}

impl Live {
    async fn run(
        mut self,
        mut room_events: tokio_mpsc::UnboundedReceiver<RoomEvent>,
        mut requests: UnboundedReceiver<Request>,
        closing: CancellationToken,
    ) {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                biased;
                _ = closing.cancelled() => break,
                request = requests.next() => match request {
                    Some(Request::Watch(streamer)) => self.screenshare.watch(&self.room, streamer).await,
                    Some(Request::ShowStream(shown)) => self.screenshare.show(&self.room, shown).await,
                    Some(Request::Mute { muted, deafened }) => self.mute(muted, deafened).await,
                    Some(Request::StartShare(id, settings, cancel)) => if !cancel.is_cancelled() { self.share(id, settings, cancel); },
                    Some(Request::ConfigureShare(settings)) => {
                        if let Some(share) = &self.share {
                            share.configure(settings);
                        }
                    }
                    Some(Request::StopSharing) => self.share = None,
                    Some(Request::StreamAudio(audio)) => {
                        self.stream_audio = audio;
                        self.update_playback().await;
                    }
                    Some(Request::Audio(settings)) => self.set_audio(settings).await,
                    Some(Request::MicBitrate(bitrate)) => {
                        if let Some(mic) = &self.mic {
                            mic.bitrate.store(bitrate, Ordering::Relaxed);
                        }
                    }
                    None => break,
                },
                _ = tick.tick() => self.update_speaking(),
                event = room_events.recv() => match event {
                    Some(event) => {
                        if !self.handle(event).await {
                            break;
                        }
                    }
                    None => break,
                },
                () = sleep_until(self.screenshare.gives_up()) => {
                    self.screenshare.give_up(&self.room).await;
                }
            }
        }
        self.share = None;
        self.screenshare.stop();
        self.stop_remote_audio();
        self.room.close().await;
    }

    fn share(&mut self, id: ShareId, settings: ShareSettings, cancel: CancellationToken) {
        self.share = Some(Share::start(
            id,
            settings,
            self.room.clone(),
            self.events.clone(),
            cancel,
        ));
    }

    async fn set_audio(&mut self, settings: AudioSettings) {
        if let Some(audio) = &self.audio {
            if settings.input.device != self.settings.input.device {
                audio.set_input_device(settings.input.device.clone());
            }
            if settings.output.device != self.settings.output.device {
                audio.set_output_device(settings.output.device.clone());
            }
            audio.set_input_volume(settings.input.volume);
        }
        self.settings = settings;
        self.update_playback().await;
    }

    async fn update_playback(&self) {
        for participant in self.room.remote_participants().await.values() {
            for publication in participant.publications.values() {
                if publication.kind == TrackKind::Audio
                    && self.remote_audio.contains_key(&publication.sid)
                {
                    self.play(publication).await;
                }
            }
        }
    }

    async fn play(&self, publication: &RemotePublication) {
        playback::apply(
            &self.room,
            self.audio.as_deref(),
            publication,
            self.deafened,
            self.settings.output.volume,
            self.stream_audio,
        )
        .await;
    }

    async fn mute(&mut self, muted: bool, deafened: bool) {
        if let Some(mic) = &self.mic {
            mic.muted.store(muted, Ordering::Relaxed);
            self.room.set_track_muted(mic.track, muted).await;
        }
        self.deafened = deafened;
        self.update_playback().await;
    }

    fn update_speaking(&mut self) {
        if let (Some(mic), Some(audio)) = (&self.mic, &self.audio)
            && !mic.muted.load(Ordering::Relaxed)
        {
            self.speaking
                .note_local_rms(&mic.connection_id, audio.mic_rms());
        }
        if let Some(speaking) = self.speaking.changed() {
            self.events
                .unbounded_send(VoiceEvent::Speaking(speaking))
                .ok();
        }
    }

    fn stop_remote_audio(&mut self) {
        for (sid, worker) in std::mem::take(&mut self.remote_audio) {
            self.retire_audio(&sid, worker);
        }
    }

    fn retire_audio(&self, sid: &TrackSid, worker: RemoteAudioDecoder) {
        *worker.active.lock().unwrap() = false;
        if let Some(conn) = worker.connection_id {
            self.speaking.forget(&conn);
        }
        if let Some(audio) = &self.audio {
            audio.remove_remote_track(sid);
        }
    }

    fn spawn_remote_audio(&mut self, publication: &RemotePublication) {
        let sid = publication.sid.clone();
        let connection_id = if publication.source == TrackSource::Microphone {
            parse_identity(publication.participant_identity.as_str()).map(|(_, conn)| conn)
        } else {
            None
        };
        if let Some(old) = self.remote_audio.remove(&sid) {
            self.retire_audio(&sid, old);
        }
        let (tx, mut rx) = tokio_mpsc::channel::<(Arc<[u8]>, u64, Instant)>(5);
        let active = Arc::new(std::sync::Mutex::new(true));
        let running = active.clone();
        let audio = self.audio.clone();
        let speaking = self.speaking.clone();
        let conn_for_thread = connection_id.clone();
        let sid_for_thread = sid.clone();

        RUNTIME.spawn(async move {
            let opened = tokio::task::spawn_blocking(move || {
                OpusDecoder::new(move |pcm| {
                    let guard = running.lock().unwrap();
                    if !*guard {
                        return;
                    }
                    if let Some(conn) = &conn_for_thread {
                        speaking.note_remote(conn, pcm);
                    }
                    if let Some(audio) = &audio {
                        audio.push_remote_pcm(&sid_for_thread, pcm);
                    }
                })
            })
            .await;
            let decoder = match opened {
                Ok(Ok(decoder)) => decoder,
                Ok(Err(error)) => {
                    eprintln!("voice: failed to open audio decoder: {error}");
                    return;
                }
                Err(error) => {
                    eprintln!("voice: audio decoder task failed: {error}");
                    return;
                }
            };
            while let Some((pkt, pts_ns, received)) = rx.recv().await {
                if received.elapsed() <= Duration::from_millis(100)
                    && decoder.push(pkt, pts_ns).is_err()
                {
                    break;
                }
            }
            tokio::task::spawn_blocking(move || drop(decoder));
        });

        self.remote_audio.insert(
            sid,
            RemoteAudioDecoder {
                packet_tx: tx,
                active,
                connection_id,
            },
        );
    }

    async fn handle(&mut self, event: RoomEvent) -> bool {
        match &event {
            RoomEvent::Connected { participants } => {
                for p in participants {
                    for publication in p.publications.values() {
                        subscribe_microphone(&self.room, publication).await;
                    }
                }
            }
            RoomEvent::TrackPublished { publication, .. } => {
                subscribe_microphone(&self.room, publication).await;
            }
            RoomEvent::TrackSubscribed { publication, .. } => {
                if publication.kind == TrackKind::Audio {
                    self.spawn_remote_audio(publication);
                    self.play(publication).await;
                }
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                if let Some(removed) = self.remote_audio.remove(&publication.sid) {
                    self.retire_audio(&publication.sid, removed);
                }
            }
            RoomEvent::Reconnecting => self.stop_remote_audio(),
            RoomEvent::KeyframeRequested(track) => {
                if let Some(share) = &self.share {
                    share.request_keyframe(*track);
                }
            }
            RoomEvent::SubscriberIngressStats { track_sid, stats } => {
                self.screenshare.update_ingress_stats(track_sid, stats);
            }
            RoomEvent::SubscriberPeerStats(stats, relayed) => {
                self.screenshare.update_peer_stats(stats, *relayed);
            }
            RoomEvent::Disconnected(reason) => {
                self.events
                    .unbounded_send(VoiceEvent::Disconnected(reason.clone()))
                    .ok();
                return false;
            }
            _ => {}
        }

        // Route owned MediaData without cloning payload buffers.
        if let RoomEvent::MediaData {
            track_sid,
            data,
            lease,
        } = event
        {
            if let Some(dec) = self.remote_audio.get(&track_sid) {
                let pts_ns = ((u128::from(data.time.numer()) * 1_000_000_000) / 48_000) as u64;
                let _ = dec.packet_tx.try_send((data.data, pts_ns, lease.received));
            } else {
                self.screenshare.push_video_media(&track_sid, data, lease);
            }
            return true;
        }

        self.screenshare.handle(&self.room, &event).await;
        true
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}
