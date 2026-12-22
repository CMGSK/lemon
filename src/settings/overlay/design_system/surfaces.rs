use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::example::{Example, held, says};
use super::group::Group;
use crate::settings::overlay::layout::field_slot;
use lemon_components::button::Button;
use lemon_components::card::{Card, SettingRow};
use lemon_components::choice::Switch;
use lemon_components::control::Tone;
use lemon_components::dialog::Dialog;
use lemon_components::dropzone::Dropzone;
use lemon_components::nav::NavItem;
use lemon_components::slider::PercentSlider;
use lemon_theme::motion;
use lemon_theme::motion::Glide;
use lemon_theme::tokens::{Radius, Tokens};

pub(super) const GROUP: Group = Group {
    title: "Cards, lists and dialogs",
    terms: &["row", "navigation", "dropzone", "modal", "files"],
    examples,
};

struct Shown {
    focus: FocusHandle,
    before: Option<FocusHandle>,
    open: bool,
}

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (metrics, set_metrics) = held("design-card-switch", false, window, cx);
    let (level, set_level) = held("design-card-level", 80_u8, window, cx);
    let reset_level = set_level.clone();
    let card = Card::new()
        .title("Card title")
        .row(
            SettingRow::new(
                "Performance overlay",
                Switch::new("design-card-metrics", "Performance overlay", metrics)
                    .on_toggle(move |on, _, cx| set_metrics(on, cx)),
            )
            .description("A description, only when the label isn't enough."),
        )
        .row(
            SettingRow::new(
                "Volume",
                field_slot(PercentSlider::new(
                    "design-card-slider",
                    "Volume",
                    level,
                    set_level,
                )),
            )
            .description("A changed slider gets a reset button.")
            .reset("design-card-reset", level != 100, move |_, cx| {
                reset_level(100, cx);
            }),
        );
    vec![
        Example::new("Card").child(card).into_any_element(),
        Example::new("Navigation")
            .child(navigation(window, cx))
            .into_any_element(),
        Example::new("Dropzone")
            .child(Dropzone::new(
                "design-dropzone",
                "Drop files here",
                "Nothing is uploaded.",
                Button::new("design-choose", "Choose files").on_click(says("Choose files clicked")),
            ))
            .into_any_element(),
        dialog(window, cx),
    ]
}

fn navigation(window: &mut Window, cx: &mut App) -> Div {
    let (page, set_page) = held("design-nav", 0_usize, window, cx);
    let glide = Glide::new();
    let pages = [
        (IconName::Palette, "Appearance"),
        (IconName::Mic, "Voice & audio"),
    ];
    let mut items: Vec<_> = pages
        .into_iter()
        .enumerate()
        .map(|(index, (icon, label))| {
            let set_page = set_page.clone();
            NavItem::new(("design-nav", index), icon, label)
                .active((page == index).then(|| glide.clone()))
                .on_click(move |_, _, cx| set_page(index, cx))
                .into_any_element()
        })
        .collect();
    items.push(
        NavItem::new("design-nav-danger", IconName::LogOut, "Sign out")
            .tone(Tone::Danger)
            .on_click(says("Sign out clicked"))
            .into_any_element(),
    );
    let radius = Tokens::get(cx).radius(Radius::Control);
    div().w(px(230.)).child(glide.track(
        v_flex().gap(px(2.)),
        "design-nav-glide",
        Some(page),
        radius,
        cx,
        items,
    ))
}

fn dialog(window: &mut Window, cx: &mut App) -> AnyElement {
    let shown = window.use_keyed_state("design-dialog", cx, |_, _| None::<Shown>);
    let open = {
        let shown = shown.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let focus = cx.focus_handle();
            let before = window.focused(cx);
            window.focus(&focus, cx);
            shown.update(cx, |shown, cx| {
                *shown = Some(Shown {
                    focus,
                    before,
                    open: true,
                });
                cx.notify();
            });
        }
    };
    let close = {
        let shown = shown.clone();
        move |window: &mut Window, cx: &mut App| {
            let before = shown.update(cx, |shown, cx| {
                cx.notify();
                let shown = shown.as_mut()?;
                shown.open = false;
                shown.before.take()
            });
            if let Some(before) = before {
                window.focus(&before, cx);
            }
        }
    };
    let (focus, closing) = match shown.read(cx) {
        Some(shown) => (Some(shown.focus.clone()), !shown.open),
        None => (None, true),
    };
    let progress = motion::presence(
        "design-dialog-shown",
        !closing,
        motion::STANDARD,
        window,
        cx,
    );
    let overlay = focus.zip(progress).map(|(focus, progress)| {
        let (cancel, confirm) = (close.clone(), close.clone());
        let dialog = Dialog::new("design-dialog", "Delete Message", &focus, progress, close)
            .closing(closing)
            .description("Delete this message? Can't be undone.")
            .action(
                Button::new("design-dialog-cancel", "Cancel")
                    .on_click(move |_, window, cx| cancel(window, cx)),
            )
            .action(
                Button::new("design-dialog-confirm", "Delete")
                    .icon(IconName::Trash)
                    .danger()
                    .on_click(move |_, window, cx| confirm(window, cx)),
            );
        let viewport = window.viewport_size();
        let cover = div()
            .relative()
            .w(viewport.width)
            .h(viewport.height)
            .child(dialog);
        deferred(anchored().position(Point::default()).child(cover)).with_priority(2)
    });
    Example::new("Dialog")
        .note("Escape closes it, Tab stays inside.")
        .child(Button::new("design-dialog-open", "Open dialog").on_click(open))
        .children(overlay)
        .into_any_element()
}
