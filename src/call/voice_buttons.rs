use gpui_kit::assets::IconName;

use crate::call::VoiceSwitches;
use lemon_components::button::IconButton;
use lemon_components::control::Tone;

pub(crate) fn mute(muted: bool) -> IconButton {
    let label = if muted { "Unmute" } else { "Mute" };
    IconButton::new("mute", IconName::Mic, label)
        .toggled_icon(IconName::MicOff)
        .tone(Tone::Danger)
        .toggled(muted)
        .on_click(|_, _, cx| VoiceSwitches::toggle_mute(cx))
}

pub(crate) fn deafen(deafened: bool) -> IconButton {
    let label = if deafened { "Undeafen" } else { "Deafen" };
    IconButton::new("deafen", IconName::Headphones, label)
        .toggled_icon(IconName::HeadphoneOff)
        .tone(Tone::Danger)
        .toggled(deafened)
        .on_click(|_, _, cx| VoiceSwitches::toggle_deafen(cx))
}
