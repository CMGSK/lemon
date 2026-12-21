use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::example::{Example, held, says};
use super::group::Group;
use lemon_components::button::{IconButton, Side};
use lemon_components::control::Tone;
use lemon_theme::tokens::{Radius, Tokens};

pub(super) const GROUP: Group = Group {
    title: "Icon buttons",
    terms: &["toolbar", "mute", "toggle", "tile"],
    examples,
};

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (muted, set_muted) = held("design-icon-mute", true, window, cx);
    let (sharing, set_sharing) = held("design-icon-share", true, window, cx);
    let (open, set_open) = held("design-icon-panel", true, window, cx);
    let t = Tokens::get(cx);
    let split = h_flex()
        .rounded(t.radius(Radius::Control))
        .bg(t.capsule)
        .shadow(t.capsule_shadow())
        .child(
            IconButton::new("design-split", IconName::ScreenShare, "Share screen")
                .joined(Side::Left),
        )
        .child(
            IconButton::new("design-split-more", IconName::ChevronDown, "Share options")
                .narrow()
                .joined(Side::Right),
        );
    vec![
        Example::new("Styles")
            .note(
                "Plain on a surface, tile on its own, floating over content, solid to end a call.",
            )
            .child(
                IconButton::new("design-plain", IconName::Settings, "Plain")
                    .on_click(says("Plain clicked")),
            )
            .child(
                IconButton::new("design-tile", IconName::Settings, "Tile")
                    .tile()
                    .on_click(says("Tile clicked")),
            )
            .child(
                IconButton::new("design-floating", IconName::ArrowDown, "Floating")
                    .floating()
                    .on_click(says("Floating clicked")),
            )
            .child(
                IconButton::new("design-solid", IconName::PhoneOff, "Solid")
                    .solid()
                    .tone(Tone::Danger)
                    .on_click(says("Solid clicked")),
            )
            .into_any_element(),
        Example::new("Sizes")
            .child(
                IconButton::new("design-icon-small", IconName::Pencil, "Small")
                    .tile()
                    .small(),
            )
            .child(IconButton::new("design-icon-medium", IconName::Pencil, "Medium").tile())
            .child(
                IconButton::new("design-icon-large", IconName::Pencil, "Large")
                    .tile()
                    .large(),
            )
            .into_any_element(),
        Example::new("Toggles")
            .note("The color says what being on means.")
            .child({
                let (icon, label) = match muted {
                    true => (IconName::MicOff, "Unmute"),
                    false => (IconName::Mic, "Mute"),
                };
                IconButton::new("design-mute", icon, label)
                    .tone(Tone::Danger)
                    .toggled(muted)
                    .on_click(move |_, _, cx| set_muted(!muted, cx))
            })
            .child(
                IconButton::new("design-share", IconName::ScreenShare, "Share screen")
                    .tile()
                    .tone(Tone::Online)
                    .toggled(sharing)
                    .on_click(move |_, _, cx| set_sharing(!sharing, cx)),
            )
            .child(
                IconButton::new("design-panel", IconName::Users, "Member list")
                    .active(open)
                    .on_click(move |_, _, cx| set_open(!open, cx)),
            )
            .into_any_element(),
        Example::new("Split").child(split).into_any_element(),
        Example::new("Disabled")
            .child(IconButton::new("design-icon-off", IconName::Trash, "Plain").disabled(true))
            .child(
                IconButton::new("design-icon-off-tile", IconName::Trash, "Tile")
                    .tile()
                    .disabled(true),
            )
            .into_any_element(),
    ]
}
