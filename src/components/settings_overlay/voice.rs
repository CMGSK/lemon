//! Which devices calls use and how loud they are.

use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::*;

use super::FIELD_WIDTH;
use super::slider_field::slider_field;
use crate::runtime::RUNTIME;
use crate::settings::{AppSettings, DeviceSettings};
use crate::voice::AudioDevices;

const TITLE: &str = "Voice and Video";

pub(super) fn page(window: &mut Window, cx: &mut App) -> SettingPage {
    let devices = window.use_keyed_state("audio-devices", cx, |_, cx| list_devices(cx));
    let devices = devices.read(cx);
    SettingPage::new(TITLE)
        .group(group(
            Side::Input,
            "Input",
            "Microphone",
            &devices.inputs,
            cx,
        ))
        .group(group(
            Side::Output,
            "Output",
            "Speakers",
            &devices.outputs,
            cx,
        ))
}

/// Empty until the sound server answers.
fn list_devices(cx: &mut Context<AudioDevices>) -> AudioDevices {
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
    AudioDevices::default()
}

fn group(
    side: Side,
    title: &'static str,
    keyword: &'static str,
    connected: &[String],
    cx: &App,
) -> SettingGroup {
    let item =
        |label: SharedString, field| SettingItem::new(label, field).keywords([TITLE, keyword]);
    let chosen = side.settings(cx).device.as_deref();
    let volume = SharedString::from(format!("{title} volume"));
    SettingGroup::new()
        .title(title)
        .item(item(
            format!("{title} device").into(),
            device_field(side, choices(connected, chosen)),
        ))
        .item(item(volume.clone(), volume_field(side, volume)))
}

fn device_field(
    side: Side,
    choices: Vec<(SharedString, SharedString)>,
) -> SettingField<SharedString> {
    SettingField::scrollable_dropdown(
        choices,
        move |cx| {
            let device = side.settings(cx).device.clone();
            device.map_or(SYSTEM_DEFAULT, SharedString::from)
        },
        move |device, cx| {
            let device = (device != SYSTEM_DEFAULT).then(|| device.to_string());
            side.update(cx, |settings| settings.device = device);
        },
    )
    .default_value(SYSTEM_DEFAULT)
    .w(FIELD_WIDTH)
    .max_w_full()
}

/// Stands for no chosen device, as dropdowns pick between strings.
const SYSTEM_DEFAULT: SharedString = SharedString::new_static("");

/// What a dropdown picks between, as values and labels. A chosen device stays
/// listed while it is unplugged.
fn choices(connected: &[String], chosen: Option<&str>) -> Vec<(SharedString, SharedString)> {
    // Without any, they may just not be listed yet.
    let missing = chosen
        .filter(|chosen| !connected.is_empty() && !connected.iter().any(|name| name == chosen));
    let connected = connected.iter().map(|name| {
        let name = SharedString::from(name);
        (name.clone(), name)
    });
    std::iter::once((SYSTEM_DEFAULT, "System default".into()))
        .chain(connected)
        .chain(missing.map(|name| {
            let label = format!("{name} (not connected)");
            (SharedString::from(name.to_owned()), label.into())
        }))
        .collect()
}

fn volume_field(side: Side, label: SharedString) -> SettingField<SharedString> {
    slider_field(
        label,
        DeviceSettings::MAX_VOLUME,
        DeviceSettings::default().volume,
        move |cx| side.settings(cx).volume,
        move |volume, cx| side.update(cx, |settings| settings.volume = volume),
    )
}

#[derive(Clone, Copy)]
enum Side {
    Input,
    Output,
}

impl Side {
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
        assert_eq!(labels(&[], Some("Headset")), ["System default"]);
    }
}
