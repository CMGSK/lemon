//! Direct `libopus` encoder & decoder operating on 48 kHz PCM.
//!
//! Loads `libopus.so.0` dynamically via `dlopen` (shipped alongside GStreamer's
//! base plugins and FFmpeg on Linux) to avoid spawning a full GStreamer
//! pipeline and OS streaming thread per encoder and per remote call participant.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, anyhow};

pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms Opus frame = 960 samples per channel at 48 kHz.
pub const FRAME_SAMPLES: usize = 960;
/// Maximum Opus frame duration is 120 ms (5760 samples/ch at 48 kHz).
const MAX_DECODE_SAMPLES_PER_CH: usize = 5_760;
/// RFC 6716 recommended max packet buffer for 20 ms stereo.
const MAX_PACKET_BYTES: usize = 4_000;

const OPUS_OK: c_int = 0;
const OPUS_INVALID_PACKET: c_int = -4;
const OPUS_APPLICATION_VOIP: c_int = 2048;
/// Drop duplicate or slightly out-of-order packets within 2 s while still
/// accepting full RTP clock resets or wraparounds.
const ROLLBACK_WINDOW_NS: u64 = 2_000_000_000;
/// Cap consecutive PLC/FEC recovery frames so a silence/DTX pause never
/// synthesizes artificial audio when the speaker resumes.
const MAX_PLC_FRAMES: usize = 3;
const OPUS_APPLICATION_AUDIO: c_int = 2049;
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
const OPUS_SET_PACKET_LOSS_PERC_REQUEST: c_int = 4014;

type OpusEncoderCreateFn = unsafe extern "C" fn(c_int, c_int, c_int, *mut c_int) -> *mut c_void;
type OpusEncoderDestroyFn = unsafe extern "C" fn(*mut c_void);
type OpusEncoderCtlFn = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
type OpusEncodeFn = unsafe extern "C" fn(*mut c_void, *const i16, c_int, *mut u8, c_int) -> c_int;
type OpusEncodeFloatFn =
    unsafe extern "C" fn(*mut c_void, *const f32, c_int, *mut u8, c_int) -> c_int;
type OpusDecoderCreateFn = unsafe extern "C" fn(c_int, c_int, *mut c_int) -> *mut c_void;
type OpusDecoderDestroyFn = unsafe extern "C" fn(*mut c_void);
type OpusDecodeFn =
    unsafe extern "C" fn(*mut c_void, *const u8, c_int, *mut i16, c_int, c_int) -> c_int;
type OpusStrerrorFn = unsafe extern "C" fn(c_int) -> *const c_char;

struct LibOpus {
    encoder_create: OpusEncoderCreateFn,
    encoder_destroy: OpusEncoderDestroyFn,
    encoder_ctl: OpusEncoderCtlFn,
    encode: OpusEncodeFn,
    #[allow(dead_code)]
    encode_float: OpusEncodeFloatFn,
    decoder_create: OpusDecoderCreateFn,
    decoder_destroy: OpusDecoderDestroyFn,
    decode: OpusDecodeFn,
    strerror: OpusStrerrorFn,
}

// Function pointers loaded from a process-lifetime `dlopen` handle are safe to
// share across threads.
unsafe impl Send for LibOpus {}
unsafe impl Sync for LibOpus {}

