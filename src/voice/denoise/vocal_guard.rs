//! SNR-aware vocal-burst guard for DPDFNet.
//!
//! Neural speech enhancers trained on speech-vs-noise datasets often classify
//! unvoiced or expressive vocalizations (laughs, sighs, chuckles, cheers,
//! singing) as non-speech noise and attenuate them by 40–80 dB. This guard
//! keeps a phase-aligned ring buffer of the dry STFT spectrum matching
//! DPDFNet's lookahead delay, tracks the vocal-band ambient noise floor, and
//! smoothly blends in the aligned dry spectrum whenever a loud, sustained
//! vocal-band sound is being crushed by the model — while leaving steady room
//! noise and brief keyboard clicks fully suppressed. A voiced sound is never
//! learned as the room however long it is held, and clicks that land while it
//! blends are kept out of the dry audio it lets through.

use std::collections::VecDeque;

use realfft::num_complex::Complex32;

use super::voicing::Voicing;

/// Internal lookahead delay of `dpdfnet2_48khz_hr.onnx`, measured via complex
/// cross-correlation (`real_cos` peak at lag 4 with ~0° phase offset).
pub(super) const LOOKAHEAD_HOPS: usize = 4;

/// Vocal-band bins at 48 kHz with `n_fft = 960` (`50 Hz / bin`): `150..=3500 Hz`.
const VOCAL_BIN_START: usize = 3;
const VOCAL_BIN_END: usize = 70;
/// High-frequency band (`4000..=12000 Hz`) used to distinguish broadband clicks
/// and hiss from vocal bursts.
const HIGH_BIN_START: usize = 80;
const HIGH_BIN_END: usize = 240;

/// Below `100 Hz` (bins 0..=1) we keep full suppression to strip rumble/hum.
const BLEND_LOW_CUT: usize = 2;
/// Full blend across `100..=6000 Hz`, tapering gently above `6 kHz`.
const BLEND_FULL_END: usize = 120;
const BLEND_TAPER_END: usize = 200;
const BLEND_HIGH_SCALE: f32 = 0.35;

/// Minimum ambient floor (`-60 dBFS` vocal-band power) so digital silence does
/// not make faint room rustle look high-SNR.
const NOISE_FLOOR_MIN: f32 = 1e-6;
/// Initial floor cap (`-30 dBFS`) if the call begins mid-sentence.
const NOISE_FLOOR_INIT_MAX: f32 = 1e-3;
/// Minimum vocal-band power (`-44 dBFS`) required to consider a frame a loud burst.
const MIN_BURST_POWER: f32 = 4e-5;
/// Minimum vocal-band power (`-50 dBFS`) of model-accepted speech to arm the
/// post-speech hangover.
const MIN_SPEECH_POWER: f32 = 1e-5;

/// Input vocal power must exceed the tracked noise floor by at least `+12 dB`.
const SNR_TRIGGER: f32 = 16.0;
/// Dropping below `+7.8 dB` SNR resets the consecutive onset counter.
const SNR_RESET: f32 = 6.0;
/// Hangover stops leaking dry audio if input drops below `+6 dB` SNR.
const SNR_HANGOVER_MIN: f32 = 4.0;

/// Consecutive loud vocal hops required before rescuing from silence (`50 ms`),
/// rejecting brief `10–35 ms` keyboard and mouse clicks.
const ONSET_HOPS_SILENCE: u32 = 5;
/// Faster onset (`20 ms`) right after normal speech, catching sudden vocal bursts.
const ONSET_HOPS_AFTER_SPEECH: u32 = 2;
/// How long after speech the faster onset stays armed (`350 ms`).
const SPEECH_HANGOVER_HOPS: u32 = 35;
/// Hangover (`180 ms`) bridging short breath gaps between vocal syllables.
const GUARD_HANGOVER_HOPS: u32 = 18;
/// If a loud, unmodulated sound stays constant for `2.5 s` while suppressed,
/// treat it as a newly turned-on stationary noise source (e.g. a fan) and let
/// the noise floor learn it.
const STATIONARY_HOPS: u32 = 250;
/// A voiced sound gets `10 s` before it is taken for a steady noise such as a
/// whine: long past any note a person holds.
const VOICED_STATIONARY_HOPS: u32 = 1000;
/// Smoothed voicing above which the mic is taken to be a voice.
const VOICED: f32 = 0.5;
/// How fast the tracked voicing follows each hop.
const VOICING_ALPHA: f32 = 0.1;

