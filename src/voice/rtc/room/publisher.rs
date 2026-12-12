//! Serializes local track mutations, SDP offers and route replacement.
//! The room driver delivers replies without acquiring the publisher lock.
use super::*;

enum Pending {
    Track(String, oneshot::Sender<proto::TrackInfo>),
    Answer(oneshot::Sender<String>),
}

pub(super) struct PublicationManager {
    state: Arc<RwLock<RoomState>>,
    e2ee: Option<Arc<FrameCryptor>>,
    pending: std::sync::Mutex<Option<Pending>>,
    /// Serializes publisher SDP offer/answer exchanges so two publishes never collide.
    publish_lock: Arc<Mutex<()>>,
    publications: std::sync::Mutex<Publications>,
    /// The last `(minimum, desired)` asked of the publisher's BWE, which a
    /// rejoin's new publisher needs too.
    publisher_bwe: std::sync::Mutex<Option<(u64, u64)>>,
    /// What the publisher peer may send, in bits per second. Zero until the
    /// first estimate.
    egress_estimate: AtomicU64,
}

impl PublicationManager {
    pub(super) fn new(state: Arc<RwLock<RoomState>>, e2ee: Option<Arc<FrameCryptor>>) -> Self {
        Self {
            state,
            e2ee,
            pending: Default::default(),
            publish_lock: Default::default(),
            publications: Default::default(),
            publisher_bwe: Default::default(),
            egress_estimate: Default::default(),
        }
    }
    pub(super) fn cancel(&self) {
        self.pending.lock().unwrap().take();
    }
    pub(super) fn answer(&self, sdp: String) {
        let mut pending = self.pending.lock().unwrap();
        if matches!(*pending, Some(Pending::Answer(_)))
            && let Some(Pending::Answer(tx)) = pending.take()
        {
            let _ = tx.send(sdp);
        }
    }
    pub(super) fn published(&self, resp: proto::TrackPublishedResponse) {
        let mut pending = self.pending.lock().unwrap();
        if matches!(&*pending,Some(Pending::Track(cid,_)) if *cid==resp.cid)
            && let Some(Pending::Track(_, tx)) = pending.take()
            && let Some(track) = resp.track
        {
            let _ = tx.send(track);
        }
    }
    pub(super) fn by_mid(&self, mid: Mid) -> Option<PublishedTrack> {
        self.publications.lock().unwrap().by_mid(mid)
    }
    pub(super) fn estimate(&self, bps: u64) {
        self.egress_estimate.store(bps, Ordering::Relaxed);
    }
    pub(super) fn snapshot(&self) -> Vec<proto::TrackPublishedResponse> {
        self.publications.lock().unwrap().snapshot()
    }
    pub(super) fn try_idle(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.publish_lock
            .try_lock()
            .context("publication in progress")
    }
    /// Invalidate old routes in the same critical section that swaps peers.
    /// The driver polls the returned future alongside incoming SDP replies.
    pub(super) async fn replace(
        self: &Arc<Self>,
        next: RoomState,
    ) -> futures::future::BoxFuture<'static, Result<()>> {
        let guard = self.publish_lock.clone().lock_owned().await;
        let tracks = {
            let mut state = self.state.write().await;
            *state = next;
            self.publications.lock().unwrap().unroute_all()
        };
        let manager = self.clone();
        Box::pin(async move {
            let _guard = guard;
            manager.republish(tracks).await
        })
    }
    pub(super) async fn publish(
        &self,
        request: TrackRequest,
        muted: bool,
    ) -> Result<PublishedTrack> {
        let _guard = self.publish_lock.lock().await;
        let track = self.publications.lock().unwrap().reserve();
        let route = self
            .add_track(&publications::cid(track, &request), &request, muted)
            .await?;
        self.publications
            .lock()
            .unwrap()
            .insert(track, request, route, muted);
        Ok(track)
    }

    pub(super) async fn unpublish_track(&self, track: PublishedTrack) -> Result<()> {
        let _guard = self.publish_lock.lock().await;
        let route = self.publications.lock().unwrap().remove(track);
        match route {
            Some(route) => self.remove_track(route.mid).await,
            None => Ok(()),
        }
    }

    pub(super) async fn set_track_muted(&self, track: PublishedTrack, muted: bool) {
        // The capture gate has already switched. Serialize the server update
        // with rerouting so it always uses the new SID after a rejoin.
        let _guard = self.publish_lock.lock().await;
        let sid = self.publications.lock().unwrap().set_muted(track, muted);
        let Some(sid) = sid else {
            return;
        };
        let signal = self.state.read().await.signal.clone();
        let _ = signal
            .send(proto::signal_request::Message::Mute(
                proto::MuteTrackRequest { sid: sid.0, muted },
            ))
            .await;
    }

    pub(super) fn video_ready(&self, track: PublishedTrack) -> bool {
        self.state.try_read().is_ok_and(|s| {
            s.publisher.video_ready() && self.publications.lock().unwrap().route(track).is_some()
        })
    }
    pub(super) fn video_needs_sync(&self) -> bool {
        self.state
            .try_read()
            .is_ok_and(|s| s.publisher.video_needs_sync())
    }

    /// Sends an encoded video/audio frame (applying LiveKit E2EE automatically if configured).
    /// Frames sent while a rejoin publishes the track again are dropped.
    pub(super) fn write_frame(
        &self,
        track: &PublishedTrack,
        rtp_time: MediaTime,
        data: Arc<[u8]>,
        permission: crate::voice::lifecycle::Transmission,
    ) {
        if !permission.allowed() {
            return;
        }
        // Resolve the route and peer under the same session guard.
        let Ok(st) = self.state.try_read() else {
            return;
        };
        let Some((mid, pt, codec)) = self
            .publications
            .lock()
            .unwrap()
            .route(*track)
            .map(|(route, codec)| (route.mid, route.pt, codec))
        else {
            return;
        };
        let keyframe = match &permission {
            crate::voice::lifecycle::Transmission::Video(_, key) => Some(*key),
            _ => None,
        };
        let payload = match &self.e2ee {
            Some(cryptor) => match cryptor.encrypt(codec, rtp_time.numer() as u32, &data) {
                Some(encrypted) => Arc::from(encrypted.into_boxed_slice()),
                None => {
                    if keyframe.is_some() {
                        st.publisher.video_lost();
                    }
                    return;
                }
            },
            None => data,
        };
        st.publisher.write_frame(EncodedFrame {
            permission,
            keyframe,
            mid,
            pt,
            wallclock: Instant::now(),
            rtp_time,
            data: payload,
        });
    }

    /// The bandwidth str0m estimates the publisher can send, once known.
    pub(super) fn egress_estimate(&self) -> Option<u64> {
        Some(self.egress_estimate.load(Ordering::Relaxed)).filter(|&bps| bps > 0)
    }

    pub(super) fn set_publisher_bwe(&self, minimum_bps: u64, desired_bps: u64) {
        *self.publisher_bwe.lock().unwrap() = Some((minimum_bps, desired_bps));
        if let Ok(st) = self.state.try_read() {
            st.publisher.set_bwe_bitrates(minimum_bps, desired_bps);
        }
    }

    async fn add_track(&self, cid: &str, request: &TrackRequest, muted: bool) -> Result<Route> {
        let (signal, publisher) = {
            let st = self.state.read().await;
            (st.signal.clone(), st.publisher.clone())
        };

        let (mid, offer_sdp) = publisher
            .add_media_and_offer(
                request.kind(),
                Direction::SendOnly,
                Some(request.stream().to_owned()),
                Some(cid.to_owned()),
            )
            .await?;
        let codec = request.codec();
        let offer_sdp = match request.kind() {
            MediaKind::Video => prioritize_video_codec_in_sdp(&offer_sdp, mid.as_ref(), codec),
            MediaKind::Audio => offer_sdp,
        };

        let (track_tx, track_rx) = oneshot::channel();
        *self.pending.lock().unwrap() = Some(Pending::Track(cid.to_owned(), track_tx));
        signal
            .send(proto::signal_request::Message::AddTrack(request.add_track(
                cid,
                muted,
                self.e2ee.is_some(),
            )))
            .await?;
        let track_info = tokio::time::timeout(Duration::from_secs(10), track_rx)
            .await
            .inspect_err(|_| signal.abort())
            .context("timed out waiting for TrackPublished")?
            .context("TrackPublished channel closed")?;

        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await?;

        let pt = publisher
            .negotiated_pt(mid, codec)
            .await
            .ok_or_else(|| anyhow!("{codec} was not negotiated in the publisher's SDP answer"))?;
        Ok(Route {
            sid: TrackSid(track_info.sid.clone()),
            info: track_info,
            mid,
            pt,
        })
    }

    async fn remove_track(&self, mid: Mid) -> Result<()> {
        let (signal, publisher) = {
            let st = self.state.read().await;
            (st.signal.clone(), st.publisher.clone())
        };
        let offer_sdp = publisher.deactivate_media_and_offer(mid).await?;
        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await
    }

    /// The new session after a rejoin knows none of our tracks.
    async fn republish(&self, tracks: Vec<publications::Unrouted>) -> Result<()> {
        for track in tracks {
            match self
                .add_track(&track.cid(), &track.request, track.muted)
                .await
            {
                Ok(route) => {
                    if track.request.kind() == MediaKind::Video {
                        self.state.read().await.publisher.video_lost();
                    }
                    let unpublished = self
                        .publications
                        .lock()
                        .unwrap()
                        .reroute(track.track, route);
                    if let Some(route) = unpublished {
                        self.remove_track(route.mid).await.ok();
                    }
                }
                Err(error) => {
                    return Err(error.context(format!("republishing {}", track.request.name())));
                }
            }
        }
        let bwe = *self.publisher_bwe.lock().unwrap();
        if let Some((minimum, desired)) = bwe {
            self.state
                .read()
                .await
                .publisher
                .set_bwe_bitrates(minimum, desired);
        }
        Ok(())
    }

    async fn negotiate_publisher_offer(
        &self,
        signal: &SignalClient,
        publisher: &RtcPeer,
        offer_sdp: String,
    ) -> Result<()> {
        let (ans_tx, ans_rx) = oneshot::channel();
        *self.pending.lock().unwrap() = Some(Pending::Answer(ans_tx));

        signal
            .send(proto::signal_request::Message::Offer(
                proto::SessionDescription {
                    r#type: "offer".to_owned(),
                    sdp: offer_sdp,
                    ..Default::default()
                },
            ))
            .await?;

        send_trickles(
            signal,
            &publisher.local_candidates_sdp(),
            proto::SignalTarget::Publisher,
        )
        .await;

        let answer_sdp = tokio::time::timeout(Duration::from_secs(10), ans_rx)
            .await
            .inspect_err(|_| signal.abort())
            .context("timed out waiting for publisher SDP answer")?
            .context("publisher answer channel closed")?;

        publisher.accept_answer(answer_sdp).await
    }
}
