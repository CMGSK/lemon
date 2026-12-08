//! Which devices calls use and how loud they are.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _, Size,
    button::Button,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    setting::{SettingField, SettingGroup, SettingItem, SettingPage},
};
use gpui_kit::*;

use super::FIELD_WIDTH;
use super::slider_field::slider_field;
use crate::runtime::RUNTIME;
use crate::settings::{AppSettings, DeviceSettings};
use crate::voice::AudioDevices;

const TITLE: &str = "Voice and Video";

pub(super) fn page(window: &mut Window, cx: &mut App) -> SettingPage {
    // Empty until the sound server answers.
    let devices = window.use_keyed_state("audio-devices", cx, |_, cx| {
        refresh(cx);
        AudioDevices::default()
    });
    SettingPage::new(TITLE)
        .group(group(Side::Input, "Input", "Microphone", devices.clone()))
        .group(group(Side::Output, "Output", "Speakers", devices))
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

fn group(
    side: Side,
    title: &'static str,
    keyword: &'static str,
    devices: Entity<AudioDevices>,
) -> SettingGroup {
    let item =
        |label: SharedString, field| SettingItem::new(label, field).keywords([TITLE, keyword]);
    let device = SharedString::from(format!("{title} device"));
    let volume = SharedString::from(format!("{title} volume"));
    SettingGroup::new()
        .title(title)
        .item(item(device.clone(), device_field(side, device, devices)))
        .item(item(volume.clone(), volume_field(side, volume)))
}

/// A dropdown and a button that lists the devices again, as gpui-kit's own
/// dropdown field has no room for one.
fn device_field(
    side: Side,
    label: SharedString,
    devices: Entity<AudioDevices>,
) -> SettingField<SharedString> {
    SettingField::render(move |options, _, cx| {
        let size = options.size();
        let connected = side.connected(devices.read(cx));
        let dropdown = device_dropdown(side, &label, connected, size, cx);
        let devices = devices.clone();
        h_flex()
            .w(FIELD_WIDTH)
            .max_w_full()
            .gap_2()
            .child(div().flex_1().min_w_0().child(dropdown))
            .child(
                Button::new("refresh")
                    .flex_none()
                    .outline()
                    .with_size(size)
                    .icon(IconName::RefreshCw)
                    .tooltip("Refresh devices")
                    .accessibility_label("Refresh devices")
                    .on_click(move |_, _, cx| devices.update(cx, |_, cx| refresh(cx))),
            )
    })
    .on_reset(
        move |cx| side.settings(cx).device.is_some(),
        move |_, cx| side.update(cx, |settings| settings.device = None),
    )
}

fn device_dropdown(
    side: Side,
    label: &SharedString,
    connected: &[String],
    size: Size,
    cx: &App,
) -> impl IntoElement + use<> {
    let chosen = side.settings(cx).device.clone();
    let choices = choices(connected, chosen.as_deref());
    let current = choices
        .iter()
        .find(|(device, _)| *device == chosen)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    Button::new("device")
        .w_full()
        .outline()
        .with_size(size)
        .accessibility_label(format!("{label}: {current}"))
        .label(current)
        .dropdown_caret(true)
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
