//! Noise suppression on our microphone with DPDFNet
//! (<https://huggingface.co/Ceva-IP/DPDFNet>), running directly on our
//! PipeWire microphone PCM stream in 10 ms (480-sample) hops. The mic passes
//! through untouched until the model has downloaded and loaded.

#[cfg(test)]
mod bench;
mod denoiser;
mod fetch;
mod gain;
mod model;
mod stft;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use denoiser::Denoiser;
pub(in crate::voice) use gain::MakeUpGain;
use model::Dpdfnet;

use crate::runtime::RUNTIME;

static ACTIVE: AtomicBool = AtomicBool::new(true);
static DENOISER: OnceLock<Mutex<Denoiser>> = OnceLock::new();

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn set_active(active: bool) {
    ACTIVE.store(active, Ordering::Relaxed);
}

/// Starts downloading/loading the DPDFNet model asynchronously. Calling it
/// again does nothing.
pub fn enable() {
    static ENABLED: Once = Once::new();
    ENABLED.call_once(|| {
        RUNTIME.spawn(async {
            if let Err(error) = install().await {
                eprintln!("voice: no noise suppression: {error:#}");
            }
        });
    });
}

/// Processes one 10 ms hop (`480` normalized `f32` samples in `[-1.0, 1.0]`)
/// in place if the model is loaded and noise suppression is active.
/// Returns `true` if DPDFNet processed the hop.
pub fn process_mic_frame(samples: &mut [f32], sample_rate: u32) -> bool {
    if !active() {
        return false;
    }
    if let Some(denoiser) = DENOISER.get()
        && let Ok(mut guard) = denoiser.lock()
    {
        return guard.process(samples, sample_rate);
    }
    false
}

async fn install() -> anyhow::Result<()> {
    let path = fetch::model().await?;
    let model = tokio::task::spawn_blocking(move || Dpdfnet::load(&path)).await??;
    let _ = DENOISER.set(Mutex::new(Denoiser::new(model)));
    Ok(())
}
