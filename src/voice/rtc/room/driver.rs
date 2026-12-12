//! Drive signaling while the publisher awaits answers. Dropping the restoration
//! future cancels the previous session and releases its publication lock.
use super::*;

async fn announce_restored(shared: &RoomShared, events: &mpsc::UnboundedSender<RoomEvent>) {
    let _ = events.send(RoomEvent::Reconnected);
    for participant in shared.participants.read().await.values() {
        for publication in participant.publications.values() {
            let _ = events.send(RoomEvent::TrackPublished {
                participant: participant.clone(),
                publication: publication.clone(),
            });
        }
    }
}

pub(super) async fn run(
    shared: Arc<RoomShared>,
    mut signal_events: SignalEvents,
    mut pub_events: mpsc::UnboundedReceiver<PeerEvent>,
    mut sub_events: mpsc::UnboundedReceiver<PeerEvent>,
    event_tx: mpsc::UnboundedSender<RoomEvent>,
    cancel: Arc<tokio::sync::Notify>,
) {
    let mut restoring: Option<futures::future::BoxFuture<'static, Result<()>>> = None;
    let mut failures = 0u32;
    let mut decrypt_failures = 0u64;
    let mut mid_to_pub: HashMap<Mid, RemotePublication> = HashMap::new();
    loop {
        let reason = loop {
            tokio::select! {
                _ = cancel.notified() => return,
                result = async { restoring.as_mut().unwrap().await }, if restoring.is_some() => {
                    if let Err(error) = result {
                        break format!("media restoration failed: {error:#}");
                    }
                    restoring = None;
                    failures = 0;
                    announce_restored(&shared, &event_tx).await;
                }
                ev = sub_events.recv() => match ev {
                    Some(PeerEvent::LocalCandidate(candidate)) => {
                        let signal = shared.state.read().await.signal.clone();
                        send_trickles(&signal, &[candidate], proto::SignalTarget::Subscriber).await;
                    }
                    Some(PeerEvent::MediaAdded(info)) => {
                        handle_subscriber_media_added(&shared, &mut mid_to_pub, info, &event_tx).await;
                    }
                    Some(PeerEvent::MediaResumed(info)) => {
                        if !mid_to_pub.contains_key(&info.mid) {
                            handle_subscriber_media_added(&shared, &mut mid_to_pub, info, &event_tx).await;
                        }
                    }
                    Some(PeerEvent::MediaPaused { mid }) => {
                        if let Some(publication) = mid_to_pub.remove(&mid) {
                            let _ = event_tx.send(RoomEvent::TrackUnsubscribed { publication });
                        }
                    }
                    Some(PeerEvent::MediaData(mut data, lease)) => {
                        if let Some(pub_info) = mid_to_pub.get(&data.mid) {
                            if let Some(cryptor) = &shared.e2ee {
                                let codec = data.params.spec().codec;
                                match cryptor.decrypt(codec, &data.data) {
                                    Some(plain) => data.data = Arc::from(plain.into_boxed_slice()),
                                    None => {
                                        decrypt_failures += 1;
                                        if decrypt_failures.is_power_of_two() {
                                            eprintln!(
                                                "voice: {decrypt_failures} frames failed to decrypt (last: {codec:?}, {} bytes from {})",
                                                data.data.len(),
                                                pub_info.sid.0,
                                            );
                                        }
                                        continue;
                                    }
                                }
                            }
                            let _ = event_tx.send(RoomEvent::MediaData {
                                track_sid: pub_info.sid.clone(),
                                data, lease,
                            });
                        }
                    }
                    Some(PeerEvent::IngressStats(stats)) => {
                        if let Some(pub_info) = mid_to_pub.get(&stats.mid) {
                            let _ = event_tx.send(RoomEvent::SubscriberIngressStats {
                                track_sid: pub_info.sid.clone(),
                                stats,
                            });
                        }
                    }
                    Some(PeerEvent::PeerStats(stats, relayed)) => {
                        let _ = event_tx.send(RoomEvent::SubscriberPeerStats(stats, relayed));
                    }
                    Some(_) => {}
                    None => break "subscriber peer closed".to_owned(),
                },
                ev = pub_events.recv() => match ev {
                    Some(PeerEvent::LocalCandidate(candidate)) => {
                        let signal = shared.state.read().await.signal.clone();
                        send_trickles(&signal, &[candidate], proto::SignalTarget::Publisher).await;
                    }
                    Some(PeerEvent::KeyframeRequest { mid }) => {
                        let track = shared.publications.lock().unwrap().by_mid(mid);
                        if let Some(track) = track {
                            let _ = event_tx.send(RoomEvent::KeyframeRequested(track));
                        }
                    }
                    Some(PeerEvent::BweEstimate(bps)) => {
                        shared.egress_estimate.store(bps, Ordering::Relaxed);
                    }
                    Some(_) => {}
                    None => break "publisher peer closed".to_owned(),
                },
                sig = signal_events.recv() => match sig {
                    Some(SignalEvent::Message(msg)) => {
                        use proto::{signal_response::Message, leave_request::Action};
                        match *msg {
                            Message::RefreshToken(token) => shared.session.lock().unwrap().refresh(token),
                            Message::Leave(leave) => {
                                let reason = format!("{:?}", leave.reason());
                                match leave_action(&leave) {
                                    Action::Disconnect => {
                                        shared.cancel_negotiation().await;
                                        let _ = event_tx.send(RoomEvent::Disconnected(reason));
                                        return;
                                    }
                                    Action::Resume if restoring.is_none() => {
                                        let resumed = tokio::select! {
                                            _ = cancel.notified() => return,
                                            result = shared.resume() => result,
                                        };
                                        match resumed {
                                            Ok(events) => {
                                                signal_events = events;
                                                continue;
                                            }
                                            Err(error) if error.is::<Terminated>() => {
                                                let _ = event_tx.send(RoomEvent::Disconnected(error.to_string()));
                                                return;
                                            }
                                            Err(_) => {} // Fall back to a fresh session.
                                        }
                                    }
                                    _ => {}
                                }
                                break reason;
                            }
                            msg => handle_signal(msg, &shared, &mut mid_to_pub, &event_tx).await,
                        }
                    }
                    Some(SignalEvent::Close(reason)) => {
                        break reason;
                    }
                    None => {
                        break "signal stream closed".to_owned();
                    }
                },
            }
        };

        // Retry on a fresh peer. Reusing an unanswered offer could apply
        // a delayed answer to the next negotiation.
        let retrying = restoring.take().is_some();
        if retrying {
            failures += 1;
        }
        shared.cancel_negotiation().await;
        if failures >= 3 {
            let _ = event_tx.send(RoomEvent::Disconnected(reason));
            return;
        }

        // Attempt full automatic rejoin (handles server restarts / transient drops).
        let _ = event_tx.send(RoomEvent::Reconnecting);
        {
            let st = shared.state.read().await;
            st.publisher.shutdown();
            st.subscriber.shutdown();
            st.signal.close().await;
        }

        shared.egress_estimate.store(0, Ordering::Relaxed);
        let mut reconnected = None;
        for attempt in 0..8u32 {
            let backoff = Duration::from_millis(250 * (1u64 << (attempt + failures).min(4)));
            tokio::select! {
                _ = cancel.notified() => return,
                _ = tokio::time::sleep(backoff) => {}
            }
            let attempt = async {
                let token = shared.session.lock().unwrap().token.clone();
                let (sig, join_resp, sig_ev) =
                    connect_signal(&shared.url, &token, shared.auto_subscribe).await?;
                let (p, p_ev, s, s_ev) = spawn_peers(&shared.url, &join_resp).await?;
                Ok::<_, anyhow::Error>((sig, join_resp, sig_ev, p, p_ev, s, s_ev))
            };
            tokio::select! {
                _ = cancel.notified() => return,
                result = attempt => match result {
                    Ok(session) => {
                        reconnected = Some(session);
                        break;
                    }
                    Err(error) if error.is::<Terminated>() => {
                        let _ = event_tx.send(RoomEvent::Disconnected(format!("{error:#}")));
                        return;
                    }
                    Err(_) => continue,
                },
            }
        }

        let Some((sig, join_resp, new_sig_ev, new_pub, new_pub_ev, new_sub, new_sub_ev)) =
            reconnected
        else {
            let _ = event_tx.send(RoomEvent::Disconnected(reason));
            return;
        };

        // Serialize the entire swap with publication changes. The driver must
        // keep polling signaling while the new SDP offers are outstanding.
        let guard = tokio::select! {
            _ = cancel.notified() => return,
            lock = shared.publish_lock.clone().lock_owned() => lock,
        };
        let tracks = {
            let mut st = shared.state.write().await;
            let mut session = shared.session.lock().unwrap();
            *session = Session::joined(&join_resp, std::mem::take(&mut session.token));
            st.signal = sig;
            st.publisher = new_pub;
            st.subscriber = new_sub;
            shared.publications.lock().unwrap().unroute_all()
        };
        restoring = Some(Box::pin({
            let shared = shared.clone();
            async move {
                let _guard = guard;
                shared.republish(tracks).await
            }
        }));
        mid_to_pub.clear();
        {
            let mut participants = shared.participants.write().await;
            participants.clear();
            for p in &join_resp.other_participants {
                let rp = participant_from_proto(p);
                participants.insert(rp.identity.clone(), rp);
            }
        }
        signal_events = new_sig_ev;
        pub_events = new_pub_ev;
        sub_events = new_sub_ev;
    }
}

