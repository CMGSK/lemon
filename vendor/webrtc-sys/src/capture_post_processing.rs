//! Hands the microphone to Rust after WebRTC's own processing (echo
//! cancellation, noise suppression, gain), before it is encoded.

use std::sync::{Mutex, TryLockError};

/// Changes 10 ms of the microphone in place, given its sample rate. Samples
/// are in WebRTC's float range, -32768 to 32767.
pub type CaptureProcessor = Box<dyn FnMut(&mut [f32], u32) + Send>;

static PROCESSOR: Mutex<Option<CaptureProcessor>> = Mutex::new(None);

unsafe extern "C" {
    fn livekit_ffi_set_capture_post_processor(
        process: Option<unsafe extern "C" fn(*mut f32, usize, i32)>,
    );
}

/// Runs `processor` on every call's microphone from now on, in place of the
/// one before, or nothing with `None`.
pub fn set_capture_post_processor(processor: Option<CaptureProcessor>) {
    let set = processor.is_some();
    *PROCESSOR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = processor;
    // SAFETY: `process` stays valid for the life of the program.
    unsafe { livekit_ffi_set_capture_post_processor(set.then_some(process)) }
}

/// Called on WebRTC's capture thread. It must not wait, so audio that
/// arrives while the processor is being replaced passes through.
unsafe extern "C" fn process(samples: *mut f32, frames: usize, sample_rate_hz: i32) {
    // SAFETY: WebRTC hands one channel of `frames` samples, ours for the call.
    let samples = unsafe { std::slice::from_raw_parts_mut(samples, frames) };
    let mut processor = match PROCESSOR.try_lock() {
        Ok(processor) => processor,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if let Some(processor) = processor.as_mut() {
        processor(samples, sample_rate_hz.max(0) as u32);
    }
}

unsafe extern "C" {
    fn livekit_ffi_set_builtin_noise_suppression(enabled: bool);
}

/// Turns WebRTC's own noise suppression on or off for microphone tracks
/// created from now on, for a processor that suppresses noise itself.
pub fn set_builtin_noise_suppression(enabled: bool) {
    // SAFETY: it only stores a flag.
    unsafe { livekit_ffi_set_builtin_noise_suppression(enabled) }
}
