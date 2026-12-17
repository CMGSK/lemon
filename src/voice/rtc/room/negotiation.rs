//! One publisher exchange at a time under PublicationManager's mutation lock.
//! Signaling callbacks take only the pending-reply lock so the driver can
//! complete the exchange while the publisher awaits it.
use super::*;
enum Pending {
    Track(String, oneshot::Sender<Result<proto::TrackInfo>>),
    Answer(oneshot::Sender<String>),
}

#[derive(Debug, thiserror::Error)]
#[error("timed out waiting for TrackPublished for {name} (CID {cid})")]
pub(in crate::voice) struct TrackPublishTimeout {
    name: String,
    cid: String,
}

#[derive(Default)]
pub(super) struct Negotiation {
    pending: std::sync::Mutex<Option<Pending>>,
}

// The publication lock outlives this guard, including on cancellation.
struct Exchange<'a>(&'a Negotiation);
impl Drop for Exchange<'_> {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Negotiation {
    fn begin(&self, pending: Pending) -> Exchange<'_> {
        *self.pending.lock().unwrap() = Some(pending);
        Exchange(self)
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
        self.finish_track(
            &resp.cid,
            resp.track
                .context("TrackPublished did not include track info"),
        );
    }

    pub(super) fn request_response(&self, resp: proto::RequestResponse) {
        use proto::request_response::{Reason, Request};
        let Some(Request::AddTrack(request)) = resp.request else {
            return;
        };
        if crate::voice::rtc::signal::voice_debug() {
            eprintln!(
                "voice: received AddTrack response (CID {}, reason {})",
                request.cid, resp.reason
            );
        }
        let reason = match Reason::try_from(resp.reason) {
            Ok(Reason::Ok | Reason::Queued) => return,
            Ok(reason) => reason.as_str_name().to_owned(),
            Err(_) => resp.reason.to_string(),
        };
        let error = if resp.message.is_empty() {
            anyhow!("LiveKit rejected AddTrack ({reason})")
        } else {
            anyhow!("LiveKit rejected AddTrack ({reason}): {}", resp.message)
        };
        self.finish_track(&request.cid, Err(error));
    }

    fn finish_track(&self, cid: &str, result: Result<proto::TrackInfo>) {
        let mut pending = self.pending.lock().unwrap();
        if matches!(&*pending, Some(Pending::Track(expected, _)) if expected == cid)
            && let Some(Pending::Track(_, tx)) = pending.take()
        {
            let _ = tx.send(result);
        }
    }
    pub(super) async fn add_track(
        &self,
        state: &RwLock<RoomState>,
        encrypted: bool,
        cid: &str,
        request: &TrackRequest,
        muted: bool,
    ) -> Result<Route> {
        let (signal, publisher) = {
            let st = state.read().await;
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
        let exchange = self.begin(Pending::Track(cid.to_owned(), track_tx));
        signal
            .send(proto::signal_request::Message::AddTrack(
                request.add_track(cid, muted, encrypted),
            ))
            .await?;
        let track_info = tokio::time::timeout(Duration::from_secs(10), track_rx)
            .await
            .map_err(|_| TrackPublishTimeout {
                name: request.name().to_owned(),
                cid: cid.to_owned(),
            })?
            .context("publication reply channel closed")??;

        drop(exchange);
        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await?;

        let pt = publisher
            .negotiated_pt(mid, codec)
            .await
            .ok_or_else(|| anyhow!("{codec} was not negotiated in the publisher's SDP answer"))?;
        Ok(Route {
            sid: TrackSid::from(track_info.sid.as_str()),
            info: track_info,
            mid,
            pt,
        })
    }

    pub(super) async fn remove_track(&self, state: &RwLock<RoomState>, mid: Mid) -> Result<()> {
        let (signal, publisher) = {
            let st = state.read().await;
            (st.signal.clone(), st.publisher.clone())
        };
        let offer_sdp = publisher.deactivate_media_and_offer(mid).await?;
        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await
    }

    async fn negotiate_publisher_offer(
        &self,
        signal: &SignalClient,
        publisher: &RtcPeer,
        offer_sdp: String,
    ) -> Result<()> {
        let (ans_tx, ans_rx) = oneshot::channel();
        let _exchange = self.begin(Pending::Answer(ans_tx));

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

pub(super) async fn accept_offer(shared: &RoomShared, desc: proto::SessionDescription) {
    if crate::voice::voice_debug() {
        eprintln!("voice: received subscriber SDP offer");
    }
    let (signal, subscriber) = {
        let st = shared.state.read().await;
        (st.signal.clone(), st.subscriber.clone())
    };
    match subscriber.accept_offer(desc.sdp.clone()).await {
        Ok(answer_sdp) => {
            let answer = proto::SessionDescription {
                r#type: "answer".into(),
                sdp: answer_sdp,
                id: desc.id,
                ..Default::default()
            };
            {
                let mut session = shared.session.lock().unwrap();
                session.offer = Some(desc);
                session.answer = Some(answer.clone());
            }
            let _ = signal
                .send(proto::signal_request::Message::Answer(answer))
                .await;
            send_trickles(
                &signal,
                &subscriber.local_candidates_sdp(),
                proto::SignalTarget::Subscriber,
            )
            .await;
        }
        Err(e) => eprintln!("voice: subscriber accept_offer failed: {e}"),
    }
}

#[test]
fn replies_are_scoped_to_the_current_exchange() {
    let negotiation = Negotiation::default();
    let (tx, mut rx) = oneshot::channel();
    let guard = negotiation.begin(Pending::Track("new".into(), tx));
    negotiation.answer("unrelated".into());
    negotiation.published(proto::TrackPublishedResponse {
        cid: "old".into(),
        track: Some(Default::default()),
    });
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    drop(guard);
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    let (tx, mut rx) = oneshot::channel();
    let _guard = negotiation.begin(Pending::Answer(tx));
    negotiation.published(proto::TrackPublishedResponse {
        cid: "new".into(),
        track: Some(Default::default()),
    });
    negotiation.answer("expected".into());
    assert_eq!(rx.try_recv().unwrap(), "expected");
}
