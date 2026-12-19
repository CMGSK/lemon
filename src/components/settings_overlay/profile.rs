//! The Profile page: customization fields, locked until editing ships, beside
//! a preview of the card others see.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use super::layout::{matches_query, section};
use super::profile_preview::{self, OwnProfile, preview};
use crate::components::chat::Author;
use crate::design::tokens::{Radius, Tokens};

/// Below this the fields wrap under the preview instead of squeezing.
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
                .child(customization(user, cx)),
        )
        .child(
            v_flex()
                .w(profile_preview::WIDTH)
                .flex_none()
                .gap(px(8.))
                .child(caption("Preview", cx))
                .child(preview(user, own, cx)),
        );
    vec![notice(cx), columns.into_any_element()]
}

/// Says the fields are locked on purpose, so they don't read as broken.
fn notice(cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    h_flex()
        .w_full()
        .p(px(14.))
        .gap(px(12.))
        .items_start()
        .rounded(t.radius(Radius::Card))
        .bg(t.accent_wash)
        .shadow(vec![t.edge()])
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded(t.radius(Radius::Control))
                .bg(t.accent.opacity(0.18))
                .text_color(t.accent_text)
                .child(Icon::new(IconName::Pencil).size(px(15.))),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.ink)
                        .child("Profile editing is on its way"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(t.ink_muted)
                        .child(
                            "Customization is turned off on purpose for now and \
                             will arrive in a future update. The preview shows \
                             how others see you today.",
                        ),
                ),
        )
        .into_any_element()
}

fn customization(user: &Author, cx: &App) -> AnyElement {
    let rows = vec![
        field(
            "Display name",
            None,
            locked_input(Some(user.name.clone()), "", cx),
            cx,
        ),
        field(
            "Pronouns",
            None,
            locked_input(None, "Add your pronouns", cx),
            cx,
        ),
        field(
            "Avatar",
            Some("A square image, shown wherever you appear."),
            h_flex()
                .gap(px(8.))
                .child(locked_button("Change avatar", IconName::Image, cx))
                .child(locked_button("Remove", IconName::Trash, cx)),
            cx,
        ),
        field(
            "Banner",
            Some("The image or color across the top of your card."),
            locked_button("Change banner", IconName::Palette, cx),
            cx,
        ),
        field(
            "About me",
            None,
            locked_input(None, "Tell people a little about yourself", cx).h(px(76.)),
            cx,
        ),
    ];
    section(Some("Profile customization"), rows, cx)
}

/// A label over its control, for a column too narrow for side-by-side rows.
fn field(
    label: &'static str,
    description: Option<&'static str>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = Tokens::get(cx);
    v_flex()
        .w_full()
        .px(px(18.))
        .py(px(14.))
        .gap(px(8.))
        .child(
            v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.ink)
                        .child(label),
                )
                .children(description.map(|text| {
                    div()
                        .text_size(px(12.5))
                        .text_color(t.ink_muted)
                        .child(text)
                })),
        )
        .child(control)
        .into_any_element()
}

/// An input that shows its value but takes no typing yet.
fn locked_input(value: Option<SharedString>, placeholder: &'static str, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let (text, color) = match value {
        Some(value) => (value, t.ink_muted),
        None => (placeholder.into(), t.ink_faint),
    };
    h_flex()
        .w_full()
        .min_h(px(34.))
        .px(px(12.))
        .py(px(8.))
        .gap(px(8.))
        .items_start()
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .opacity(0.7)
        .cursor_not_allowed()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(color)
                .child(text),
        )
        .child(
            Icon::new(IconName::Lock)
                .size(px(12.))
                .mt(px(3.))
                .flex_none()
                .text_color(t.ink_faint),
        )
}

/// A button that is drawn but does nothing yet.
fn locked_button(label: &'static str, icon: IconName, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .h(px(30.))
        .px(px(12.))
        .gap(px(6.))
        .items_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.hover)
        .shadow(vec![t.edge()])
        .opacity(0.6)
        .cursor_not_allowed()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.ink_muted)
        .child(Icon::new(icon).size(px(13.)))
        .child(label)
}

fn caption(label: &'static str, cx: &App) -> impl IntoElement {
    div()
        .px(px(4.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_faint)
        .child(label)
}