/// Bins per band when telling a click from a held sound: `400 Hz`, wide enough
/// that a breathy sound's power holds steady from hop to hop.
const TRANSIENT_BAND: usize = 8;
/// How far over its neighbours in time a band may rise before the excess is
/// taken for a click and kept out of the dry blend (`+3 dB`).
const TRANSIENT_HEADROOM: f32 = 2.0;

/// Maximum dry blend ratio (`0.60` ≈ `-4.4 dB` attenuation floor instead of
/// `-60..-80 dB` muting).
const MAX_DRY_BLEND: f32 = 0.60;
const BLEND_ATTACK: f32 = 0.35;
const BLEND_RELEASE: f32 = 0.12;

pub(super) struct VocalGuard {
    /// Pre-allocated ring buffer storing the last `LOOKAHEAD_HOPS` dry spectra.
    ring: Vec<Vec<Complex32>>,
    cursor: usize,
    filled: usize,
    /// Scratch copy of the delayed dry spectrum (avoids borrowing `ring` across
    /// writes or allocating per hop).
    delayed: Vec<Complex32>,
    /// `2 / (n_fft * hop)` — converts raw `realfft` bin `norm_sqr` sums into
    /// Parseval-normalized time-domain mean-square power in `[0, 1]`.
    inv_parseval: f32,
    noise_power: Option<f32>,
    env_power: f32,
    steady_hops: u32,
    voicing: Voicing,
    /// Smoothed voicing of the mic, `0` for noise to `1` for a held note.
    voiced: f32,
    /// Band powers of the hops around the delayed one, oldest first: the
    /// delayed hop sits in the middle, with `LOOKAHEAD_HOPS` either side.
    bands: VecDeque<Vec<f32>>,
    burst_hops: u32,
    speech_hangover: u32,
    guard_hangover: u32,
    blend: f32,
}

impl VocalGuard {
    pub(super) fn new(window: usize) -> Self {
        let bins = window / 2 + 1;
        let hop = window / 2;
        Self {
            ring: vec![vec![Complex32::new(0.0, 0.0); bins]; LOOKAHEAD_HOPS],
            cursor: 0,
            filled: 0,
            delayed: vec![Complex32::new(0.0, 0.0); bins],
            inv_parseval: 2.0 / (window as f32 * hop as f32),
            noise_power: None,
            env_power: 0.0,
            steady_hops: 0,
            voicing: Voicing::new(),
            voiced: 0.0,
            bands: VecDeque::with_capacity(2 * LOOKAHEAD_HOPS + 1),
            burst_hops: 0,
            speech_hangover: 0,
            guard_hangover: 0,
            blend: 0.0,
        }
    }

    /// Captures the current dry spectrum into the delay ring and loads the
    /// spectrum from `LOOKAHEAD_HOPS` hops ago into `self.delayed`.
    pub(super) fn push_dry(&mut self, dry: &[Complex32]) {
        if self.filled >= LOOKAHEAD_HOPS {
            self.delayed.copy_from_slice(&self.ring[self.cursor]);
        } else {
            self.delayed.fill(Complex32::new(0.0, 0.0));
            self.filled += 1;
        }
        self.ring[self.cursor].copy_from_slice(dry);
        self.cursor = (self.cursor + 1) % LOOKAHEAD_HOPS;

        let mut powers = if self.bands.len() > 2 * LOOKAHEAD_HOPS {
            self.bands.pop_front().unwrap_or_default()
        } else {
            Vec::new()
        };
        powers.clear();
        powers.extend(
            dry.chunks(TRANSIENT_BAND)
                .map(|band| band.iter().map(|c| c.norm_sqr()).sum::<f32>()),
        );
        self.bands.push_back(powers);
    }

    /// Listens to one hop of the mic for a pitch, which tells a held note from
    /// a fan that has been as steady for as long.
    pub(super) fn hear(&mut self, hop: &[f32]) {
        self.voiced += (self.voicing.hear(hop) - self.voiced) * VOICING_ALPHA;
    }

