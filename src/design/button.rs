//! Raised capsule buttons shared across Lemon's controls.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, spinner::Spinner};
use gpui_kit::*;

use crate::design::surface::{capsule, plain_button, press_guard};
use crate::design::tokens::{Palette, Radius, Tokens};

/// A raised capsule button with a text label.
pub fn raised(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    raised_shell(id, cx).px(px(12.)).child(label.into())
}

/// A raised capsule button with a leading muted icon and text label.
pub fn raised_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let muted = Tokens::get(cx).ink_muted;
    raised_shell(id, cx)
        .px(px(11.))
        .gap(px(6.))
        .child(Icon::new(icon).size(px(13.)).text_color(muted))
        .child(label.into())
}

/// A raised accent-filled primary action button.
pub fn primary(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    primary_shell(id, cx).px(px(14.)).child(label.into())
}

/// A raised accent-filled primary action button in a non-interactive loading
/// state with a leading spinner.
pub fn primary_busy(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    h_flex()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px(px(14.))
        .gap(px(8.))
        .items_center()
        .justify_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.accent)
        .shadow(primary_shadow(t))
        .opacity(0.8)
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.accent_ink)
        .child(Spinner::new().small().color(t.accent_ink))
        .child(label.into())
}

/// A raised accent-filled primary action button with a leading icon.
pub fn primary_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    primary_shell(id, cx)
        .px(px(14.))
        .gap(px(6.))
        .child(Icon::new(icon).size(px(14.)))
        .child(label.into())
}

/// A raised capsule tinted with a semantic color (e.g. danger or online),
/// with a leading icon and text label.
pub fn tinted_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    color: Hsla,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let fill = color.opacity(0.14);
    let hover = color.opacity(0.22);
    press_guard(
        h_flex()
            .id(id)
            .flex_none()
            .h(px(30.))
            .px(px(11.))
            .gap(px(6.))
            .items_center()
            .justify_center()
            .rounded(t.radius(Radius::Control))
            .bg(fill)
            .shadow(t.capsule_shadow())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(|s| s.opacity(0.8))
            .child(Icon::new(icon).size(px(13.)))
            .child(label.into()),
    )
}

/// An icon tile with no hover style yet, for callers that set their own.
pub fn plain_tile(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    capsule(plain_button(id, icon, cx), cx)
        .flex_none()
        .rounded(Tokens::get(cx).radius(Radius::Control))
}

/// A raised square icon tile (e.g. voice call quick controls).
pub fn icon_tile(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover_bg, ink) = (t.capsule.blend(t.hover), t.ink);
    plain_tile(id, icon, cx).hover(move |s| s.bg(hover_bg).text_color(ink))
}

fn raised_shell(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (ink, hover_bg) = (t.ink, t.capsule.blend(t.hover));
    press_guard(capsule(
        h_flex()
            .id(id)
            .flex_none()
            .h(px(30.))
            .items_center()
            .justify_center()
            .rounded(t.radius(Radius::Control))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.8)),
        cx,
    ))
}

fn primary_shell(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    press_guard(
        h_flex()
            .id(id)
            .flex_none()
            .h(px(30.))
            .items_center()
            .justify_center()
            .rounded(t.radius(Radius::Control))
            .bg(t.accent)
            .shadow(primary_shadow(t))
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.accent_ink)
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.8)),
    )
}

/// Raised bevel + drop shadow calibrated for bright accent fills, where the
/// subtle dark-surface `capsule_shadow` top bevel would otherwise vanish.
fn primary_shadow(t: &Tokens) -> Vec<BoxShadow> {
    if t.look.palette == Palette::Lemon {
        return t.capsule_shadow();
    }
    vec![
        BoxShadow {
            color: white().opacity(0.36),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: black().opacity(0.18),
            offset: point(px(0.), px(-1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: black().opacity(if t.is_dark() { 0.28 } else { 0.14 }),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}
