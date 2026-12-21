#[cfg(test)]
mod bench;
mod denoiser;
mod fetch;
mod gain;
mod model;
mod stft;
mod vocal_guard;
mod voicing;

use std::cell::OnceCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use denoiser::Denoiser;
pub(crate) use gain::MakeUpGain;
use model::Dpdfnet;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseSuppression {
    Off = 0,
    #[default]
    Natural = 1,
    Strong = 2,
}

impl NoiseSuppression {
    pub const ALL: [Self; 3] = [Self::Off, Self::Natural, Self::Strong];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Natural => "Natural",
            Self::Strong => "Strong",
        }
    }

    pub fn is_on(self) -> bool {
        self != Self::Off
    }

    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Off,
            2 => Self::Strong,
            _ => Self::Natural,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(NoiseSuppression::Natural as u8);
static LAST_ACTIVE: AtomicU8 = AtomicU8::new(NoiseSuppression::Natural as u8);
static DENOISER: OnceLock<Mutex<Denoiser>> = OnceLock::new();
static MODEL_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn mode() -> NoiseSuppression {
    NoiseSuppression::from_u8(MODE.load(Ordering::Relaxed))
}

pub fn set_mode(mode: NoiseSuppression) {
    MODE.store(mode as u8, Ordering::Relaxed);
    if mode.is_on() {
        LAST_ACTIVE.store(mode as u8, Ordering::Relaxed);
    }
}

pub fn toggled_mode(current: NoiseSuppression) -> NoiseSuppression {
    if current.is_on() {
        NoiseSuppression::Off
    } else {
        NoiseSuppression::from_u8(LAST_ACTIVE.load(Ordering::Relaxed))
    }
}

pub fn enable(runtime: &tokio::runtime::Handle) {
    static ENABLED: Once = Once::new();
    ENABLED.call_once(|| {
        runtime.spawn(async {
            if let Err(error) = install().await {
                eprintln!("voice: no noise suppression: {error:#}");
            }
        });
    });
}

pub fn process_mic_frame(samples: &mut [f32], sample_rate: u32) -> bool {
    let current = mode();
    if !current.is_on() {
        return false;
    }
    if let Some(denoiser) = DENOISER.get()
        && let Ok(mut guard) = denoiser.lock()
    {
        return guard.process(samples, sample_rate, current == NoiseSuppression::Natural);
    }
    false
}

async fn install() -> anyhow::Result<()> {
    let path = fetch::model().await?;
    let model_path = path.clone();
    let model = tokio::task::spawn_blocking(move || Dpdfnet::load(&model_path)).await??;
    let _ = DENOISER.set(Mutex::new(Denoiser::new(model)));
    let _ = MODEL_PATH.set(path);
    Ok(())
}

#[derive(Default)]
pub(crate) struct PreviewDenoiser(OnceCell<Option<Denoiser>>);

impl PreviewDenoiser {
    pub(crate) fn process(&mut self, samples: &mut [f32], sample_rate: u32) -> bool {
        let current = mode();
        let Some(path) = MODEL_PATH.get().filter(|_| current.is_on()) else {
            return false;
        };
        self.0.get_or_init(|| {
            Dpdfnet::load(path)
                .map(Denoiser::new)
                .inspect_err(|error| eprintln!("voice: mic test noise suppression: {error:#}"))
                .ok()
        });
        self.0
            .get_mut()
            .and_then(Option::as_mut)
            .is_some_and(|denoiser| {
                denoiser.process(samples, sample_rate, current == NoiseSuppression::Natural)
            })
    }
}