async fn handle_subscriber_media_added(
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    info: AddedMediaInfo,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    // LiveKit formats subscriber msid as `<participant_sid>|<track_sid>` or `track_id == track_sid`.
    let candidate_sids = [
        info.track_id.clone(),
        info.stream_id
            .split('|')
            .nth(1)
            .unwrap_or_default()
            .to_owned(),
    ];

    let found = {
        let participants = shared.participants.read().await;
        participants
            .values()
            .flat_map(|p| p.publications.values())
            .find(|pub_info| {
                candidate_sids
                    .iter()
                    .any(|sid| !sid.is_empty() && sid == pub_info.sid.as_str())
            })
            .cloned()
    };

    let publication = found.unwrap_or_else(|| RemotePublication {
        participant_sid: info
            .stream_id
            .split('|')
            .next()
            .unwrap_or_default()
            .to_owned(),
        participant_identity: ParticipantIdentity(info.stream_id.clone()),
        sid: TrackSid(if !info.track_id.is_empty() {
            info.track_id.clone()
        } else {
            format!("mid-{}", info.mid)
        }),
        kind: match info.kind {
            MediaKind::Video => TrackKind::Video,
            MediaKind::Audio => TrackKind::Audio,
        },
        source: TrackSource::Unknown,
    });

    if info.kind == MediaKind::Video {
        let sub = shared.state.read().await.subscriber.clone();
        sub.request_keyframe(info.mid);
    }

    mid_to_pub.insert(info.mid, publication.clone());

    let _ = event_tx.send(RoomEvent::TrackSubscribed {
        mid: info.mid,
        publication,
    });
}

