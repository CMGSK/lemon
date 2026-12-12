//! Session audio owns the microphone publication and remote decoder lifetimes.
use super::*;
use crate::voice::lifecycle::Worker;
struct MicState {
    track: PublishedTrack,
    connection_id: String,
    bitrate: Arc<AtomicU64>,

    stop: Arc<AtomicBool>,
    _worker: Worker,
}

impl Drop for MicState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) struct RemoteAudioDecoder {
    packet_tx: tokio_mpsc::Sender<(Arc<[u8]>, u64, Instant)>,
    active: Arc<std::sync::Mutex<bool>>,
    connection_id: Option<String>,
}

async fn publish_microphone(
    room: &LiveKitRoom,
    mic_pcm_rx: Option<tokio_mpsc::Receiver<crate::voice::audio_io::MicFrame>>,
    bitrate: &Arc<AtomicU64>,
    stop: &Arc<AtomicBool>,
    muted: bool,
) -> Option<(PublishedTrack, Worker)> {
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

    match std::thread::Builder::new()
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
        }) {
        Ok(thread) => Some((track, Worker::new(thread))),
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
        gate: MicrophoneGate,
        deafened: bool,
    ) -> Self {
        let capture_mic = matches!(microphone, Microphone::Publish { .. });
        let capture_gate = gate.clone();
        let devices = settings.clone();
        let opened = tokio::task::spawn_blocking(move || {
            AudioEngine::start(
                capture_mic,
                devices.input.device,
                devices.output.device,
                devices.input.volume,
                capture_gate,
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
        let mic_stop = Arc::new(AtomicBool::new(false));

        let mic_track = if capture_mic {
            publish_microphone(&room, mic_pcm_rx, &mic_bitrate, &mic_stop, gate.muted()).await
        } else {
            None
        };
        Self {
            room,
            events,
            gate,
            mic: mic_track.map(|(track, worker)| MicState {
                _worker: worker,
                track,
                connection_id: me,
                bitrate: mic_bitrate,
                stop: mic_stop,
            }),
            remote_audio: HashMap::new(),
            speaking: Speaking::default(),
            deafened,
            stream_audio: StreamAudio::default(),
            audio,
            settings,
        }
    }
    pub(super) fn set_bitrate(&self, bitrate: u64) {
        if let Some(mic) = &self.mic {
            mic.bitrate.store(bitrate, Ordering::Relaxed);
        }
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
            _ => {}
        }
    }
    pub(super) async fn set_audio(&mut self, settings: AudioSettings) {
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
            self.audio.as_ref(),
            publication,
            self.deafened,
            self.settings.output.volume,
            self.stream_audio,
        )
        .await;
    }

    pub(super) async fn mute(&mut self, muted: bool, deafened: bool) {
        if let Some(mic) = &self.mic {
            self.room.set_track_muted(mic.track, muted).await;
        }
        self.deafened = deafened;
        self.update_playback().await;
    }

    pub(super) fn update_speaking(&mut self) {
        if let (Some(mic), Some(audio)) = (&self.mic, &self.audio)
            && !self.gate.muted()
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
        let audio = self.audio.as_ref().map(|engine| engine.playback());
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
