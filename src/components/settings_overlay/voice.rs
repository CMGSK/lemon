//! Which devices calls use and how loud they are.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::*;

use super::layout::{
    dropdown, field, field_button, field_slot, matches_query, reset_button, row, section,
};
use super::mic_test::MicTestControl;
use super::slider_field::{SliderSpec, slider_field};
use crate::runtime::RUNTIME;
use crate::settings::AppSettings;
use crate::voice::DeviceSettings;
use crate::voice::{AudioDevices, NoiseSuppression};
use lemon_theme::segmented::segmented;
use lemon_theme::surface::Tip as _;

pub(super) fn matches_mic_test(query: &str) -> bool {
    matches_query(
        query,
        &[
            "voice",
            "audio",
            "input",
            "microphone",
            "microphone test",
            "mic",
            "test",
            "level",
            "loopback",
            "noise",
            "suppression",
        ],
    )
}

pub(super) fn sections(
    query: &str,
    mic_test: &Entity<MicTestControl>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    // Empty until the sound server answers.
    let devices = window.use_keyed_state("audio-devices", cx, |_, cx| {
        refresh(cx);
        AudioDevices::default()
    });
    let mut out = Vec::new();
    if let Some(input) = side_section(
        Side::Input,
        "Input",
        "Microphone used in voice channels.",
        "Gain applied to your microphone.",
        &[
            "voice",
            "audio",
            "video",
            "input",
            "microphone",
            "mic",
            "device",
            "volume",
            "noise",
            "suppression",
            "denoise",
            "background",
            "natural",
            "strong",
        ],
        &devices,
        query,
        window,
        cx,
    ) {
        out.push(input);
    }
    if matches_mic_test(query) {
        out.push(section(None, vec![mic_test.clone().into_any_element()], cx));
    }
    if let Some(output) = side_section(
        Side::Output,
        "Output",
        "Speakers or headphones for voice audio.",
        "Playback level for people in calls.",
        &[
            "voice",
            "audio",
            "video",
            "output",
            "speakers",
            "headphones",
            "device",
            "volume",
        ],
        &devices,
        query,
        window,
        cx,
    ) {
        out.push(output);
    }
    out
}

/// Lists the devices again, keeping the old list until the sound server answers.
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

#[allow(clippy::too_many_arguments)]
fn side_section(
    side: Side,
    title: &'static str,
    device_desc: &'static str,
    volume_desc: &'static str,
    keywords: &[&str],
    devices: &Entity<AudioDevices>,
    query: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let mut rows = Vec::new();
    let device_label = SharedString::from(format!("{title} device"));
    let volume_label = SharedString::from(format!("{title} volume"));

    if matches_query(query, keywords) {
        rows.push(
            row(
                device_label.clone(),
                Some(device_desc),
                device_field(side, &device_label, devices, cx),
                cx,
            )
            .into_any_element(),
        );
        rows.push(
            row(
                volume_label.clone(),
                Some(volume_desc),
                slider_field(
                    SliderSpec {
                        key: side.slider_key(),
                        label: volume_label,
                        max: DeviceSettings::MAX_VOLUME,
                        default: DeviceSettings::default().volume,
                    },
                    move |cx| side.settings(cx).volume,
                    move |volume, cx| side.update(cx, |settings| settings.volume = volume),
                    window,
                    cx,
                ),
                cx,
            )
            .into_any_element(),
        );
        if matches!(side, Side::Input) {
            let current = AppSettings::get(cx).audio.noise_suppression;
            let picker = segmented(
                "settings-noise-suppression",
                NoiseSuppression::ALL.map(|mode| (mode, mode.label())),
                current,
            )
            .build(cx, |mode, _, cx| {
                AppSettings::update(cx, |settings| settings.audio.noise_suppression = mode);
            });
            rows.push(
                row(
                    "Noise suppression",
                    Some(
                        "Natural preserves laughs and expressive sounds; Strong suppresses aggressively for noisy rooms.",
                    ),
                    picker,
                    cx,
                )
                .into_any_element(),
            );
        }
    }

    (!rows.is_empty()).then(|| section(Some(title), rows, cx))
}

fn device_field(
    side: Side,
    label: &SharedString,
    devices: &Entity<AudioDevices>,
    cx: &App,
) -> impl IntoElement + use<> {
    let connected = side.connected(devices.read(cx));
    let chosen = side.settings(cx).device.clone();
    let reset = reset_button(
        SharedString::from(format!("{}-device-reset", side.key())),
        chosen.is_some(),
        cx,
        move |_, cx| side.update(cx, |settings| settings.device = None),
    );
    let dropdown = device_dropdown(side, label, connected, chosen);
    let devices = devices.clone();
    let refresh_btn = field_button(
        SharedString::from(format!("{}-refresh", side.key())),
        IconName::RefreshCw,
        cx,
    )
    .tip("Refresh devices")
    .on_click(move |_, _, cx| devices.update(cx, |_, cx| refresh(cx)));

    h_flex().items_center().gap(px(8.)).children(reset).child(
        field(cx)
            .child(field_slot().child(dropdown))
            .child(refresh_btn),
    )
}

fn device_dropdown(
    side: Side,
    label: &SharedString,
    connected: &[String],
    chosen: Option<String>,
) -> impl IntoElement + use<> {
    let choices = choices(connected, chosen.as_deref());
    let current = choices
        .iter()
        .find(|(device, _)| *device == chosen)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let id = SharedString::from(format!("{}-device", side.key()));
    dropdown(id, current.clone())
        .accessibility_label(format!("{label}: {current}"))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let menu = choices.iter().fold(menu, |menu, (device, name)| {
                let item = PopupMenuItem::new(name.clone()).checked(*device == chosen);
                let device = device.clone();
                menu.item(item.on_click(move |_, _, cx| {
                    side.update(cx, |settings| settings.device = device.clone());
                }))
            });
            menu.scrollable(true)
        })
}

/// What a dropdown picks between, and what it calls each. No device stands for
/// the system's default. A chosen device stays listed while it is unplugged.
fn choices(connected: &[String], chosen: Option<&str>) -> Vec<(Option<String>, SharedString)> {
    let connected_choices = connected
        .iter()
        .map(|name| (Some(name.clone()), name.into()));
    let missing = chosen.filter(|chosen| !connected.iter().any(|name| name == chosen));
    let missing = missing.map(|name| {
        // Without any connected, they may just not be listed yet.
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
