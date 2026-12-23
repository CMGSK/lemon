use super::*;
use crate::lifecycle::{AudioRetry, Worker};
use futures::future::BoxFuture;

type MicReceiver = tokio_mpsc::Receiver<crate::audio::io::MicFrame>;

struct PendingMicrophone {
    pcm: MicReceiver,
    retry: AudioRetry,
}

pub(super) struct MicrophonePublication {
    microphone: PendingMicrophone,
    muted: bool,
    result: anyhow::Result<PublishedTrack>,
}

struct MicState {
    track: PublishedTrack,

    stop: Arc<AtomicBool>,
    _worker: Worker,
}

impl Drop for MicState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) struct RemoteAudioDecoder {
    publication: RemotePublication,
    retry: AudioRetry,
    packet_tx: tokio_mpsc::Sender<(Arc<[u8]>, u64, Instant)>,
    active: Arc<std::sync::Mutex<bool>>,
    connection_id: Option<String>,
}

async fn start_microphone(
    room: &LiveKitRoom,
    track: PublishedTrack,
    mut pcm_rx: MicReceiver,
    bitrate: &Arc<AtomicU64>,
) -> Option<MicState> {
    for _ in 0..pcm_rx.len() {
        let _ = pcm_rx.try_recv();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let enc_room = room.clone();
    let enc_track = track;
    let enc_bitrate = bitrate.clone();
    let enc_stop = stop.clone();
    let runtime = tokio::runtime::Handle::current();
    match std::thread::Builder::new()
        .name("lemon-mic-opus".into())
        .spawn(move || {
            let mut applied_br = enc_bitrate.load(Ordering::Relaxed);
            let encoder = match OpusEncoder::new(1, applied_br, true) {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("voice: mic opus encoder failed: {e}");
                    runtime.spawn(async move {
                        let _ = enc_room.unpublish_track(enc_track).await;
                    });
                    return;
                }
            };
            let mut processor = crate::audio::io::MicProcessor::new();
            while !enc_stop.load(Ordering::Relaxed) {
                let Some(mut frame) = pcm_rx.blocking_recv() else {
                    break;
                };
                let Some(pcm) = frame.process(&mut processor) else {
                    continue;
                };
                let want_br = enc_bitrate.load(Ordering::Relaxed);
                if want_br != applied_br {
                    encoder.set_bitrate(want_br);
                    applied_br = want_br;
                }
                if let Ok((pkt, ts)) = encoder.encode_20ms_float(&pcm)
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
        }) {
        Ok(thread) => Some(MicState {
            track,
            stop,
            _worker: Worker::new(thread),
        }),
        Err(error) => {
            eprintln!("voice: starting microphone thread: {error}");
            let _ = room.unpublish_track(track).await;
            None
        }
    }
}

async fn subscribe_microphone(room: &LiveKitRoom, publication: &RemotePublication) {
    if publication.source == TrackSource::Microphone {
        room.set_subscribed(&publication.participant_sid, &publication.sid, true)
            .await;
    }
}

pub(super) struct SessionAudio {
    room: LiveKitRoom,
    events: UnboundedSender<VoiceEvent>,
    gate: MicrophoneGate,
    mic: Option<MicState>,
    me: String,
    mic_bitrate: Arc<AtomicU64>,
    pending_mic: Option<PendingMicrophone>,
    mic_publication: Option<BoxFuture<'static, MicrophonePublication>>,
    mic_warning: bool,
    device_status: Option<DeviceStatus>,
    device_warning_after: Instant,
    pending_decoders: HashMap<TrackSid, (RemotePublication, AudioRetry)>,
    decoder_warning: bool,
    remote_audio: HashMap<TrackSid, RemoteAudioDecoder>,
    speaking: Speaking,
    deafened: bool,
    stream_audio: StreamAudio,
    audio: Option<AudioEngine>,
    settings: AudioSettings,
}

impl SessionAudio {
    pub(super) async fn open(
        room: LiveKitRoom,
        events: UnboundedSender<VoiceEvent>,
        microphone: Microphone,
        me: String,
        settings: AudioSettings,
        control: &SessionControl,
        deafened: bool,
    ) -> Self {
        let capture_mic = matches!(microphone, Microphone::Publish { .. });
        let gate = control.gate.clone();
        let mixer = control.mixer.clone();
        let capture_gate = gate.clone();
        let muted_voice = control.muted_voice.clone();
        let devices = settings.clone();
        let opened = tokio::task::spawn_blocking(move || {
            AudioEngine::start(
                capture_mic,
                devices.input.device,
                devices.output.device,
                devices.input.volume,
                capture_gate,
                muted_voice,
                mixer,
            )
        })
        .await;
        let (audio, mic_pcm_rx) = match opened {
            Ok(Ok((engine, rx))) => (Some(engine), Some(rx)),
            Ok(Err(e)) => {
                eprintln!("voice: no PipeWire audio device: {e}");
                (None, None)
            }
            Err(e) => {
                eprintln!("voice: audio initialization failed: {e}");
                (None, None)
            }
        };
        let mic_bitrate = Arc::new(AtomicU64::new(match microphone {
            Microphone::Publish { bitrate } => bitrate,
            #[cfg(test)]
            Microphone::Off => 64_000,
        }));
        if audio.is_none() {
            let _ =
                events.unbounded_send(VoiceEvent::Devices(DeviceStatus::unavailable(capture_mic)));
        }
        Self {
            room,
            events,
            gate,
            mic: None,
            me,
            mic_bitrate,
            pending_mic: if capture_mic {
                mic_pcm_rx.map(|pcm| PendingMicrophone {
                    pcm,
                    retry: AudioRetry::default(),
                })
            } else {
                None
            },
            mic_publication: None,
            mic_warning: false,
            device_status: None,
            device_warning_after: Instant::now() + Duration::from_millis(500),
            pending_decoders: Default::default(),
            decoder_warning: false,
            remote_audio: HashMap::new(),
            speaking: Speaking::default(),
            deafened,
            stream_audio: StreamAudio::default(),
            audio,
            settings,
        }
    }
    pub(super) fn set_bitrate(&self, bitrate: u64) {
        self.mic_bitrate.store(bitrate, Ordering::Relaxed);
    }
    pub(super) async fn set_stream_audio(&mut self, audio: StreamAudio) {
        self.stream_audio = audio;
        self.update_playback().await;
    }
    pub(super) fn decoder(&self, sid: &TrackSid) -> Option<&RemoteAudioDecoder> {
        self.remote_audio.get(sid)
    }
    pub(super) async fn handle(&mut self, event: &RoomEvent) {
        match event {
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
                    self.pending_decoders.remove(&publication.sid);
                    self.spawn_remote_audio(publication, AudioRetry::default());
                    self.play(publication).await;
                }
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                self.pending_decoders.remove(&publication.sid);
                if let Some(removed) = self.remote_audio.remove(&publication.sid) {
                    self.retire_audio(&publication.sid, removed);
                }
            }
            RoomEvent::Reconnecting => self.stop_remote_audio(),
            RoomEvent::Reconnected => {
                if let Some(microphone) = &mut self.pending_mic {
                    microphone.retry = AudioRetry::default();
                }
            }
            _ => {}
        }
    }
    pub(super) fn set_audio(&mut self, settings: AudioSettings) {
        if let Some(audio) = &self.audio {
            if settings.input.device != self.settings.input.device {
                audio.set_input_device(settings.input.device.clone());
            }
            if settings.output.device != self.settings.output.device {
                audio.set_output_device(settings.output.device.clone());
            }
            audio.set_input_volume(settings.input.volume);
        }
        let playback_changed = settings.output.volume != self.settings.output.volume
            || settings.users != self.settings.users;
        self.settings = settings;
        if playback_changed {
            for worker in self.remote_audio.values() {
                self.set_playback_gain(&worker.publication);
            }
        }
    }

    async fn update_playback(&mut self) {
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

    async fn play(&mut self, publication: &RemotePublication) {
        self.set_playback_gain(publication);
        if publication.source == TrackSource::ScreenshareAudio {
            self.room
                .set_track_enabled(&publication.sid, !self.deafened && !self.stream_audio.muted)
                .await;
        }
    }

    fn set_playback_gain(&self, publication: &RemotePublication) {
        let Some(audio) = &self.audio else { return };
        let user_audio = parse_identity(publication.participant_identity.as_str())
            .map_or_default(|(user_id, _)| self.settings.user_audio(user_id));
        playback::apply(
            audio,
            publication,
            self.deafened,
            self.settings.output.volume,
            self.stream_audio,
            user_audio,
        );
    }

    pub(super) async fn mute(&mut self, muted: bool, deafened: bool) {
        if let Some(mic) = &self.mic {
            self.room.set_track_muted(mic.track, muted).await;
        }
        self.deafened = deafened;
        self.update_playback().await;
    }

    pub(super) async fn tick(&mut self, active: bool) {
        if let Some(engine) = &self.audio {
            let status = engine.status();
            if self.device_status != Some(status)
                && (self.device_status.is_some()
                    || status.output && status.input != Some(false)
                    || Instant::now() >= self.device_warning_after)
            {
                self.device_status = Some(status);
                let _ = self.events.unbounded_send(VoiceEvent::Devices(status));
            }
            if active && status.input == Some(true) {
                self.publish_pending_microphone();
            }
        }
        self.recover_decoders(Instant::now()).await;
        self.update_speaking();
    }

    fn publish_pending_microphone(&mut self) {
        let now = Instant::now();
        let Some(microphone) = self.pending_mic.take_if(|mic| mic.retry.can_start(now)) else {
            return;
        };
        let room = self.room.clone();
        let muted = self.gate.muted();
        self.mic_publication = Some(Box::pin(async move {
            let result = room
                .publish_audio_track(
                    "microphone",
                    TrackSource::Microphone,
                    true,
                    "microphone",
                    muted,
                )
                .await;
            MicrophonePublication {
                microphone,
                muted,
                result,
            }
        }));
    }

    pub(super) async fn microphone_published(&mut self) -> MicrophonePublication {
        match self.mic_publication.as_mut() {
            Some(publication) => publication.await,
            None => std::future::pending().await,
        }
    }

    pub(super) async fn finish_microphone(&mut self, publication: MicrophonePublication) {
        self.mic_publication = None;
        let MicrophonePublication {
            mut microphone,
            muted,
            result,
        } = publication;
        match result {
            Ok(track) => {
                let current_mute = self.gate.muted();
                if current_mute != muted {
                    self.room.set_track_muted(track, current_mute).await;
                }
                self.mic =
                    start_microphone(&self.room, track, microphone.pcm, &self.mic_bitrate).await;
                self.warn_microphone(self.mic.is_none());
            }
            Err(error) => {
                eprintln!("voice: couldn't send the microphone: {error:#}");
                microphone.retry.failed(Instant::now());
                self.warn_microphone(microphone.retry.exhausted());
                self.pending_mic = Some(microphone);
            }
        }
    }

    fn warn_microphone(&mut self, failed: bool) {
        if self.mic_warning != failed {
            self.mic_warning = failed;
            let _ = self
                .events
                .unbounded_send(VoiceEvent::MicrophoneUnheard(failed));
        }
    }

    async fn recover_decoders(&mut self, now: Instant) {
        let failed: Vec<_> = self
            .remote_audio
            .extract_if(|_, worker| worker.packet_tx.is_closed())
            .collect();
        for (sid, worker) in failed {
            let mut retry = worker.retry;
            retry.failed(now);
            self.pending_decoders
                .insert(sid.clone(), (worker.publication.clone(), retry));
            self.retire_audio(&sid, worker);
        }
        let ready: Vec<_> = self
            .pending_decoders
            .extract_if(|_, (_, retry)| retry.ready(now))
            .collect();
        for (_, (publication, retry)) in ready {
            self.spawn_remote_audio(&publication, retry);
            self.play(&publication).await;
        }
        let failed = self
            .pending_decoders
            .values()
            .any(|(_, retry)| retry.exhausted());
        if self.decoder_warning != failed {
            self.decoder_warning = failed;
            let _ = self
                .events
                .unbounded_send(VoiceEvent::RemoteAudioUnavailable(failed));
        }
    }

    fn update_speaking(&mut self) {
        if let (Some(_), Some(audio)) = (&self.mic, &self.audio) {
            let level = audio.take_mic_rms();
            if !self.gate.muted() {
                self.speaking.note_local_rms(&self.me, level);
            }
        }
        if let Some(speaking) = self.speaking.changed() {
            self.events
                .unbounded_send(VoiceEvent::Speaking(speaking))
                .ok();
        }
    }

    fn stop_remote_audio(&mut self) {
        self.pending_decoders.clear();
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

    fn spawn_remote_audio(&mut self, publication: &RemotePublication, retry: AudioRetry) {
        let sid = publication.sid.clone();
        let connection_id = if publication.source == TrackSource::Microphone {
            parse_identity(publication.participant_identity.as_str()).map(|(_, conn)| conn)
        } else {
            None
        };
        if let Some(old) = self.remote_audio.remove(&sid) {
            self.retire_audio(&sid, old);
        }
        let (tx, mut rx) = tokio_mpsc::channel::<(Arc<[u8]>, u64, Instant)>(16);
        let active = Arc::new(std::sync::Mutex::new(true));
        let running = active.clone();
        let audio = self.audio.as_ref().map(|engine| engine.playback());
        let speaker = connection_id
            .as_deref()
            .map(|conn| self.speaking.register(conn));
        let sid_for_thread = sid.clone();

        let skip_when_deafened = connection_id.is_none();
        let audio_check = audio.clone();
        tokio::spawn(async move {
            let decoder = match OpusDecoder::new(move |pcm| {
                let guard = running.lock().unwrap();
                if !*guard {
                    return;
                }
                if let Some(speaker) = &speaker {
                    speaker.note_remote(pcm);
                }
                if let Some(audio) = &audio {
                    audio.push_remote_pcm(&sid_for_thread, pcm);
                }
            }) {
                Ok(decoder) => decoder,
                Err(error) => {
                    eprintln!("voice: failed to open audio decoder: {error}");
                    return;
                }
            };
            while let Some((pkt, pts_ns, received)) = rx.recv().await {
                if skip_when_deafened
                    && audio_check
                        .as_ref()
                        .is_some_and(|audio| audio.is_deafened())
                {
                    continue;
                }
                if received.elapsed() <= Duration::from_millis(200)
                    && let Err(error) = decoder.push(pkt, pts_ns)
                {
                    eprintln!("voice: Opus decode failed: {error}");
                    break;
                }
            }
        });

        self.remote_audio.insert(
            sid,
            RemoteAudioDecoder {
                publication: publication.clone(),
                retry,
                packet_tx: tx,
                active,
                connection_id,
            },
        );
    }
}
impl Drop for SessionAudio {
    fn drop(&mut self) {
        self.stop_remote_audio();
    }
}

impl RemoteAudioDecoder {
    pub(super) fn push(&self, data: str0m::media::MediaData, received: Instant) {
        let pts_ns = ((u128::from(data.time.numer()) * 1_000_000_000) / 48_000) as u64;
        let _ = self.packet_tx.try_send((data.data, pts_ns, received));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn failed_decoder_retries_only_while_subscribed() {
        let (room, _ws) = crate::rtc::room::loopback_room().await;
        let (events, _) = mpsc::unbounded();
        let mut audio = SessionAudio {
            room: room.clone(),
            events,
            gate: MicrophoneGate::new(true),
            mic: None,
            me: String::new(),
            mic_bitrate: Default::default(),
            pending_mic: None,
            mic_publication: None,
            mic_warning: false,
            device_status: None,
            device_warning_after: Instant::now(),
            pending_decoders: Default::default(),
            decoder_warning: false,
            remote_audio: Default::default(),
            speaking: Default::default(),
            deafened: false,
            stream_audio: Default::default(),
            audio: None,
            settings: Default::default(),
        };
        let sid = TrackSid::from("mic");
        let publication = RemotePublication {
            sid: sid.clone(),
            participant_sid: "remote".into(),
            participant_identity: ParticipantIdentity::from("user_42_remote"),
            kind: TrackKind::Audio,
            source: TrackSource::Microphone,
        };
        let now = Instant::now();
        let (tx, rx) = tokio_mpsc::channel(1);
        drop(rx);
        let active = Arc::new(std::sync::Mutex::new(true));
        audio.remote_audio.insert(
            sid.clone(),
            RemoteAudioDecoder {
                packet_tx: tx,
                active: active.clone(),
                publication: publication.clone(),
                connection_id: None,
                retry: Default::default(),
            },
        );
        audio.recover_decoders(now).await;
        assert!(!*active.lock().unwrap());
        assert!(audio.decoder(&sid).is_none());
        audio.recover_decoders(now + Duration::from_secs(1)).await;
        assert!(audio.decoder(&sid).is_some());
        audio.remote_audio.get_mut(&sid).unwrap().packet_tx = tokio_mpsc::channel(1).0;
        audio.recover_decoders(now + Duration::from_secs(2)).await;
        assert!(audio.pending_decoders.contains_key(&sid));
        audio
            .handle(&RoomEvent::TrackUnsubscribed { publication })
            .await;
        audio.recover_decoders(now + Duration::from_secs(10)).await;
        assert!(audio.decoder(&sid).is_none());
        room.close().await;
    }
}