    /// Resets transient burst/blend state when the denoiser enters digital
    /// silence bypass or switches to Strong mode, preserving the learned
    /// ambient noise floor.
    pub(super) fn reset_transient(&mut self) {
        self.burst_hops = 0;
        self.steady_hops = 0;
        self.speech_hangover = 0;
        self.guard_hangover = 0;
        self.blend = 0.0;
        self.env_power = 0.0;
        self.voiced = 0.0;
    }

    /// Compares the model's enhanced spectrum (`wet`) against the phase-aligned
    /// dry spectrum (`self.delayed`) and blends dry energy back in when a loud,
    /// sustained vocal-band burst is being muted.
    pub(super) fn apply(&mut self, wet: &mut [Complex32]) {
        if self.filled < LOOKAHEAD_HOPS {
            return;
        }
        let dry = &self.delayed;
        let dry_power = band_power(dry, VOCAL_BIN_START, VOCAL_BIN_END) * self.inv_parseval;
        let wet_power = band_power(wet, VOCAL_BIN_START, VOCAL_BIN_END) * self.inv_parseval;
        let high_power = band_power(dry, HIGH_BIN_START, HIGH_BIN_END) * self.inv_parseval;

        if dry_power < NOISE_FLOOR_MIN {
            self.burst_hops = 0;
            self.steady_hops = self.steady_hops.saturating_sub(2);
            self.speech_hangover = self.speech_hangover.saturating_sub(1);
            self.guard_hangover = self.guard_hangover.saturating_sub(1);
            self.blend *= 1.0 - BLEND_RELEASE;
            return;
        }

        // Track short-term envelope to distinguish stationary fans from
        // modulated vocal bursts.
        if self.env_power <= 0.0 {
            self.env_power = dry_power;
        } else {
            self.env_power += (dry_power - self.env_power) * 0.15;
        }

        let noise = match self.noise_power {
            Some(n) => n,
            None => {
                let init = dry_power.clamp(NOISE_FLOOR_MIN, NOISE_FLOOR_INIT_MAX);
                self.noise_power = Some(init);
                init
            }
        };

        let retention = (wet_power / dry_power).clamp(0.0, 1.0);
        let voiced = self.voiced > VOICED;
        let stationary_after = if voiced {
            VOICED_STATIONARY_HOPS
        } else {
            STATIONARY_HOPS
        };

        // Model passed clean vocal speech -> arm the fast post-speech onset.
        if wet_power > MIN_SPEECH_POWER && retention > 0.35 {
            self.speech_hangover = SPEECH_HANGOVER_HOPS;
        } else {
            self.speech_hangover = self.speech_hangover.saturating_sub(1);
        }

        // Detect sustained, unmodulated loud noise (e.g. a newly turned-on fan).
        let is_steady = dry_power > noise * 3.0
            && retention < 0.20
            && dry_power >= self.env_power * 0.60
            && dry_power <= self.env_power * 1.60;
        if is_steady {
            self.steady_hops = self.steady_hops.saturating_add(1);
        } else {
            self.steady_hops = self.steady_hops.saturating_sub(2);
        }

        // Update background noise floor asymmetrically.
        let next_noise = if dry_power < noise {
            noise + (dry_power - noise) * 0.05
        } else if dry_power < noise * 3.0 {
            noise + (dry_power - noise) * 0.005
        } else if self.steady_hops >= stationary_after {
            noise + (dry_power - noise) * 0.02
        } else if voiced {
            // A loud voiced sound is a person, not the room: creeping toward it
            // would make a long held note look like the floor.
            noise
        } else {
            noise + (dry_power - noise) * 0.0005
        }
        .max(NOISE_FLOOR_MIN);
        self.noise_power = Some(next_noise);

        let loud_enough = dry_power > MIN_BURST_POWER;
        let high_snr = dry_power > noise * SNR_TRIGGER;
        let vocal_dominated = dry_power > high_power * 0.4;
        let heavily_suppressed = retention < 0.25;

        if loud_enough && high_snr && vocal_dominated {
            self.burst_hops = self.burst_hops.saturating_add(1);
        } else if dry_power < noise * SNR_RESET {
            self.burst_hops = 0;
        }

        let required_onset = if self.speech_hangover > 0 {
            ONSET_HOPS_AFTER_SPEECH
        } else {
            ONSET_HOPS_SILENCE
        };
        if self.burst_hops >= required_onset
            && heavily_suppressed
            && self.steady_hops < stationary_after
        {
            self.guard_hangover = GUARD_HANGOVER_HOPS;
        } else {
            self.guard_hangover = self.guard_hangover.saturating_sub(1);
        }

        let target = if self.guard_hangover > 0 && dry_power > noise * SNR_HANGOVER_MIN {
            MAX_DRY_BLEND * (1.0 - retention.sqrt())
        } else {
            0.0
        };
        let alpha = if target > self.blend {
            BLEND_ATTACK
        } else {
            BLEND_RELEASE
        };
        self.blend += (target - self.blend) * alpha;

        if self.blend < 1e-4 {
            return;
        }
        let blend = self.blend;
        for (band, (wet, dry)) in wet
            .chunks_mut(TRANSIENT_BAND)
            .zip(dry.chunks(TRANSIENT_BAND))
            .enumerate()
        {
            let held = self.held_share(band);
            for (offset, (w, d)) in wet.iter_mut().zip(dry).enumerate() {
                let weight = bin_weight(band * TRANSIENT_BAND + offset, blend);
                if weight > 0.0 {
                    let keep = 1.0 - weight;
                    let dry_weight = weight * held;
                    *w = Complex32::new(
                        w.re * keep + d.re * dry_weight,
                        w.im * keep + d.im * dry_weight,
                    );
                }
            }
        }
    }

