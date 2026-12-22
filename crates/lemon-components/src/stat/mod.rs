use std::collections::VecDeque;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use lemon_theme::tokens::{Radius, TextSize, Tokens};

const SPARK_HEIGHT: Pixels = px(28.);

pub fn mono(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}

pub fn stat_card(cx: &App) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .min_w_0()
        .p(px(10.))
        .gap(px(6.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
}

pub fn stat_header(title: &'static str, detail: impl Into<SharedString>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(6.))
        .child(
            div()
                .text_size(TextSize::Micro)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink_faint)
                .child(title),
        )
        .child(
            div()
                .truncate()
                .text_size(TextSize::Micro)
                .font_family(mono(cx))
                .text_color(t.ink_muted)
                .child(detail.into()),
        )
}

pub fn sparkline(
    samples: &VecDeque<f64>,
    slots: usize,
    scale_max: f64,
    color: fn(f64, &Tokens) -> Hsla,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let shown = samples.len().min(slots);
    let bar_r = px(2.);
    let empty_bar = t.ink.opacity(0.08);
    let scale_max = scale_max.max(f64::EPSILON);

    h_flex()
        .w_full()
        .h(SPARK_HEIGHT)
        .items_end()
        .gap(px(1.5))
        .children(
            (shown..slots).map(move |_| div().flex_1().h(px(2.)).rounded(bar_r).bg(empty_bar)),
        )
        .children(samples.iter().skip(samples.len() - shown).map(|&sample| {
            let ratio = (sample / scale_max).clamp(0.0, 1.0) as f32;
            div()
                .flex_1()
                .h(relative(ratio))
                .min_h(px(2.5))
                .rounded(bar_r)
                .bg(color(sample, t).opacity(0.85))
        }))
}
