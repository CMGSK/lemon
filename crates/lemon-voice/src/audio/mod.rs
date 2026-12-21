//! Our voice and everyone else's: devices, capture, denoising, Opus, the
//! mixer and playback, and what the settings and mic test need from them.

pub mod denoise;
pub(crate) mod desktop_audio;
pub(crate) mod devices;
pub(crate) mod io;
pub(crate) mod mic_test;
pub(crate) mod muted_voice;
pub(crate) mod opus;
pub(crate) mod playback;
pub(crate) mod settings;
pub(crate) mod speaking;
pub(crate) mod volumes;
