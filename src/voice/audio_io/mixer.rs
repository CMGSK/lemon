//! One bounded stereo queue per track. Only the session edits membership.
use crate::voice::{opus::SAMPLE_RATE, types::TrackSid};
use arc_swap::ArcSwap;
use crossbeam_queue::ArrayQueue;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

/// Maximum buffered stereo samples per remote track (~200 ms at 48 kHz stereo)
/// before older samples are trimmed to bound latency.
const MAX_TRACK_BUFFER_SAMPLES: usize = (SAMPLE_RATE as usize / 5) * 2;
/// Pre-buffer target (~40 ms) on a freshly started remote track before playout.
const JITTER_PREFILL_SAMPLES: usize = (SAMPLE_RATE as usize / 25) * 2;

// 1 ms of stereo PCM per queue operation, including partial PipeWire buffers.
const BLOCK: usize = 96;
struct Block {
    samples: [i16; BLOCK],
    start: usize,
    end: usize,
}
struct TrackPlayback {
    queue: ArrayQueue<Block>,
    remainder: ArrayQueue<Block>,
    primed: AtomicBool,
    gain_bits: AtomicU32,
}

impl TrackPlayback {
    fn new(gain: f32) -> Self {
        Self {
            queue: ArrayQueue::new(MAX_TRACK_BUFFER_SAMPLES / BLOCK),
            remainder: ArrayQueue::new(1),
            primed: AtomicBool::new(false),
            gain_bits: AtomicU32::new(gain.to_bits()),
        }
    }

    fn push(&self, pcm: &[i16]) {
        for samples in pcm[..pcm.len() & !1].chunks(BLOCK) {
            let mut block = Block {
                samples: [0; BLOCK],
                start: 0,
                end: samples.len(),
            };
            block.samples[..samples.len()].copy_from_slice(samples);
            self.queue.force_push(block);
        }
    }

    fn mix(&self, mut output: &mut [f32]) {
        if !self.primed.load(Ordering::Relaxed) {
            if self.queue.len() < JITTER_PREFILL_SAMPLES / BLOCK {
                return;
            }
            self.primed.store(true, Ordering::Relaxed);
        }
        let gain = f32::from_bits(self.gain_bits.load(Ordering::Relaxed)) / 32768.0;
        while !output.is_empty() {
            let Some(mut block) = self.remainder.pop().or_else(|| self.queue.pop()) else {
                self.primed.store(false, Ordering::Relaxed);
                break;
            };
            let n = output.len().min(block.end - block.start);
            for (dst, sample) in output[..n].iter_mut().zip(&block.samples[block.start..]) {
                *dst += f32::from(*sample) * gain;
            }
            block.start += n;
            if block.start < block.end {
                self.remainder.force_push(block);
            }
            output = &mut output[n..];
        }
    }
}

#[derive(Default)]
pub(in crate::voice) struct PlaybackMixer {
    deafened: AtomicBool,
    tracks: ArcSwap<HashMap<TrackSid, Arc<TrackPlayback>>>,
}
impl PlaybackMixer {
    pub(in crate::voice) fn set_deafened(&self, deafened: bool) {
        self.deafened.store(deafened, Ordering::Release);
    }
    pub(in crate::voice) fn is_deafened(&self) -> bool {
        self.deafened.load(Ordering::Acquire)
    }
    pub(super) fn mix(&self, output: &mut [f32]) {
        for track in self.tracks.load().values() {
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
        let tracks = self.tracks.load();
        if let Some(track) = tracks.get(sid) {
            track
                .gain_bits
                .store((gain as f32).to_bits(), Ordering::Relaxed);
        } else {
            // Only the connection loop changes membership. Decoders can never
            // recreate an unsubscribed or muted track by delivering late PCM.
            let mut next = HashMap::clone(&tracks);
            next.insert(sid.clone(), Arc::new(TrackPlayback::new(gain as f32)));
            self.tracks.store(Arc::new(next));
        }
    }

    pub fn push_remote_pcm(&self, sid: &TrackSid, pcm: &[i16]) {
        if !self.deafened.load(Ordering::Acquire)
            && let Some(track) = self.tracks.load().get(sid)
        {
            track.push(pcm);
        }
    }

    pub fn remove_remote_track(&self, sid: &TrackSid) {
        let tracks = self.tracks.load();
        if tracks.contains_key(sid) {
            let mut next = HashMap::clone(&tracks);
            next.remove(sid);
            self.tracks.store(Arc::new(next));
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
}