impl LibOpus {
    fn get() -> Result<&'static Self> {
        static LIB: OnceLock<std::result::Result<LibOpus, String>> = OnceLock::new();
        LIB.get_or_init(Self::load)
            .as_ref()
            .map_err(|err| anyhow!("{err}"))
    }

    fn load() -> std::result::Result<Self, String> {
        let mut handle = ptr::null_mut();
        for name in [c"libopus.so.0", c"libopus.so"] {
            // SAFETY: null-terminated static C string; handle kept open for process lifetime.
            let h = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return Err("failed to load libopus.so.0 via dlopen".into());
        }

        unsafe fn sym<T>(handle: *mut c_void, name: &CStr) -> std::result::Result<T, String> {
            // SAFETY: valid dlopen handle and null-terminated symbol name.
            let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
            if ptr.is_null() {
                return Err(format!("missing libopus symbol {}", name.to_string_lossy()));
            }
            // SAFETY: caller ensures `T` matches the C ABI signature in `opus.h`.
            Ok(unsafe { std::mem::transmute_copy(&ptr) })
        }

        // SAFETY: symbol signatures match `opus.h` (stable since libopus 1.0).
        unsafe {
            Ok(Self {
                encoder_create: sym(handle, c"opus_encoder_create")?,
                encoder_destroy: sym(handle, c"opus_encoder_destroy")?,
                encoder_ctl: sym(handle, c"opus_encoder_ctl")?,
                encode: sym(handle, c"opus_encode")?,
                encode_float: sym(handle, c"opus_encode_float")?,
                decoder_create: sym(handle, c"opus_decoder_create")?,
                decoder_destroy: sym(handle, c"opus_decoder_destroy")?,
                decode: sym(handle, c"opus_decode")?,
                strerror: sym(handle, c"opus_strerror")?,
            })
        }
    }

    fn error_string(&self, code: c_int) -> String {
        // SAFETY: `opus_strerror` always returns a static null-terminated string.
        let ptr = unsafe { (self.strerror)(code) };
        if ptr.is_null() {
            format!("opus error {code}")
        } else {
            // SAFETY: `ptr` is non-null static C string from libopus.
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
    }
}

struct RawEncoder {
    lib: &'static LibOpus,
    ptr: *mut c_void,
    out: [u8; MAX_PACKET_BYTES],
}

// SAFETY: `OpusEncoder` state is owned exclusively behind `Mutex<RawEncoder>`.
unsafe impl Send for RawEncoder {}

impl Drop for RawEncoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was created by `opus_encoder_create` and is destroyed once.
            unsafe { (self.lib.encoder_destroy)(self.ptr) };
        }
    }
}

pub struct OpusEncoder {
    raw: Mutex<RawEncoder>,
    channels: u32,
    sample_cursor: AtomicU64,
}

impl OpusEncoder {
    pub fn new(channels: u32, bitrate_bps: u64, voice: bool) -> Result<Self> {
        let lib = LibOpus::get()?;
        let application = if voice {
            OPUS_APPLICATION_VOIP
        } else {
            OPUS_APPLICATION_AUDIO
        };
        let mut err: c_int = 0;
        // SAFETY: valid sample rate (48000), channels (1 or 2), and application constant.
        let ptr = unsafe {
            (lib.encoder_create)(
                SAMPLE_RATE as c_int,
                channels as c_int,
                application,
                &mut err,
            )
        };
        if ptr.is_null() || err != OPUS_OK {
            return Err(anyhow!(
                "opus_encoder_create failed: {}",
                lib.error_string(err)
            ));
        }

        let raw = RawEncoder {
            lib,
            ptr,
            out: [0u8; MAX_PACKET_BYTES],
        };
        let bitrate = bitrate_bps.clamp(6_000, 510_000) as c_int;
        // SAFETY: `raw.ptr` is a valid encoder; ctl requests take a single `c_int` argument.
        unsafe {
            let _ = (lib.encoder_ctl)(raw.ptr, OPUS_SET_BITRATE_REQUEST, bitrate);
            let _ = (lib.encoder_ctl)(raw.ptr, OPUS_SET_INBAND_FEC_REQUEST, 1 as c_int);
            let _ = (lib.encoder_ctl)(raw.ptr, OPUS_SET_PACKET_LOSS_PERC_REQUEST, 5 as c_int);
        }

        Ok(Self {
            raw: Mutex::new(raw),
            channels,
            sample_cursor: AtomicU64::new(0),
        })
    }

    pub fn set_bitrate(&self, bitrate_bps: u64) {
        let bitrate = bitrate_bps.clamp(6_000, 510_000) as c_int;
        let raw = self.raw.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: `raw.ptr` is a valid encoder; `OPUS_SET_BITRATE_REQUEST` takes `c_int`.
        unsafe {
            let _ = (raw.lib.encoder_ctl)(raw.ptr, OPUS_SET_BITRATE_REQUEST, bitrate);
        }
    }

