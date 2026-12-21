use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::example::Example;
use super::group::Group;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

pub(super) const GROUP: Group = Group {
    title: "Text, colors and corners",
    terms: &["font", "typography", "palette", "radius", "theme", "token"],
    examples,
};

fn examples(_: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let t = Tokens::get(cx);
    let surfaces = [
        ("Window", t.window),
        ("Sheet", t.sheet),
        ("Raised", t.raised),
        ("Capsule", t.capsule),
        ("Well", t.well),
        ("Hover", t.hover),
    ];
    let inks = [
        ("Ink", t.ink),
        ("Muted", t.ink_muted),
        ("Faint", t.ink_faint),
        ("Accent", t.accent),
        ("Accent text", t.accent_text),
        ("Link", t.link),
        ("Online", t.online),
        ("Idle", t.idle),
        ("Danger", t.danger),
    ];
    let corners = [
        ("Chip", Radius::Chip),
        ("Control", Radius::Control),
        ("Card", Radius::Card),
        ("Sheet", Radius::Sheet),
    ];
    vec![
        Example::new("Text sizes")
            .stacked()
            .children(TextSize::ALL.map(|size| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(28.))
                            .text_size(TextSize::Caption)
                            .text_color(t.ink_faint)
                            .child(f32::from(size.px()).to_string()),
                    )
                    .child(
                        div()
                            .text_size(size)
                            .text_color(t.ink)
                            .child(format!("{size:?}")),
                    )
            }))
            .into_any_element(),
        Example::new("Surfaces")
            .children(surfaces.map(|(name, color)| swatch(name, color, t)))
            .into_any_element(),
        Example::new("Text and state colors")
            .children(inks.map(|(name, color)| swatch(name, color, t)))
            .into_any_element(),
        Example::new("Corners")
            .children(corners.map(|(name, radius)| {
                captioned(
                    name,
                    div()
                        .size(px(56.))
                        .rounded(t.radius(radius))
                        .bg(t.capsule)
                        .shadow(t.capsule_shadow()),
                    t,
                )
            }))
            .into_any_element(),
    ]
}

fn swatch(name: &'static str, color: Hsla, t: &Tokens) -> Div {
    let chip = div()
        .w(px(64.))
        .h(px(40.))
        .rounded(t.radius(Radius::Control))
        .bg(color)
        .shadow(vec![t.edge()]);
    captioned(name, chip, t)
}

fn captioned(name: &'static str, sample: Div, t: &Tokens) -> Div {
    v_flex().w(px(72.)).gap(px(6.)).child(sample).child(
        div()
            .text_size(TextSize::Caption)
            .text_color(t.ink_muted)
            .child(name),
    )
}
