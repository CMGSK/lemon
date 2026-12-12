//! Lock-free `f32` SPSC ring buffer per remote track + flat snapshot for the
//! real-time PipeWire playout thread. Only the session edits membership.

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;

use crate::voice::{opus::SAMPLE_RATE, types::TrackSid};

/// Maximum buffered stereo samples per remote track (~200 ms at 48 kHz stereo)
/// before older samples are trimmed to bound latency.
const MAX_TRACK_BUFFER_SAMPLES: usize = (SAMPLE_RATE as usize / 5) * 2;
/// Pre-buffer target (~40 ms) on a freshly started remote track before playout.
const JITTER_PREFILL_SAMPLES: usize = (SAMPLE_RATE as usize / 25) * 2;
/// Power-of-two ring capacity (> `MAX_TRACK_BUFFER_SAMPLES` + room for burst
/// arrivals without overwriting unread samples while `mix()` runs).
const RING_CAP: usize = 32_768;
const RING_MASK: usize = RING_CAP - 1;
const INV_S16: f32 = 1.0 / 32768.0;

struct TrackPlayback {
    buf: Box<[UnsafeCell<f32>]>,
    /// Monotonically increasing write cursor (producer: decoder task only).
    write: AtomicUsize,
    /// Monotonically increasing read cursor (consumer: RT playout thread only).
    read: AtomicUsize,
    primed: AtomicBool,
    gain_bits: AtomicU32,
}

// SAFETY: `TrackPlayback` is single-producer (`push` on one decoder task per
// track) and single-consumer (`mix` on the PipeWire RT thread). The producer
// writes only slots in `[write, read + RING_CAP)` before publishing `write`
// with `Release`, and the consumer reads only slots in `[read, write)` after
// observing `write` with `Acquire`.
unsafe impl Send for TrackPlayback {}
unsafe impl Sync for TrackPlayback {}