    /// The share of the delayed hop's amplitude in `band` that is held sound
    /// rather than a click. A held sound was there before the hop or is still
    /// there after it; a click rises out of the hops on both sides and is gone
    /// within the lookahead, so only what the quieter side carries is kept.
    fn held_share(&self, band: usize) -> f32 {
        let power = |hop: &Vec<f32>| hop.get(band).copied();
        let Some(delayed) = self.bands.len().checked_sub(LOOKAHEAD_HOPS + 1) else {
            return 1.0;
        };
        let Some(now) = self.bands.get(delayed).and_then(power) else {
            return 1.0;
        };
        let before = self
            .bands
            .range(..=delayed)
            .filter_map(power)
            .fold(f32::INFINITY, f32::min);
        let after = self
            .bands
            .range(delayed..)
            .filter_map(power)
            .fold(f32::INFINITY, f32::min);
        let allowed = before.max(after) * TRANSIENT_HEADROOM;
        if now <= allowed {
            1.0
        } else {
            (allowed / now).sqrt()
        }
    }

    #[cfg(test)]
    pub(super) fn blend(&self) -> f32 {
        self.blend
    }
}

fn band_power(spectrum: &[Complex32], start: usize, end: usize) -> f32 {
    let start = start.min(spectrum.len());
    let end = (end + 1).min(spectrum.len());
    spectrum[start..end].iter().map(|c| c.norm_sqr()).sum()
}

fn bin_weight(bin: usize, blend: f32) -> f32 {
    if bin < BLEND_LOW_CUT {
        0.0
    } else if bin <= BLEND_FULL_END {
        blend
    } else if bin < BLEND_TAPER_END {
        let t = (bin - BLEND_FULL_END) as f32 / (BLEND_TAPER_END - BLEND_FULL_END) as f32;
        blend * (1.0 - t * (1.0 - BLEND_HIGH_SCALE))
    } else {
        blend * BLEND_HIGH_SCALE
    }
}

#[cfg(test)]
mod tests {
    use super::super::voicing::tests::{noise, voice};
    use super::*;

    const WINDOW: usize = 960;
    const HOP: usize = WINDOW / 2;
    const BINS: usize = WINDOW / 2 + 1;

    /// Builds a spectrum whose vocal-band Parseval power equals `vocal_power`
    /// and whose high-band power equals `high_power`.
    fn make_spec(vocal_power: f32, high_power: f32) -> Vec<Complex32> {
        let parseval = WINDOW as f32 * (WINDOW / 2) as f32 / 2.0;
        let vocal_bins = (VOCAL_BIN_END - VOCAL_BIN_START + 1) as f32;
        let high_bins = (HIGH_BIN_END - HIGH_BIN_START + 1) as f32;
        let v_amp = (vocal_power * parseval / vocal_bins).sqrt();
        let h_amp = (high_power * parseval / high_bins).sqrt();
        let mut spec = vec![Complex32::new(0.0, 0.0); BINS];
        for c in &mut spec[VOCAL_BIN_START..=VOCAL_BIN_END] {
            *c = Complex32::new(v_amp, 0.0);
        }
        for c in &mut spec[HIGH_BIN_START..=HIGH_BIN_END] {
            *c = Complex32::new(h_amp, 0.0);
        }
        spec
    }

