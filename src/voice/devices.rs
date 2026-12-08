//! The audio devices a call records from and plays on.

use std::collections::HashSet;

use livekit::prelude::*;
use tokio::task::block_in_place;

/// WebRTC lists the system's default device first, then every device by name.
const DEFAULT: usize = 0;

/// The names of the devices that can be chosen.
#[derive(Default)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

impl AudioDevices {
    /// Blocks until the sound server answers.
    pub fn list() -> AudioResult<Self> {
        let audio = PlatformAudio::new()?;
        Ok(Self {
            inputs: named(audio.recording_devices().map(|device| device.name)),
            outputs: named(audio.playout_devices().map(|device| device.name)),
        })
    }
}

/// Devices of the same name can't be told apart, so only the first is listed.
fn named(devices: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    devices
        .skip(DEFAULT + 1)
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

/// Records from the chosen input, or the default one while it is missing.
pub(super) fn choose_input(audio: &PlatformAudio, chosen: Option<&str>) {
    // Waits for the sound server, so tokio moves other tasks off this thread.
    let switched = block_in_place(|| {
        let devices = audio.recording_devices().map(|device| device.name);
        audio.switch_recording_device_by_index(position(devices, chosen))
    });
    if let Err(error) = switched {
        eprintln!("voice: couldn't use the input device: {error}");
    }
}

/// Plays on the chosen output, or the default one while it is missing.
pub(super) fn choose_output(audio: &PlatformAudio, chosen: Option<&str>) {
    // Waits for the sound server, so tokio moves other tasks off this thread.
    let switched = block_in_place(|| {
        let devices = audio.playout_devices().map(|device| device.name);
        audio.switch_playout_device_by_index(position(devices, chosen))
    });
    if let Err(error) = switched {
        eprintln!("voice: couldn't use the output device: {error}");
    }
}

fn position(devices: impl Iterator<Item = String>, chosen: Option<&str>) -> usize {
    devices
        .enumerate()
        .skip(DEFAULT + 1)
        .find(|(_, name)| chosen == Some(name))
        .map_or(DEFAULT, |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> impl Iterator<Item = String> {
        ["default: Speakers", "Speakers", "Headset", "Headset"]
            .into_iter()
            .map(str::to_owned)
    }

    #[test]
    fn lists_each_device_once_without_the_default() {
        assert_eq!(named(devices()), ["Speakers", "Headset"]);
    }

    #[test]
    fn a_missing_device_falls_back_to_the_default() {
        assert_eq!(position(devices(), Some("Headset")), 2);
        assert_eq!(position(devices(), Some("Unplugged")), DEFAULT);
        assert_eq!(position(devices(), None), DEFAULT);
    }
}