impl TrackPlayback {
    fn new(gain: f32) -> Self {
        let mut vec = Vec::with_capacity(RING_CAP);
        for _ in 0..RING_CAP {
            vec.push(UnsafeCell::new(0.0));
        }
        Self {
            buf: vec.into_boxed_slice(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            primed: AtomicBool::new(false),
            gain_bits: AtomicU32::new(gain.to_bits()),
        }
    }

    fn push(&self, pcm: &[i16]) {
        // Keep stereo pairs intact.
        let mut src = &pcm[..pcm.len() & !1];
        if src.is_empty() {
            return;
        }
        // If a single push exceeds the ring capacity, keep only the newest tail.
        if src.len() > RING_CAP - 2 {
            src = &src[src.len() - (RING_CAP - 2)..];
        }
        let n = src.len();
        let write = self.write.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        let used = write.wrapping_sub(read);
        let free = RING_CAP.saturating_sub(used);
        if n > free {
            // Playout consumer has stalled past `RING_CAP` (~341 ms). Drop this
            // packet rather than mutating `self.read` from the producer thread,
            // preserving strict SPSC ownership of `self.buf` and `self.read`.
            return;
        }

        let start = write & RING_MASK;
        let first = n.min(RING_CAP - start);
        // SAFETY: `[start, start + first)` and `[0, n - first)` are exclusively
        // owned by the single producer until `self.write` is updated with Release.
        unsafe {
            let base = self.buf.as_ptr() as *mut f32;
            let dst1 = std::slice::from_raw_parts_mut(base.add(start), first);
            for (d, &s) in dst1.iter_mut().zip(&src[..first]) {
                *d = f32::from(s) * INV_S16;
            }
            if first < n {
                let dst2 = std::slice::from_raw_parts_mut(base, n - first);
                for (d, &s) in dst2.iter_mut().zip(&src[first..]) {
                    *d = f32::from(s) * INV_S16;
                }
            }
        }
        self.write.store(write.wrapping_add(n), Ordering::Release);
    }

    fn mix(&self, output: &mut [f32]) {
        let write = self.write.load(Ordering::Acquire);
        let mut read = self.read.load(Ordering::Relaxed);
        let mut avail = write.wrapping_sub(read);

        if avail > MAX_TRACK_BUFFER_SAMPLES {
            // Trim oldest stereo pairs to bound playout latency.
            let drop = (avail - MAX_TRACK_BUFFER_SAMPLES) & !1;
            read = read.wrapping_add(drop);
            avail = write.wrapping_sub(read);
        }

        if !self.primed.load(Ordering::Relaxed) {
            if avail < JITTER_PREFILL_SAMPLES {
                // Persist any latency trim even before primed.
                self.read.store(read, Ordering::Release);
                return;
            }
            self.primed.store(true, Ordering::Relaxed);
        }

        let gain = f32::from_bits(self.gain_bits.load(Ordering::Relaxed));
        let to_read = output.len().min(avail);
        let mut last_stereo = (0.0f32, 0.0f32);
        if to_read > 0 {
            let start = read & RING_MASK;
            let first = to_read.min(RING_CAP - start);
            // SAFETY: `[read, read + to_read)` was published by `self.write`
            // with `Release` (observed via `Acquire` above) and will not be
            // overwritten until we advance `self.read` with `Release`.
            unsafe {
                let base = self.buf.as_ptr() as *const f32;
                let src1 = std::slice::from_raw_parts(base.add(start), first);
                for (dst, &s) in output[..first].iter_mut().zip(src1) {
                    *dst += s * gain;
                }
                if first < to_read {
                    let src2 = std::slice::from_raw_parts(base, to_read - first);
                    for (dst, &s) in output[first..to_read].iter_mut().zip(src2) {
                        *dst += s * gain;
                    }
                }
                if to_read >= 2 && (to_read & 1) == 0 {
                    let last_l_idx = read.wrapping_add(to_read - 2) & RING_MASK;
                    let last_r_idx = read.wrapping_add(to_read - 1) & RING_MASK;
                    last_stereo = (*base.add(last_l_idx) * gain, *base.add(last_r_idx) * gain);
                }
            }
            read = read.wrapping_add(to_read);
        }

        if to_read < output.len() {
            // Smoothly ramp down to zero on a mid-callback underrun so jitter
            // spikes do not produce an audible step-to-zero click/crackle.
            if to_read >= 2 && (to_read & 1) == 0 {
                let fade_frames = ((output.len() - to_read) / 2).min(32);
                let (last_l, last_r) = last_stereo;
                for i in 0..fade_frames {
                    let scale = (fade_frames - i) as f32 / (fade_frames + 1) as f32;
                    let idx = to_read + i * 2;
                    output[idx] += last_l * scale;
                    output[idx + 1] += last_r * scale;
                }
            }
            self.primed.store(false, Ordering::Relaxed);
        }
        self.read.store(read, Ordering::Release);
    }
}

#[derive(Default)]
struct TrackSnapshot {
    /// Contiguous slice iterated by the RT PipeWire playout thread (no hash
    /// table walk on the audio callback).
    flat: Vec<Arc<TrackPlayback>>,
    by_sid: HashMap<TrackSid, Arc<TrackPlayback>>,
}

impl TrackSnapshot {
    fn from_map(by_sid: HashMap<TrackSid, Arc<TrackPlayback>>) -> Self {
        let flat = by_sid.values().cloned().collect();
        Self { flat, by_sid }
    }
}

#[derive(Default)]
pub(in crate::voice) struct PlaybackMixer {
    deafened: AtomicBool,
    tracks: ArcSwap<TrackSnapshot>,
    /// Previous snapshots parked here until the next non-RT edit so the
    /// PipeWire `RT_PROCESS` thread never drops the last `Arc` and calls `free`.
    retired: Mutex<Vec<Arc<TrackSnapshot>>>,
}

impl PlaybackMixer {
    pub(in crate::voice) fn set_deafened(&self, deafened: bool) {
        self.deafened.store(deafened, Ordering::Release);
    }

    pub(in crate::voice) fn is_deafened(&self) -> bool {
        self.deafened.load(Ordering::Acquire)
    }

    pub(in crate::voice) fn mix(&self, output: &mut [f32]) {
        let snap = self.tracks.load();
        for track in &snap.flat {
            track.mix(output);
        }
        // Drain queued samples but silence the entire callback, even when
        // signaling or a track-gain update is still in flight.
        if self.deafened.load(Ordering::Acquire) {
            output.fill(0.0);
        }
    }

    /// Configures playback gain and mute state for a remote audio track.
    pub fn set_track_gain(&self, sid: &TrackSid, gain: f64, enabled: bool) {
        if !enabled || gain <= 0.0 {
            self.remove_remote_track(sid);
            return;
        }
        let snap = self.tracks.load();
        if let Some(track) = snap.by_sid.get(sid) {
            track
                .gain_bits
                .store((gain as f32).to_bits(), Ordering::Relaxed);
        } else {
            // Only the connection loop changes membership. Decoders can never
            // recreate an unsubscribed or muted track by delivering late PCM.
            let mut next = snap.by_sid.clone();
            next.insert(sid.clone(), Arc::new(TrackPlayback::new(gain as f32)));
            self.swap_snapshot(Arc::new(TrackSnapshot::from_map(next)));
        }
    }

