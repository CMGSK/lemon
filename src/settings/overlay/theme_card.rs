use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use super::theme_families::ThemeRef;
use crate::settings::AppSettings;
use lemon_components::button::IconButton;
use lemon_components::control::{Tone, focusable};
use lemon_theme::tokens::{Radius, TextSize, Tokens};

#[derive(IntoElement)]
pub(super) struct ThemeCard {
    pub index: usize,
    pub title: SharedString,
    pub theme: ThemeRef,
    pub swatches: [Hsla; 4],
    pub active: bool,
}

impl ThemeCard {
    fn render_preview(&self, cx: &App) -> Div {
        let t = Tokens::get(cx);
        let [window, sheet, ink, accent] = self.swatches;
        let sidebar = v_flex()
            .w(px(22.))
            .h_full()
            .flex_none()
            .pt(px(2.))
            .gap(px(4.))
            .child(bar(16., 5., accent))
            .child(bar(18., 3.5, ink.opacity(0.24)))
            .child(bar(13., 3.5, ink.opacity(0.16)));
        let message = |avatar: Hsla| {
            h_flex().gap(px(5.)).items_center().child(
                div()
                    .size(px(9.))
                    .flex_none()
                    .rounded(t.radius_within(Radius::Chip, 2.))
                    .bg(avatar),
            )
        };
        let chat = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(6.))
            .gap(px(6.))
            .justify_center()
            .rounded(t.radius(Radius::Chip))
            .bg(sheet)
            .child(
                message(accent).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(bar(36., 3.5, ink.opacity(0.65)))
                        .child(bar(58., 3., ink.opacity(0.24)).max_w_full()),
                ),
            )
            .child(message(ink.opacity(0.22)).child(bar(46., 3., ink.opacity(0.28)).max_w_full()));
        h_flex()
            .m(px(6.))
            .mb_0()
            .h(px(52.))
            .p(px(5.))
            .gap(px(5.))
            .rounded(t.radius(Radius::Chip))
            .bg(window)
            .border_1()
            .border_color(ink.opacity(0.08))
            .overflow_hidden()
            .child(sidebar)
            .child(chat)
    }

    fn render_footer(&self, group: SharedString, cx: &App) -> Div {
        let t = Tokens::get(cx);
        let (weight, color) = if self.active {
            (FontWeight::SEMIBOLD, t.ink)
        } else {
            (FontWeight::MEDIUM, t.ink_muted)
        };
        let check = self.active.then(|| {
            Icon::new(IconName::Check)
                .size(px(14.))
                .mr(px(5.))
                .text_color(t.accent)
        });
        h_flex()
            .w_full()
            .h(px(34.))
            .pl(px(9.))
            .pr(px(4.))
            .gap(px(6.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TextSize::Body)
                    .font_weight(weight)
                    .text_color(color)
                    .child(self.title.clone()),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .children(self.render_remove(group))
                    .children(check),
            )
    }

    fn render_remove(&self, group: SharedString) -> Option<IconButton> {
        let ThemeRef::Custom { id, .. } = &self.theme else {
            return None;
        };
        let id = id.clone();
        Some(
            IconButton::new(
                ("remove-theme", self.index),
                IconName::Trash,
                "Remove theme",
            )
            .small()
            .tone(Tone::Danger)
            .reveal_with(group)
            .on_click(move |_, _, cx| {
                AppSettings::update(cx, |s| s.remove_custom_theme(&id));
            }),
        )
    }
}

impl RenderOnce for ThemeCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let group: SharedString = format!("theme-card-{}", self.index).into();
        let preview = self.render_preview(cx);
        let footer = self.render_footer(group.clone(), cx);
        let t = Tokens::get(cx);
        let Self {
            index,
            title,
            theme,
            active,
            ..
        } = self;
        let card = v_flex()
            .id(("theme-card", index))
            .role(Role::RadioButton)
            .aria_label(title.clone())
            .aria_selected(active)
            .debug_selector(move || format!("theme-card-{title}"))
            .group(group)
            .min_w_0()
            .rounded(t.radius(Radius::Control))
            .border_1()
            .overflow_hidden()
            .cursor_pointer()
            .on_click(move |_, _, cx| AppSettings::update(cx, |s| theme.apply(s)))
            .child(preview)
            .child(footer);
        if active {
            let tint = t.accent.opacity(if t.is_dark() { 0.10 } else { 0.08 });
            return focusable(card, t.capsule_shadow(), t.accent_text)
                .bg(tint)
                .border_color(t.accent)
                .shadow(t.capsule_shadow());
        }
        let (hover, outline) = (t.hover, t.ink_faint.opacity(0.45));
        focusable(card, Vec::new(), t.accent_text)
            .bg(t.well)
            .border_color(t.hairline)
            .hover(move |card| card.bg(hover).border_color(outline))
    }
}

fn bar(width: f32, height: f32, color: Hsla) -> Div {
    div().w(px(width)).h(px(height)).rounded_full().bg(color)
}
