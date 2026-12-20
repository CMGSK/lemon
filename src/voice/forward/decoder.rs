//! Blocking decoder worker. The receive queue owns each media lease until submission.
use super::recovery::Recovery;
use super::*;
pub(super) fn spawn(
    room: LiveKitRoom,
    mid: Mid,
    packet_rx: std::sync::mpsc::Receiver<(Box<MediaData>, MediaLease)>,
    stop: Arc<AtomicBool>,
    gate: Arc<Gate>,
    metrics: Metrics,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let counters = metrics.counters;
    let snapshot = metrics.snapshot;
    std::thread::Builder::new()
        .name("lemon-video-decode".into())
        .spawn(move || {
            let mut decoder: Option<(Codec, VideoDecoder)> = None;
            let decoded_any = Arc::new(AtomicBool::new(false));
            let mut decrypt_failures = 0u64;

            let mut recovery = Recovery::new(Instant::now());
            while !stop.load(Ordering::Relaxed) {
                if let Some((codec, dec)) = &decoder
                    && (dec.failed() || recovery.stalled())
                {
                    recovery.failed(Instant::now(), dec.hardware().then_some(*codec));
                    drop(decoder.take());
                }
                let (md, lease) = match packet_rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(packet) => packet,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(_) => {
                        if recovery.request_due(
                            Instant::now(),
                            decoded_any.load(Ordering::Acquire),
                            true,
                        ) {
                            room.request_keyframe(mid);
                        }
                        continue;
                    }
                };
                // Until a frame decodes, keep asking: one request may reach the
                // sender before the SFU forwards it, and screen shares send keyframes rarely.
                let now = Instant::now();
                let expired =
                    now.saturating_duration_since(lease.received) > Duration::from_millis(150);

                if expired || !md.contiguous {
                    recovery.gap();
                }
                let has_decoded = decoded_any.load(Ordering::Acquire);
                if recovery.request_due(now, has_decoded, false) {
                    room.request_keyframe(mid);
                }
                counters.received_frames.fetch_add(1, Ordering::Relaxed);
                let codec = md.params.spec().codec;

                // Decrypt E2EE video frames off the signaling/audio driver loop.
                let plain = match room.decrypt_video(codec, &md.data) {
                    Ok(plain) => plain,
                    Err(()) => {
                        decrypt_failures += 1;
                        if decrypt_failures.is_power_of_two() {
                            tracing::warn!(
                                "voice: {decrypt_failures} video frames failed to decrypt (last: {codec:?}, {} bytes)",
                                md.data.len(),
                            );
                        }
                        continue;
                    }
                };
                let payload_slice: &[u8] = plain.as_deref().unwrap_or(&md.data);
                let keyframe = video::is_keyframe(codec, payload_slice);
                if expired || !recovery.admit(now, keyframe) {
                    // Pre-first-keyframe delta frames on stream join aren't real drops.
                    if expired || has_decoded {
                        counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    continue;
                }
                let needs_new = decoder.as_ref().is_none_or(|(c, _)| *c != codec);
                if needs_new {
                    // Drop the previous pipeline before opening a replacement.
                    drop(decoder.take());
                    decoded_any.store(false, Ordering::Release);
                    let cb_counters = counters.clone();
                    let cb_snapshot = snapshot.clone();
                    let cb_gate = gate.clone();
                    let cb_decoded_any = decoded_any.clone();
                    let last_size = Mutex::new(None);
                    decoder =
                        match VideoDecoder::open(codec, recovery.opening(codec), move |decoded| {
                            cb_decoded_any.store(true, Ordering::Relaxed);
                            cb_counters
                                .decoded_at
                                .store(cb_counters.now(), Ordering::Relaxed);
                            let decode_ns = decoded.decode_time.as_nanos() as u64;
                            let size = (decoded.width, decoded.height);
                            let dmabuf = decoded.dmabuf.is_some();
                            let wrap_started = Instant::now();
                            let frame = Arc::new(Nv12Frame::from_decoded(decoded));
                            let wrap_ns = wrap_started.elapsed().as_nanos() as u64;
                            cb_counters.frames.fetch_add(1, Ordering::Relaxed);
                            cb_counters
                                .decode_nanos
                                .fetch_add(decode_ns, Ordering::Relaxed);
                            cb_counters
                                .convert_nanos
                                .fetch_add(wrap_ns, Ordering::Relaxed);
                            if let Ok(mut cached) = last_size.lock()
                                && *cached != Some((size, dmabuf))
                            {
                                *cached = Some((size, dmabuf));
                                if let Ok(mut snap) = cb_snapshot.lock() {
                                    snap.resolution = Some(size);
                                    snap.dmabuf = Some(dmabuf);
                                }
                            }
                            cb_gate.deliver(frame);
                        }) {
                            Ok(dec) => {
                                if let Ok(mut snap) = snapshot.lock() {
                                    snap.video_codec = Some(stats::codec_label(
                                        &codec.to_string(),
                                        &md.params.spec().format.to_string(),
                                    ));
                                    snap.decoder = Some(dec.implementation().to_owned());
                                    snap.hardware = Some(dec.hardware());
                                }
                                Some((codec, dec))
                            }
                            Err(e) => {
                                recovery.failed(Instant::now(), None);
                                tracing::warn!("voice: failed to open video decoder for {codec:?}: {e}");
                                None
                            }
                        };
                }
                let Some((_, dec)) = decoder.as_mut() else {
                    continue;
                };
                if keyframe {
                    counters.key_frames.fetch_add(1, Ordering::Relaxed);
                }
                let pts_ns = ((u128::from(md.time.numer()) * 1_000_000_000) / 90_000) as u64;
                counters
                    .submitted_at
                    .store(counters.now(), Ordering::Relaxed);

                recovery.submitted(now, counters.frames.load(Ordering::Relaxed));
                let pushed = match plain {
                    Some(bytes) => dec.push_received(bytes, pts_ns, lease.received),
                    None => dec.push_received(md.data, pts_ns, lease.received),
                };
                if let Err(e) = pushed {
                    let now = Instant::now();
                    recovery.failed(now, dec.hardware().then_some(codec));
                    drop(decoder.take());
                    tracing::warn!("voice: video decode error: {e}");
                    if recovery.request_due(now, false, false) {
                        room.request_keyframe(mid);
                    }
                }
            }
        })
}
