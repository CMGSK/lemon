use gpui_kit::assets::IconName;

use crate::call::VoiceSwitches;
use lemon_components::button::IconButton;
use lemon_components::control::Tone;

pub(crate) fn mute(muted: bool) -> IconButton {
    let (icon, label) = match muted {
        true => (IconName::MicOff, "Unmute"),
        false => (IconName::Mic, "Mute"),
    };
    IconButton::new("mute", icon, label)
        .tone(Tone::Danger)
        .toggled(muted)
        .on_click(|_, _, cx| VoiceSwitches::toggle_mute(cx))
}

pub(crate) fn deafen(deafened: bool) -> IconButton {
    let (icon, label) = match deafened {
        true => (IconName::HeadphoneOff, "Undeafen"),
        false => (IconName::Headphones, "Deafen"),
    };
    IconButton::new("deafen", icon, label)
        .tone(Tone::Danger)
        .toggled(deafened)
        .on_click(|_, _, cx| VoiceSwitches::toggle_deafen(cx))
}