    /// Encodes one 20 ms frame (`FRAME_SAMPLES * channels` i16 samples) into an Opus packet.
    /// Returns `(opus_packet, rtp_timestamp_samples)`.
    pub fn encode_20ms(&self, pcm: &[i16]) -> Result<(Arc<[u8]>, u64)> {
        let samples_per_ch = pcm.len() / self.channels as usize;
        let ts_samples = self
            .sample_cursor
            .fetch_add(samples_per_ch as u64, Ordering::Relaxed);
        let mut raw = self.raw.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: `pcm` holds `samples_per_ch * channels` i16 samples; `out` is `MAX_PACKET_BYTES`.
        let n = unsafe {
            (raw.lib.encode)(
                raw.ptr,
                pcm.as_ptr(),
                samples_per_ch as c_int,
                raw.out.as_mut_ptr(),
                MAX_PACKET_BYTES as c_int,
            )
        };
        if n < 0 {
            return Err(anyhow!("opus_encode failed: {}", raw.lib.error_string(n)));
        }
        Ok((Arc::from(&raw.out[..n as usize]), ts_samples))
    }

    /// Encodes one 20 ms frame (`FRAME_SAMPLES * channels` normalized `f32` samples).
    #[allow(dead_code)]
    pub fn encode_20ms_float(&self, pcm: &[f32]) -> Result<(Arc<[u8]>, u64)> {
        let samples_per_ch = pcm.len() / self.channels as usize;
        let ts_samples = self
            .sample_cursor
            .fetch_add(samples_per_ch as u64, Ordering::Relaxed);
        let mut raw = self.raw.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: `pcm` holds `samples_per_ch * channels` f32 samples; `out` is `MAX_PACKET_BYTES`.
        let n = unsafe {
            (raw.lib.encode_float)(
                raw.ptr,
                pcm.as_ptr(),
                samples_per_ch as c_int,
                raw.out.as_mut_ptr(),
                MAX_PACKET_BYTES as c_int,
            )
        };
        if n < 0 {
            return Err(anyhow!(
                "opus_encode_float failed: {}",
                raw.lib.error_string(n)
            ));
        }
        Ok((Arc::from(&raw.out[..n as usize]), ts_samples))
    }
}

type PcmCallback = Box<dyn FnMut(&[i16]) + Send>;

struct RawDecoder {
    lib: &'static LibOpus,
    ptr: *mut c_void,
    pcm: Vec<i16>,
    last_pts_ns: Option<u64>,
    last_frame_samples: usize,
    output: PcmCallback,
}

// SAFETY: `OpusDecoder` state is owned exclusively behind `Mutex<RawDecoder>`.
unsafe impl Send for RawDecoder {}

impl Drop for RawDecoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was created by `opus_decoder_create` and is destroyed once.
            unsafe { (self.lib.decoder_destroy)(self.ptr) };
        }
    }
}

/// Decodes arbitrary Opus packets (mono or stereo) into 48 kHz interleaved stereo S16LE PCM.
pub struct OpusDecoder {
    raw: Mutex<RawDecoder>,
}

impl OpusDecoder {
    pub fn new(output: impl FnMut(&[i16]) + Send + 'static) -> Result<Self> {
        let lib = LibOpus::get()?;
        let mut err: c_int = 0;
        // SAFETY: valid sample rate (48000) and channel count (2).
        let ptr = unsafe { (lib.decoder_create)(SAMPLE_RATE as c_int, 2, &mut err) };
        if ptr.is_null() || err != OPUS_OK {
            return Err(anyhow!(
                "opus_decoder_create failed: {}",
                lib.error_string(err)
            ));
        }
        Ok(Self {
            raw: Mutex::new(RawDecoder {
                lib,
                ptr,
                pcm: vec![0i16; MAX_DECODE_SAMPLES_PER_CH * 2],
                last_pts_ns: None,
                last_frame_samples: FRAME_SAMPLES,
                output: Box::new(output),
            }),
        })
    }

