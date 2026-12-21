//! One session owns the call from dialing through shutdown. User actions
//! revoke local transmission synchronously, including while signaling waits.
use super::audio::SessionAudio;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Connecting,
    Active,
    Recovering,
    Closed,
}
struct State {
    phase: Phase,
    share: Option<CancellationToken>,
}

pub(super) struct SessionControl {
    state: std::sync::Mutex<State>,
    cancel: CancellationToken,
    pub(super) gate: MicrophoneGate,
    pub(super) mixer: Arc<PlaybackMixer>,
    pub(super) muted_voice: MutedVoice,
}
impl SessionControl {
    pub(super) fn new(muted: bool, deafened: bool) -> Self {
        let mixer = Arc::new(PlaybackMixer::default());
        mixer.set_deafened(deafened);
        Self {
            state: std::sync::Mutex::new(State {
                phase: Phase::Connecting,
                share: None,
            }),
            cancel: CancellationToken::new(),
            gate: MicrophoneGate::new(muted || deafened),
            mixer,
            muted_voice: MutedVoice::default(),
        }
    }
    fn active(&self) -> bool {
        self.state.lock().unwrap().phase == Phase::Active
    }
    fn transition(&self, next: Phase) -> bool {
        use Phase::*;
        let mut state = self.state.lock().unwrap();
        match (state.phase, next) {
            (Connecting | Recovering, Active) | (Active | Recovering, Recovering) => {
                state.phase = next;
                true
            }
            _ => false,
        }
    }
    pub(super) fn set_muted(&self, muted: bool, deafened: bool) {
        let state = self.state.lock().unwrap();
        if state.phase != Phase::Closed {
            self.mixer.set_deafened(deafened);
            self.gate.set_muted(muted || deafened);
        }
    }
    pub(super) fn start_share(&self) -> Option<CancellationToken> {
        let mut state = self.state.lock().unwrap();
        if state.phase == Phase::Closed {
            return None;
        }
        let token = self.cancel.child_token();
        let old = state.share.replace(token.clone());
        drop(state);
        if let Some(old) = old {
            old.cancel();
        }
        Some(token)
    }
    pub(super) fn stop_share(&self) {
        let old = self.state.lock().unwrap().share.take();
        if let Some(old) = old {
            old.cancel();
        }
    }
    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.phase = Phase::Closed;
        self.mixer.set_deafened(true);
        self.gate.set_muted(true);
        drop(state);
        self.cancel.cancel();
    }
}

pub(super) struct VoiceSession {
    pub(super) control: Arc<SessionControl>,
    pub(super) events: UnboundedSender<VoiceEvent>,
    pub(super) requests: UnboundedReceiver<Request>,
    pub(super) frames: watch::Sender<Option<Frame>>,
}

impl Drop for VoiceSession {
    fn drop(&mut self) {
        self.control.close();
    }
}
impl VoiceSession {
    pub(super) async fn run(
        mut self,
        server: VoiceServer,
        microphone: Microphone,
        settings: AudioSettings,
        deafened: bool,
    ) {
        let closing = self.control.cancel.clone();
        let result = tokio::select! {
            biased;
            _ = closing.cancelled() => return,
            result = LiveKitRoom::connect(&server.endpoint, &server.token, false, server.e2ee_key.as_deref()) => result,
        };
        let (room, room_events) = match result {
            Ok(pair) => pair,
            Err(error) => {
                self.control.close();
                let _ = self
                    .events
                    .unbounded_send(VoiceEvent::Disconnected(error.to_string()));
                return;
            }
        };
        if matches!(microphone, Microphone::Publish { .. }) {
            crate::voice::denoise::enable(&tokio::runtime::Handle::current());
        }
        let _ = self.events.unbounded_send(VoiceEvent::Connected);
        // Cancelling setup or a slow command drops all local workers before
        // the bounded network close. No request has to wait for negotiation.
        let run = async {
            let audio = SessionAudio::open(
                room.clone(),
                self.events.clone(),
                microphone,
                server.connection_id,
                settings,
                &self.control,
                deafened,
            )
            .await;
            if !self.control.transition(Phase::Active) {
                return;
            }
            let live = ActiveCall {
                room: room.clone(),
                control: self.control.clone(),
                events: self.events.clone(),
                screenshare: Screenshare::new(self.events.clone(), self.frames.clone()),
                audio,
                share: None,
            };
            live.run(room_events, &mut self.requests).await;
        };
        tokio::select! {
            biased;
            _ = closing.cancelled() => {}
            _ = run => {}
        }
        self.control.close();
        room.close().await;
    }
}

