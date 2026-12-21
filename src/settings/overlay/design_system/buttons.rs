use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::example::{Example, held, says};
use super::group::Group;
use lemon_components::button::Button;

const WORK: Duration = Duration::from_millis(1500);

pub(super) const GROUP: Group = Group {
    title: "Buttons",
    terms: &["primary", "secondary", "danger", "ghost", "loading"],
    examples,
};

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (on, set_on) = held("design-button-toggle", true, window, cx);
    let busy = window.use_keyed_state("design-button-busy", cx, |_, _| false);
    let working = *busy.read(cx);
    let work = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        busy.update(cx, |busy, cx| {
            *busy = true;
            cx.notify();
            cx.spawn(async move |busy, cx| {
                cx.background_executor().timer(WORK).await;
                busy.update(cx, |busy, cx| {
                    *busy = false;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        });
    };
    vec![
        Example::new("Variants")
            .note("One primary button per view. Click any of them for a toast.")
            .child(Button::new("design-secondary", "Secondary").on_click(says("Secondary clicked")))
            .child(
                Button::new("design-primary", "Primary")
                    .primary()
                    .on_click(says("Primary clicked")),
            )
            .child(
                Button::new("design-danger", "Danger")
                    .danger()
                    .on_click(says("Danger clicked")),
            )
            .child(
                Button::new("design-ghost", "Ghost")
                    .ghost()
                    .on_click(says("Ghost clicked")),
            )
            .into_any_element(),
        Example::new("With an icon")
            .child(Button::new("design-icon-add", "Add theme").icon(IconName::Plus))
            .child(
                Button::new("design-icon-upload", "Upload")
                    .icon(IconName::Upload)
                    .primary(),
            )
            .child(
                Button::new("design-icon-delete", "Delete")
                    .icon(IconName::Trash)
                    .danger(),
            )
            .into_any_element(),
        Example::new("Sizes")
            .child(Button::new("design-small", "Small").small())
            .child(Button::new("design-medium", "Medium"))
            .child(Button::new("design-large", "Large").large())
            .into_any_element(),
        Example::new("Toggle")
            .child(
                Button::new("design-toggle", if on { "On" } else { "Off" })
                    .icon(IconName::AtSign)
                    .small()
                    .toggled(on)
                    .on_click(move |_, _, cx| set_on(!on, cx)),
            )
            .into_any_element(),
        Example::new("Loading")
            .note("Click one. The spinner takes the label's place, so the width stays the same.")
            .child(
                Button::new("design-busy", "Save changes")
                    .primary()
                    .busy(working)
                    .on_click(work.clone()),
            )
            .child(
                Button::new("design-busy-icon", "Upload")
                    .icon(IconName::Upload)
                    .busy(working)
                    .on_click(work),
            )
            .into_any_element(),
        Example::new("Disabled")
            .child(Button::new("design-off", "Secondary").disabled(true))
            .child(
                Button::new("design-off-primary", "Primary")
                    .primary()
                    .disabled(true),
            )
            .child(
                Button::new("design-off-danger", "Danger")
                    .danger()
                    .disabled(true),
            )
            .into_any_element(),
        Example::new("Full width")
            .child(
                Button::new("design-full", "Sign in")
                    .primary()
                    .large()
                    .full_width(),
            )
            .into_any_element(),
    ]
}