    #[allow(dead_code)]
    pub fn failed(&self) -> bool {
        false
    }

    pub fn push(&self, packet: Arc<[u8]>, pts_ns: u64) -> Result<()> {
        let mut raw = self.raw.lock().unwrap_or_else(|e| e.into_inner());
        let lib = raw.lib;
        let ptr = raw.ptr;

        if let Some(prev_pts) = raw.last_pts_ns {
            if pts_ns <= prev_pts && prev_pts - pts_ns < ROLLBACK_WINDOW_NS {
                // Ignore duplicate or out-of-order late packets instead of
                // splicing repeated audio into the playback buffer.
                return Ok(());
            }
            if pts_ns > prev_pts {
                let delta = pts_ns - prev_pts;
                let frame_samples = raw.last_frame_samples;
                let frame_ns = (frame_samples as u64 * 1_000_000_000) / u64::from(SAMPLE_RATE);
                if let Some(step) = (delta + frame_ns / 2).checked_div(frame_ns)
                    && (2..=(MAX_PLC_FRAMES as u64 + 1)).contains(&step)
                {
                    let missing = (step - 1) as usize;
                    // Conceal earlier lost packets with PLC before recovering
                    // the immediately preceding packet via in-band FEC.
                    for _ in 0..missing.saturating_sub(1) {
                        // SAFETY: `raw.pcm` holds at least `frame_samples * 2` i16s;
                        // `NULL`/0 asks libopus to run packet-loss concealment.
                        let plc_samples = unsafe {
                            (lib.decode)(
                                ptr,
                                ptr::null(),
                                0,
                                raw.pcm.as_mut_ptr(),
                                frame_samples as c_int,
                                0,
                            )
                        };
                        if plc_samples > 0 {
                            let count = plc_samples as usize * 2;
                            let RawDecoder { pcm, output, .. } = &mut *raw;
                            output(&pcm[..count]);
                        }
                    }
                    // SAFETY: `raw.pcm` holds at least `frame_samples * 2` i16s.
                    // `decode_fec = 1` recovers LBRR if present, else runs PLC.
                    let fec_samples = unsafe {
                        (lib.decode)(
                            ptr,
                            packet.as_ptr(),
                            packet.len() as c_int,
                            raw.pcm.as_mut_ptr(),
                            frame_samples as c_int,
                            1,
                        )
                    };
                    if fec_samples > 0 {
                        let count = fec_samples as usize * 2;
                        let RawDecoder { pcm, output, .. } = &mut *raw;
                        output(&pcm[..count]);
                    }
                }
            }
        }
        raw.last_pts_ns = Some(pts_ns);

        // SAFETY: `raw.pcm` holds `MAX_DECODE_SAMPLES_PER_CH * 2` stereo samples.
        let decoded = unsafe {
            (lib.decode)(
                ptr,
                packet.as_ptr(),
                packet.len() as c_int,
                raw.pcm.as_mut_ptr(),
                MAX_DECODE_SAMPLES_PER_CH as c_int,
                0,
            )
        };
        if decoded == OPUS_INVALID_PACKET {
            // Conceal one corrupt packet with PLC instead of tearing down the
            // remote audio decoder for a full retry interval.
            let frame_samples = raw.last_frame_samples;
            // SAFETY: `raw.pcm` holds at least `frame_samples * 2` i16s.
            let plc_samples = unsafe {
                (lib.decode)(
                    ptr,
                    ptr::null(),
                    0,
                    raw.pcm.as_mut_ptr(),
                    frame_samples as c_int,
                    0,
                )
            };
            if plc_samples > 0 {
                let count = plc_samples as usize * 2;
                let RawDecoder { pcm, output, .. } = &mut *raw;
                output(&pcm[..count]);
            }
            return Ok(());
        }
        if decoded < 0 {
            return Err(anyhow!("opus_decode failed: {}", lib.error_string(decoded)));
        }
        if decoded > 0 {
            raw.last_frame_samples = (decoded as usize).clamp(120, MAX_DECODE_SAMPLES_PER_CH);
            let count = decoded as usize * 2;
            let RawDecoder { pcm, output, .. } = &mut *raw;
            output(&pcm[..count]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_decodes_twenty_ms_of_stereo_audio() {
        let (tx, rx) = std::sync::mpsc::channel();
        let decoder = OpusDecoder::new(move |pcm| {
            let _ = tx.send(pcm.len());
        })
        .unwrap();
        for i in 0..4 {
            decoder
                .push(Arc::from([0xf8, 0xff, 0xfe]), i * 20_000_000)
                .unwrap();
        }
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
            FRAME_SAMPLES * 2
        );
    }

    #[test]
    fn encoder_and_decoder_roundtrip_mono_and_stereo() {
        for (channels, voice) in [(1u32, true), (2u32, false)] {
            let encoder = OpusEncoder::new(channels, 64_000, voice).unwrap();
            let decoded = Arc::new(Mutex::new(Vec::new()));
            let decoded_out = decoded.clone();
            let decoder = OpusDecoder::new(move |pcm| {
                decoded_out.lock().unwrap().push(pcm.len());
            })
            .unwrap();
            let pcm: Vec<i16> = (0..FRAME_SAMPLES * channels as usize)
                .map(|i| ((i as f32 * 0.05).sin() * 12_000.0) as i16)
                .collect();
            for i in 0..5u64 {
                let (pkt, ts) = encoder.encode_20ms(&pcm).unwrap();
                assert_eq!(ts, i * FRAME_SAMPLES as u64);
                assert!(!pkt.is_empty());
                decoder.push(pkt, i * 20_000_000).unwrap();
            }
            let lengths = decoded.lock().unwrap();
            assert_eq!(lengths.len(), 5);
            assert!(lengths.iter().all(|&n| n == FRAME_SAMPLES * 2));
        }
    }

    #[test]
    fn decoder_conceals_multi_packet_gaps_and_ignores_duplicates() {
        let encoder = OpusEncoder::new(1, 64_000, true).unwrap();
        let pcm: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| ((i as f32 * 0.05).sin() * 12_000.0) as i16)
            .collect();
        let (pkt, _) = encoder.encode_20ms(&pcm).unwrap();

        let emitted = Arc::new(Mutex::new(Vec::new()));
        let emitted_cb = emitted.clone();
        let decoder = OpusDecoder::new(move |samples| {
            emitted_cb.lock().unwrap().push(samples.len());
        })
        .unwrap();

        // Normal packet at t=0.
        decoder.push(pkt.clone(), 0).unwrap();
        assert_eq!(emitted.lock().unwrap().len(), 1);

        // Duplicate PTS at t=0 is ignored.
        decoder.push(pkt.clone(), 0).unwrap();
        assert_eq!(emitted.lock().unwrap().len(), 1);

        // 60 ms jump (2 lost packets) -> 1 PLC + 1 FEC + 1 current = +3 frames.
        decoder.push(pkt.clone(), 60_000_000).unwrap();
        assert_eq!(emitted.lock().unwrap().len(), 4);

        // Out-of-order late packet (t=40ms < 60ms) is ignored.
        decoder.push(pkt.clone(), 40_000_000).unwrap();
        assert_eq!(emitted.lock().unwrap().len(), 4);

        // Long pause (500 ms DTX/mute resume) -> no PLC, just +1 frame.
        decoder.push(pkt, 560_000_000).unwrap();
        assert_eq!(emitted.lock().unwrap().len(), 5);
    }
}

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::Instant;

