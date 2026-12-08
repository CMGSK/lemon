//! Noise suppression on our microphone with DPDFNet
//! (<https://huggingface.co/Ceva-IP/DPDFNet>), in place of WebRTC's own,
//! after its echo cancellation and gain control. The mic passes through
//! untouched until the model has downloaded and loaded.
//!
//! - `fetch`: the model file, downloaded once into the cache.
//! - `model`: running the model on one frame's spectrum.
//! - `stft`: cutting the mic into frames and joining them back.
//! - `gain`: bringing the denoised speech up to a steady level.
//! - `denoiser`: all of these together, on the mic as WebRTC hands it over.

mod denoiser;
mod fetch;
mod gain;
mod model;
mod stft;

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use denoiser::Denoiser;
use model::Dpdfnet;

use crate::runtime::RUNTIME;

/// Whether the mic goes through the denoiser. Off leaves it with no noise
/// suppression at all, since WebRTC's own stays off for the track.
static ACTIVE: AtomicBool = AtomicBool::new(true);

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn set_active(active: bool) {
    ACTIVE.store(active, Ordering::Relaxed);
}

/// Starts suppressing noise on the microphone, once the model is ready.
/// Calling it again does nothing.
pub fn enable() {
    static ENABLED: Once = Once::new();
    ENABLED.call_once(|| {
        // Two suppressors in a row leave the voice dull.
        webrtc_sys::capture_post_processing::set_builtin_noise_suppression(false);
        RUNTIME.spawn(async {
            if let Err(error) = install().await {
                eprintln!("voice: no noise suppression: {error:#}");
            }
        });
    });
}

async fn install() -> anyhow::Result<()> {
    let path = fetch::model().await?;
    let model = tokio::task::spawn_blocking(move || Dpdfnet::load(&path)).await??;
    let mut denoiser = Denoiser::new(model);
    webrtc_sys::capture_post_processing::set_capture_post_processor(Some(Box::new(
        move |samples, sample_rate| {
            if active() {
                denoiser.process(samples, sample_rate);
            }
        },
    )));
    Ok(())
}
