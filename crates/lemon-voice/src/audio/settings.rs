//! What calls record from and play on, as the user saved it.
use std::collections::HashMap;

use fluxer_model::UserId;
use serde::{Deserialize, Serialize};

use crate::audio::denoise::NoiseSuppression;
use crate::audio::playback::UserAudio;

/// What calls record from and play on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AudioSettings {
    pub input: DeviceSettings,
    pub output: DeviceSettings,
    pub noise_suppression: NoiseSuppression,
    /// Per-user local volume and mute overrides, keyed by user ID.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub users: HashMap<UserId, UserAudio>,
}

impl AudioSettings {
    pub fn user_audio(&self, user_id: UserId) -> UserAudio {
        let mut audio = self.users.get(&user_id).copied().unwrap_or_default();
        audio.volume = audio.volume.min(UserAudio::MAX_VOLUME);
        audio
    }

    pub fn set_user_volume(&mut self, user_id: UserId, volume: u8) {
        let volume = volume.min(UserAudio::MAX_VOLUME);
        let mut audio = self.user_audio(user_id);
        audio.volume = volume;
        self.store_user_audio(user_id, audio);
    }

    pub fn toggle_user_mute(&mut self, user_id: UserId) {
        let mut audio = self.user_audio(user_id);
        audio.muted = !audio.muted;
        self.store_user_audio(user_id, audio);
    }

    fn store_user_audio(&mut self, user_id: UserId, audio: UserAudio) {
        if audio.is_default() {
            self.users.remove(&user_id);
        } else {
            self.users.insert(user_id, audio);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct DeviceSettings {
    /// The name the system gives it. `None` follows the system's default.
    pub device: Option<String>,
    /// Percent, up to [`MAX_VOLUME`](Self::MAX_VOLUME).
    pub volume: u8,
}

impl DeviceSettings {
    pub const MAX_VOLUME: u8 = 200;
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            device: None,
            volume: 100,
        }
    }
}

#[cfg(test)]
mod tests {
    use fluxer_model::UserId;

    use super::AudioSettings;

    #[test]
    fn per_user_mute_keeps_volume_and_prunes_default_overrides() {
        let mut audio = AudioSettings::default();
        audio.toggle_user_mute(UserId::new(1));
        assert!(audio.user_audio(UserId::new(1)).muted);
        audio.set_user_volume(UserId::new(1), 150);
        assert_eq!(audio.user_audio(UserId::new(1)).volume, 150);
        assert!(audio.user_audio(UserId::new(1)).muted);
        audio.toggle_user_mute(UserId::new(1));
        assert!(!audio.user_audio(UserId::new(1)).muted);
        assert_eq!(audio.user_audio(UserId::new(1)).volume, 150);
        audio.set_user_volume(UserId::new(1), 100);
        assert!(audio.users.is_empty());
    }
}