    fn step(guard: &mut VocalGuard, dry: &[Complex32], wet_scale: f32) -> Vec<Complex32> {
        guard.push_dry(dry);
        // Simulate model outputting `wet_scale * delayed_dry`.
        let mut wet: Vec<Complex32> = guard
            .delayed
            .iter()
            .map(|c| Complex32::new(c.re * wet_scale, c.im * wet_scale))
            .collect();
        guard.apply(&mut wet);
        wet
    }

    /// A sung vowel: a 200 Hz voice, its harmonics every fourth bin and
    /// fading, scaled to `vocal_power` across the vocal band.
    fn vowel(vocal_power: f32) -> Vec<Complex32> {
        let mut spec = vec![Complex32::new(0.0, 0.0); BINS];
        for (k, bin) in (4..=VOCAL_BIN_END).step_by(4).enumerate() {
            spec[bin] = Complex32::new(1.0 / (k as f32 + 1.0), 0.0);
        }
        let scale = (vocal_power
            / (band_power(&spec, VOCAL_BIN_START, VOCAL_BIN_END) * 2.0
                / (WINDOW as f32 * (WINDOW / 2) as f32)))
            .sqrt();
        spec.iter().map(|c| c * scale).collect()
    }

    /// How much of a sung vowel the model crushes comes through over `hops`,
    /// as a share of it, the mic hearing a 200 Hz voice meanwhile.
    fn kept(guard: &mut VocalGuard, power: f32, hops: usize) -> f32 {
        let dry = vowel(power);
        let (mut sent, mut out) = (0.0, 0.0);
        for hop in 0..hops {
            guard.hear(&voice(200., hop * HOP, HOP));
            let wet = step(guard, &dry, 0.02);
            sent += band_power(&dry, VOCAL_BIN_START, VOCAL_BIN_END);
            out += band_power(&wet, VOCAL_BIN_START, VOCAL_BIN_END);
        }
        out / sent
    }

    #[test]
    fn a_long_held_note_stays_through_a_dip_and_rise() {
        let mut guard = VocalGuard::new(WINDOW);
        let room = make_spec(1e-5, 2e-6);
        for _ in 0..50 {
            step(&mut guard, &room, 0.0);
        }
        let loud = kept(&mut guard, 1e-2, 300);
        let dip = kept(&mut guard, 2e-3, 40);
        let again = kept(&mut guard, 1e-2, 150);
        assert!(
            loud > 0.1 && dip > 0.1 && again > 0.1,
            "held note muted: {loud} {dip} {again}"
        );
    }

    #[test]
    fn a_note_held_past_the_fan_timeout_is_still_a_voice() {
        let mut guard = VocalGuard::new(WINDOW);
        let room = make_spec(1e-5, 2e-6);
        for _ in 0..50 {
            step(&mut guard, &room, 0.0);
        }
        kept(&mut guard, 1e-2, 300);
        let late = kept(&mut guard, 1e-2, 100);
        assert!(late > 0.1, "note muted after 3 s: {late}");
    }

    #[test]
    fn typing_over_a_held_note_stays_out_of_it() {
        let mut guard = VocalGuard::new(WINDOW);
        let room = make_spec(1e-5, 2e-6);
        for _ in 0..50 {
            step(&mut guard, &room, 0.0);
        }
        kept(&mut guard, 1e-2, 100);
        let note = vowel(1e-2);
        let click = make_spec(2e-2, 2e-2);
        let typed: Vec<Complex32> = note.iter().zip(&click).map(|(n, c)| n + c).collect();
        let (mut clicks_in, mut clicks_out, mut note_in, mut note_out) = (0.0, 0.0, 0.0, 0.0);
        for hop in 0..300 {
            guard.hear(&voice(200., hop * HOP, HOP));
            let dry = if hop % 12 < 2 { &typed } else { &note };
            let wet = step(&mut guard, dry, 0.02);
            clicks_in += band_power(dry, HIGH_BIN_START, HIGH_BIN_END);
            clicks_out += band_power(&wet, HIGH_BIN_START, HIGH_BIN_END);
            note_in += band_power(&note, VOCAL_BIN_START, VOCAL_BIN_END);
            note_out += band_power(&wet, VOCAL_BIN_START, VOCAL_BIN_END);
        }
        let leaked = clicks_out / clicks_in;
        let sung = note_out / note_in;
        assert!(leaked < 0.005, "typing leaked through: {leaked}");
        assert!(sung > 0.1, "the note went with it: {sung}");
    }