    pub fn push_remote_pcm(&self, sid: &TrackSid, pcm: &[i16]) {
        if !self.deafened.load(Ordering::Acquire)
            && let Some(track) = self.tracks.load().by_sid.get(sid)
        {
            track.push(pcm);
        }
    }

    pub fn remove_remote_track(&self, sid: &TrackSid) {
        let snap = self.tracks.load();
        if snap.by_sid.contains_key(sid) {
            let mut next = snap.by_sid.clone();
            next.remove(sid);
            self.swap_snapshot(Arc::new(TrackSnapshot::from_map(next)));
        }
    }

    fn swap_snapshot(&self, next: Arc<TrackSnapshot>) {
        let prev = self.tracks.swap(next);
        if let Ok(mut retired) = self.retired.lock() {
            // Drop any previously retired snapshots whose RT readers have
            // finished, keeping only snapshots still referenced elsewhere.
            retired.retain(|old| Arc::strong_count(old) > 1);
            retired.push(prev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deafen_silences_queued_and_new_pcm_without_a_room() {
        let mixer = PlaybackMixer::default();
        let sid = TrackSid::from("voice");
        mixer.set_track_gain(&sid, 1., true);
        let pcm = vec![16384; JITTER_PREFILL_SAMPLES];
        mixer.push_remote_pcm(&sid, &pcm);
        mixer.set_deafened(true);
        mixer.push_remote_pcm(&sid, &pcm);
        let mut out = vec![0.; pcm.len()];
        mixer.mix(&mut out);
        assert!(out.iter().all(|v| *v == 0.));
        mixer.set_deafened(false);
        mixer.mix(&mut out);
        assert!(out.iter().all(|v| *v == 0.));
        mixer.push_remote_pcm(&sid, &pcm);
        mixer.mix(&mut out);
        assert_eq!(out[0], 0.5);
    }

    #[test]
    fn playout_keeps_partial_blocks_across_pipewire_callbacks() {
        let track = TrackPlayback::new(1.);
        let pcm: Vec<_> = (0..JITTER_PREFILL_SAMPLES as i16).collect();
        track.push(&pcm);
        let mut output = vec![0.; pcm.len()];
        for chunk in output.chunks_mut(254) {
            track.mix(chunk);
        }
        assert!(
            output
                .iter()
                .zip(pcm)
                .all(|(a, b)| *a == f32::from(b) / 32768.)
        );
    }

    #[test]
    fn playout_discards_oldest_stereo_pairs_and_reprimes_after_starvation() {
        let track = TrackPlayback::new(1.0);
        track.push(&[1, 2]);
        let mut output = [0.; 2];
        track.mix(&mut output);
        assert_eq!(output, [0.; 2]);
        track.push(&[16384, -16384].repeat(MAX_TRACK_BUFFER_SAMPLES / 2));
        track.mix(&mut output);
        assert_eq!(output, [0.5, -0.5]);
        track.mix(&mut vec![0.; MAX_TRACK_BUFFER_SAMPLES]);
        assert!(!track.primed.load(Ordering::Relaxed));
    }

    #[test]
    fn full_ring_preserves_spsc_cursors_and_underrun_fades_smoothly() {
        let track = TrackPlayback::new(1.0);
        // Push past RING_CAP without consuming: producer must not mutate `read`.
        let block = vec![16384i16; 4096];
        for _ in 0..10 {
            track.push(&block);
        }
        assert_eq!(track.read.load(Ordering::Acquire), 0);
        assert!(track.write.load(Ordering::Acquire) <= RING_CAP);

        // Drain a smaller freshly primed track into a larger buffer to trigger
        // mid-callback underrun and verify the tail decays smoothly instead of
        // stepping straight from 0.5 to 0.0.
        let track2 = TrackPlayback::new(1.0);
        let pcm = vec![16384i16; JITTER_PREFILL_SAMPLES];
        track2.push(&pcm);
        let mut out = vec![0.0f32; JITTER_PREFILL_SAMPLES + 128];
        track2.mix(&mut out);
        assert_eq!(out[JITTER_PREFILL_SAMPLES - 1], 0.5);
        assert!(out[JITTER_PREFILL_SAMPLES] > 0.45 && out[JITTER_PREFILL_SAMPLES] < 0.5);
        assert!(out[JITTER_PREFILL_SAMPLES + 62] > 0.0 && out[JITTER_PREFILL_SAMPLES + 62] < 0.05);
        assert_eq!(out[JITTER_PREFILL_SAMPLES + 64], 0.0);
        assert!(!track2.primed.load(Ordering::Relaxed));
    }
}