struct ActiveCall {
    control: Arc<SessionControl>,
    room: LiveKitRoom,
    events: UnboundedSender<VoiceEvent>,
    screenshare: Screenshare,
    audio: SessionAudio,
    share: Option<Share>,
}
impl Drop for ActiveCall {
    fn drop(&mut self) {
        self.control.close();
        self.screenshare.stop();
    }
}
impl ActiveCall {
    async fn run(
        mut self,
        mut room_events: tokio_mpsc::UnboundedReceiver<RoomEvent>,
        requests: &mut UnboundedReceiver<Request>,
    ) {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                request = requests.next() => match request {
                    Some(Request::Watch(streamer)) => self.screenshare.watch(&self.room, streamer).await,
                    Some(Request::ShowStream(shown)) => self.screenshare.show(&self.room, shown).await,
                    Some(Request::Mute { muted, deafened }) => self.audio.mute(muted, deafened).await,
                    Some(Request::StartShare(id, settings, cancel)) => if !cancel.is_cancelled() { self.share(id, settings, cancel); },
                    Some(Request::ConfigureShare(settings)) => {
                        if let Some(share) = &self.share {
                            share.configure(settings);
                        }
                    }
                    Some(Request::StopSharing) => self.share = None,

                    Some(Request::StreamAudio(audio)) => self.audio.set_stream_audio(audio).await,
                    Some(Request::Audio(settings)) => self.audio.set_audio(settings),
                    Some(Request::MicBitrate(bitrate)) => self.audio.set_bitrate(bitrate),
                    None => break,
                },
                _ = tick.tick() => self.audio.tick(self.control.active()).await,
                publication = self.audio.microphone_published() => {
                    self.audio.finish_microphone(publication).await;
                }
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

    async fn handle(&mut self, event: RoomEvent) -> bool {
        match &event {
            RoomEvent::Reconnecting => {
                if !self.control.transition(Phase::Recovering) {
                    return true;
                }
            }
            RoomEvent::Reconnected => {
                if !self.control.transition(Phase::Active) {
                    return true;
                }
            }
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

        if let RoomEvent::MediaData {
            track_sid,
            data,
            lease,
        } = event
        {
            if let Some(decoder) = self.audio.decoder(&track_sid) {
                decoder.push(*data, lease.received);
            } else {
                self.screenshare.push_video_media(&track_sid, data, lease);
            }
            return true;
        }

        self.audio.handle(&event).await;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_is_terminal_even_if_a_late_rejoin_arrives() {
        let call = SessionControl::new(false, false);
        assert!(call.transition(Phase::Active));
        let first = call.start_share().unwrap();
        let second = call.start_share().unwrap();
        assert!(first.is_cancelled());
        assert!(call.transition(Phase::Recovering));
        // Each failed restoration can leave temporary routes to invalidate.
        assert!(call.transition(Phase::Recovering));
        assert!(call.transition(Phase::Active));
        assert!(!second.is_cancelled());
        call.close();
        call.set_muted(false, false);
        assert!(call.gate.muted() && second.is_cancelled());
        assert!(!call.transition(Phase::Active));
        assert!(call.start_share().is_none());
    }

    #[tokio::test]
    async fn leaving_interrupts_an_unanswered_handshake() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = VoiceServer {
            token: "test".into(),
            endpoint: format!("ws://{}", listener.local_addr().unwrap()),
            connection_id: "viewer".into(),
            channel_id: None,
            e2ee_key: None,
        };
        let (call, mut events, _) = VoiceConnection::connect(
            &tokio::runtime::Handle::current(),
            &server,
            Microphone::Off,
            AudioSettings::default(),
            false,
            false,
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            let (_socket, _) = listener.accept().await.unwrap();
            drop(call);
            assert!(events.next().await.is_none());
        })
        .await
        .expect("leave waited for the server");
    }
}