    use serde_json::json;

    use super::*;

    fn process_cpu_ms() -> f64 {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe {
            libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts);
        }
        ts.tv_sec as f64 * 1e3 + ts.tv_nsec as f64 / 1e6
    }

    fn thread_count() -> usize {
        std::fs::read_dir("/proc/self/task")
            .map(|d| d.count())
            .unwrap_or(0)
    }

    #[test]
    #[ignore = "benchmark: measures 15-speaker Opus decode + mic/desktop encode throughput and thread count"]
    fn opus_codec_benchmark() {
        let speakers = 15usize;
        let frames = 250usize; // 5 seconds at 50 fps

        // Prepare realistic encoded packets first.
        let mic_pcm: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| ((i as f32 * 0.07).sin() * 10_000.0) as i16)
            .collect();
        let stereo_pcm: Vec<i16> = (0..FRAME_SAMPLES * 2)
            .map(|i| ((i as f32 * 0.04).sin() * 10_000.0) as i16)
            .collect();

        // 1. Setup + encode 500 frames (mic mono + desktop stereo)
        let threads_before = thread_count();
        let cpu0 = process_cpu_ms();
        let t_enc_setup = Instant::now();
        let mic_enc = OpusEncoder::new(1, 64_000, true).unwrap();
        let desk_enc = OpusEncoder::new(2, 128_000, false).unwrap();
        let enc_setup_ms = t_enc_setup.elapsed().as_secs_f64() * 1e3;

        let mut packets = Vec::with_capacity(frames);
        let t_enc = Instant::now();
        for _ in 0..frames {
            let (p, _) = mic_enc.encode_20ms(black_box(&mic_pcm)).unwrap();
            black_box(desk_enc.encode_20ms(black_box(&stereo_pcm)).unwrap());
            packets.push(p);
        }
        let enc_wall_ms = t_enc.elapsed().as_secs_f64() * 1e3;
        let enc_cpu_ms = process_cpu_ms() - cpu0;

        // 2. Setup 15 remote decoders + decode 250 packets per speaker (3,750 packets)
        let decoded_total = Arc::new(AtomicU64::new(0));
        let cpu1 = process_cpu_ms();
        let t_dec_setup = Instant::now();
        let decoders: Vec<_> = (0..speakers)
            .map(|_| {
                let counter = decoded_total.clone();
                OpusDecoder::new(move |pcm| {
                    black_box(pcm);
                    counter.fetch_add(1, Ordering::Relaxed);
                })
                .unwrap()
            })
            .collect();
        let dec_setup_ms = t_dec_setup.elapsed().as_secs_f64() * 1e3;
        let peak_threads_delta = thread_count().saturating_sub(threads_before);

        let t_dec = Instant::now();
        for (i, pkt) in packets.iter().enumerate() {
            let pts_ns = i as u64 * 20_000_000;
            for dec in &decoders {
                dec.push(pkt.clone(), pts_ns).unwrap();
            }
            // Allow 2 packets of FEC lookahead so GStreamer's `use-inband-fec`
            // never overflows its `max_buffers(5)` leaky queue.
            if i >= 2 {
                let target = ((i - 1) * speakers) as u64;
                let round_deadline = Instant::now() + std::time::Duration::from_secs(2);
                while decoded_total.load(Ordering::Relaxed) < target
                    && Instant::now() < round_deadline
                {
                    std::thread::yield_now();
                }
            }
        }
        let dec_wall_ms = t_dec.elapsed().as_secs_f64() * 1e3;
        let dec_cpu_ms = process_cpu_ms() - cpu1;

        let t_drop = Instant::now();
        drop(decoders);
        drop(mic_enc);
        drop(desk_enc);
        let teardown_ms = t_drop.elapsed().as_secs_f64() * 1e3;

        let report = json!({
            "speakers": speakers,
            "frames_per_speaker": frames,
            "decoded_packets": decoded_total.load(Ordering::Relaxed),
            "peak_threads_delta": peak_threads_delta,
            "enc_setup_ms": (enc_setup_ms * 1000.0).round() / 1000.0,
            "enc_wall_ms": (enc_wall_ms * 100.0).round() / 100.0,
            "enc_cpu_ms": (enc_cpu_ms * 100.0).round() / 100.0,
            "dec_setup_ms": (dec_setup_ms * 1000.0).round() / 1000.0,
            "dec_wall_ms": (dec_wall_ms * 100.0).round() / 100.0,
            "dec_cpu_ms": (dec_cpu_ms * 100.0).round() / 100.0,
            "teardown_ms": (teardown_ms * 1000.0).round() / 1000.0,
        });
        println!("BENCH {report}");
    }
}
