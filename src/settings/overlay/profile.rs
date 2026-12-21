use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::layout::matches_query;
use super::profile_preview::{self, OwnProfile, preview};
use crate::chat::Author;
use lemon_components::button::Button;
use lemon_components::card::{Card, SettingRow, section_label};
use lemon_components::control::Tone;
use lemon_components::feedback::Notice;
use lemon_components::field::LockedField;

const FORM_MIN_WIDTH: Pixels = px(300.);

pub(super) fn sections(user: &Author, own: &OwnProfile, query: &str, cx: &App) -> Vec<AnyElement> {
    let terms = [
        "profile",
        "customization",
        "customize",
        "display name",
        "pronouns",
        "avatar",
        "banner",
        "about me",
        "bio",
        "preview",
        user.name.as_ref(),
    ];
    if !matches_query(query, &terms) {
        return Vec::new();
    }
    let columns = h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .gap(px(20.))
        .child(
            div()
                .flex_1()
                .min_w(FORM_MIN_WIDTH)
                .child(customization(user)),
        )
        .child(
            v_flex()
                .w(profile_preview::WIDTH)
                .flex_none()
                .gap(px(8.))
                .child(section_label("Preview", cx).px(px(4.)))
                .child(preview(user, own, cx)),
        );
    vec![notice().into_any_element(), columns.into_any_element()]
}

fn notice() -> Notice {
    Notice::new(
        Tone::Accent,
        "Customization is turned off on purpose for now and will arrive in a future update. \
         The preview shows how others see you today.",
    )
    .icon(IconName::Pencil)
    .title("Profile editing is on its way")
}

fn customization(user: &Author) -> Card {
    let locked = |id: &'static str, label, icon| Button::new(id, label).icon(icon).disabled(true);
    let avatar = h_flex()
        .gap(px(8.))
        .child(locked("change-avatar", "Change avatar", IconName::Image))
        .child(locked("remove-avatar", "Remove", IconName::Trash));
    Card::new()
        .title("Profile customization")
        .row(SettingRow::new("Display name", LockedField::new(user.name.clone())).stacked())
        .row(SettingRow::new("Pronouns", LockedField::empty("Add your pronouns")).stacked())
        .row(
            SettingRow::new("Avatar", avatar)
                .description("A square image, shown wherever you appear.")
                .stacked(),
        )
        .row(
            SettingRow::new(
                "Banner",
                locked("change-banner", "Change banner", IconName::Palette),
            )
            .description("The image or color across the top of your card.")
            .stacked(),
        )
        .row(
            SettingRow::new(
                "About me",
                LockedField::empty("Tell people a little about yourself").tall(),
            )
            .stacked(),
        )
}
