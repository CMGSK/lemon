use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::layout::{field_slot, matches_query};
use super::mic_test::MicTestControl;
use crate::runtime::RUNTIME;
use crate::settings::AppSettings;
use lemon_components::button::IconButton;
use lemon_components::card::{Card, SettingRow};
use lemon_components::choice::Segmented;
use lemon_components::field::Select;
use lemon_components::slider::PercentSlider;
use lemon_voice::DeviceSettings;
use lemon_voice::{AudioDevices, NoiseSuppression};

const MICROPHONE: &[&str] = &[
    "voice",
    "audio",
    "video",
    "input",
    "microphone",
    "device",
    "volume",
    "noise suppression",
    "denoise",
    "background",
    "natural",
    "strong",
    "mic test",
    "level",
    "loopback",
];
const SPEAKERS: &[&str] = &[
    "voice",
    "audio",
    "video",
    "output",
    "speakers",
    "headphones",
    "device",
    "volume",
];

pub(super) fn shows_microphone(query: &str) -> bool {
    matches_query(query, MICROPHONE)
}

pub(super) fn sections(
    query: &str,
    mic_test: &Entity<MicTestControl>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let devices = window.use_keyed_state("audio-devices", cx, |_, cx| {
        refresh(cx);
        AudioDevices::default()
    });
    let microphone = shows_microphone(query).then(|| {
        side_card(Side::Input, &devices, cx)
            .row(noise_suppression(cx))
            .row(mic_test.clone())
    });
    let speakers = matches_query(query, SPEAKERS).then(|| side_card(Side::Output, &devices, cx));
    microphone
        .into_iter()
        .chain(speakers)
        .map(IntoElement::into_any_element)
        .collect()
}

fn refresh(cx: &mut Context<AudioDevices>) {
    let listed = RUNTIME.spawn_blocking(|| {
        AudioDevices::list()
            .inspect_err(|error| eprintln!("lemon: couldn't list audio devices: {error}"))
    });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(devices)) = listed.await {
            this.update(cx, |this, cx| {
                *this = devices;
                cx.notify();
            })
            .ok();
        }
    })
    .detach();
}

fn side_card(side: Side, devices: &Entity<AudioDevices>, cx: &App) -> Card {
    let volume = side.settings(cx).volume;
    let default = DeviceSettings::default().volume;
    let set = move |volume, cx: &mut App| side.update(cx, |settings| settings.volume = volume);
    let label = format!("{} volume", side.title());
    let slider =
        PercentSlider::new(side.slider_key(), label, volume, set).max(DeviceSettings::MAX_VOLUME);
    Card::new()
        .title(side.title())
        .row(SettingRow::new(
            "Device",
            field_slot(device_select(side, devices, cx)),
        ))
        .row(SettingRow::new("Volume", field_slot(slider)).reset(
            SharedString::from(format!("{}-reset", side.slider_key())),
            volume != default,
            move |_, cx| set(default, cx),
        ))
}

fn noise_suppression(cx: &App) -> SettingRow {
    let picker = Segmented::new(
        "settings-noise-suppression",
        NoiseSuppression::ALL.map(|mode| (mode, mode.label())),
        AppSettings::get(cx).audio.noise_suppression,
    )
    .on_select(|mode, _, cx| {
        AppSettings::update(cx, |settings| settings.audio.noise_suppression = mode);
    });
    SettingRow::new("Noise suppression", picker)
        .description("Natural keeps laughter. Strong is for noisy rooms.")
}

fn device_select(side: Side, devices: &Entity<AudioDevices>, cx: &App) -> Select<Option<String>> {
    let chosen = side.settings(cx).device.clone();
    let options = choices(side.connected(devices.read(cx)), chosen.as_deref());
    let devices = devices.clone();
    let refresh = IconButton::new(
        SharedString::from(format!("{}-refresh", side.key())),
        IconName::RefreshCw,
        "Refresh devices",
    )
    .on_click(move |_, _, cx| devices.update(cx, |_, cx| refresh(cx)));
    Select::new(
        SharedString::from(format!("{}-device", side.key())),
        format!("{} device", side.title()),
        options,
        chosen,
    )
    .trailing(refresh)
    .on_select(move |device, _, cx| side.update(cx, |settings| settings.device = device))
}

fn choices(connected: &[String], chosen: Option<&str>) -> Vec<(Option<String>, SharedString)> {
    let connected_choices = connected
        .iter()
        .map(|name| (Some(name.clone()), name.into()));
    let missing = chosen.filter(|chosen| !connected.iter().any(|name| name == chosen));
    let missing = missing.map(|name| {
        let label = match connected {
            [] => name.to_owned(),
            _ => format!("{name} (not connected)"),
        };
        (Some(name.to_owned()), label.into())
    });
    std::iter::once((None, "System default".into()))
        .chain(connected_choices)
        .chain(missing)
        .collect()
}

#[derive(Clone, Copy)]
enum Side {
    Input,
    Output,
}

impl Side {
    fn title(self) -> &'static str {
        match self {
            Self::Input => "Microphone",
            Self::Output => "Speakers",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
        }
    }

    fn slider_key(self) -> &'static str {
        match self {
            Self::Input => "settings-input-volume",
            Self::Output => "settings-output-volume",
        }
    }

    fn connected(self, devices: &AudioDevices) -> &[String] {
        match self {
            Self::Input => &devices.inputs,
            Self::Output => &devices.outputs,
        }
    }

    fn settings(self, cx: &App) -> &DeviceSettings {
        let audio = &AppSettings::get(cx).audio;
        match self {
            Self::Input => &audio.input,
            Self::Output => &audio.output,
        }
    }

    fn update(self, cx: &mut App, change: impl FnOnce(&mut DeviceSettings)) {
        AppSettings::update(cx, |settings| {
            change(match self {
                Self::Input => &mut settings.audio.input,
                Self::Output => &mut settings.audio.output,
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{SharedString, choices};

    fn labels(connected: &[String], chosen: Option<&str>) -> Vec<SharedString> {
        let choices = choices(connected, chosen).into_iter();
        choices.map(|(_, label)| label).collect()
    }

    #[test]
    fn an_unplugged_device_stays_listed() {
        let connected = ["Headset".to_owned()];
        assert_eq!(
            labels(&connected, Some("Headset")),
            ["System default", "Headset"]
        );
        assert_eq!(
            labels(&connected, Some("Speakers")),
            ["System default", "Headset", "Speakers (not connected)"]
        );
    }

    #[test]
    fn no_device_counts_as_unplugged_before_they_are_listed() {
        assert_eq!(labels(&[], Some("Headset")), ["System default", "Headset"]);
    }
}