    #[test]
    fn steady_room_noise_stays_fully_suppressed() {
        let mut guard = VocalGuard::new(WINDOW);
        let noise = make_spec(1e-4, 2e-5); // -40 dBFS room noise
        for _ in 0..80 {
            let out = step(&mut guard, &noise, 0.0);
            let out_p = band_power(&out, VOCAL_BIN_START, VOCAL_BIN_END) * guard.inv_parseval;
            assert!(out_p < 1e-9, "room noise leaked: {out_p}");
        }
        assert!(guard.blend() < 1e-4);
    }

    #[test]
    fn brief_keyboard_click_is_not_rescued() {
        let mut guard = VocalGuard::new(WINDOW);
        let noise = make_spec(1e-4, 2e-5);
        for _ in 0..30 {
            step(&mut guard, &noise, 0.0);
        }
        // 30 ms (3 hops) loud click, then back to room noise.
        let click = make_spec(2e-2, 2e-2);
        for _ in 0..3 {
            step(&mut guard, &click, 0.0);
        }
        for _ in 0..10 {
            step(&mut guard, &noise, 0.0);
        }
        assert!(
            guard.blend() < 1e-3,
            "keyboard click triggered guard: {}",
            guard.blend()
        );
    }

    #[test]
    fn sustained_suppressed_vocal_burst_is_rescued() {
        let mut guard = VocalGuard::new(WINDOW);
        let noise = make_spec(1e-4, 2e-5);
        for _ in 0..30 {
            step(&mut guard, &noise, 0.0);
        }
        // 300 ms modulated vocal burst completely crushed by the model (`wet_scale = 0.0`).
        let mut rescued_energy = 0.0f32;
        for i in 0..30 {
            let env = if i % 8 < 5 { 2e-2 } else { 3e-3 };
            let burst = make_spec(env, env * 0.2);
            let out = step(&mut guard, &burst, 0.0);
            if i >= 10 {
                rescued_energy +=
                    band_power(&out, VOCAL_BIN_START, VOCAL_BIN_END) * guard.inv_parseval;
            }
        }
        assert!(
            guard.blend() > 0.4,
            "expected strong rescue blend during vocal burst, got {}",
            guard.blend()
        );
        assert!(
            rescued_energy > 0.05,
            "vocal burst remained muted: energy={rescued_energy}"
        );
    }

    #[test]
    fn normal_speech_keeps_zero_dry_bleed() {
        let mut guard = VocalGuard::new(WINDOW);
        let noise = make_spec(1e-4, 2e-5);
        for _ in 0..30 {
            step(&mut guard, &noise, 0.0);
        }
        // Speech that the model already passes cleanly (`wet_scale = 0.95`).
        let speech = make_spec(2e-2, 2e-3);
        for _ in 0..30 {
            step(&mut guard, &speech, 0.95);
        }
        assert!(
            guard.blend() < 1e-3,
            "normal speech shouldn't blend dry audio: {}",
            guard.blend()
        );
    }

    #[test]
    fn newly_turned_on_stationary_fan_is_eventually_suppressed() {
        let mut guard = VocalGuard::new(WINDOW);
        let quiet = make_spec(1e-4, 2e-5);
        for _ in 0..30 {
            step(&mut guard, &quiet, 0.0);
        }
        // Sudden loud constant fan (+20 dB) running for 4 seconds.
        let fan = make_spec(1e-2, 3e-3);
        let mut whoosh = noise(3);
        for _ in 0..400 {
            guard.hear(&(0..HOP).map(|_| whoosh() * 0.1).collect::<Vec<_>>());
            step(&mut guard, &fan, 0.0);
        }
        assert!(
            guard.blend() < 0.02,
            "stationary fan stayed un-suppressed: blend={}",
            guard.blend()
        );
    }
}