async fn handle_signal(
    msg: proto::signal_response::Message,
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    use proto::signal_response::Message;
    match msg {
        Message::Offer(desc) => {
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
        Message::Answer(desc) => {
            if let Some(tx) = shared.pending_answer.lock().await.take() {
                let _ = tx.send(desc.sdp);
            }
        }
        Message::Trickle(trickle) => {
            if let Ok(init) = serde_json::from_str::<TrickleCandidateInit>(&trickle.candidate_init)
            {
                let st = shared.state.read().await;
                match proto::SignalTarget::try_from(trickle.target) {
                    Ok(proto::SignalTarget::Publisher) => {
                        st.publisher.add_remote_candidate(init.candidate);
                    }
                    Ok(proto::SignalTarget::Subscriber) => {
                        st.subscriber.add_remote_candidate(init.candidate);
                    }
                    Err(_) => {}
                }
            }
        }
        Message::TrackPublished(resp) => {
            if let Some(tx) = shared.pending_tracks.lock().await.remove(&resp.cid)
                && let Some(track) = resp.track
            {
                let _ = tx.send(track);
            }
        }
        Message::Update(update) => {
            handle_participant_update(shared, mid_to_pub, update.participants, event_tx).await;
        }
        _ => {}
    }
}

async fn handle_participant_update(
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    updates: Vec<proto::ParticipantInfo>,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    for p in updates {
        if p.identity == shared.local_identity {
            continue;
        }
        let identity = ParticipantIdentity(p.identity.clone());
        let state = proto::participant_info::State::try_from(p.state)
            .unwrap_or(proto::participant_info::State::Active);

        if state == proto::participant_info::State::Disconnected {
            if let Some(prev) = shared.participants.write().await.remove(&identity) {
                for publication in prev.publications.values() {
                    unsubscribe_track(mid_to_pub, publication, event_tx);
                    let _ = event_tx.send(RoomEvent::TrackUnpublished {
                        participant: prev.clone(),
                        publication: publication.clone(),
                    });
                }
                let _ = event_tx.send(RoomEvent::ParticipantDisconnected(identity));
            }
            continue;
        }

        let next = participant_from_proto(&p);
        let prev = shared
            .participants
            .write()
            .await
            .insert(identity.clone(), next.clone());

        let prev_sids: HashSet<TrackSid> = prev
            .as_ref()
            .map(|old| old.publications.keys().cloned().collect())
            .unwrap_or_default();
        let next_sids: HashSet<TrackSid> = next.publications.keys().cloned().collect();

        // Newly published tracks.
        for sid in next_sids.difference(&prev_sids) {
            if let Some(publication) = next.publications.get(sid) {
                let _ = event_tx.send(RoomEvent::TrackPublished {
                    participant: next.clone(),
                    publication: publication.clone(),
                });
            }
        }

        // Unpublished tracks.
        if let Some(old) = prev {
            for sid in prev_sids.difference(&next_sids) {
                if let Some(publication) = old.publications.get(sid) {
                    unsubscribe_track(mid_to_pub, publication, event_tx);
                    let _ = event_tx.send(RoomEvent::TrackUnpublished {
                        participant: next.clone(),
                        publication: publication.clone(),
                    });
                }
            }
        }
    }
}

fn unsubscribe_track(
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    publication: &RemotePublication,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    let mut removed = 0;
    mid_to_pub.retain(|_, p| {
        if p.sid == publication.sid {
            removed += 1;
            false
        } else {
            true
        }
    });
    for _ in 0..removed {
        let _ = event_tx.send(RoomEvent::TrackUnsubscribed {
            publication: publication.clone(),
        });
    }
}
