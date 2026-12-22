use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::PerfHud;
use super::pacing::{Display, LATE, Pacing, RECENT};
use super::report::{NOTHING, spread};
use super::slow_moments::{SlowMoment, SlowMoments};
use super::usage::Usage;
use lemon_components::badge::Badge;
use lemon_components::button::IconButton;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_components::stat::{mono, sparkline, stat_card, stat_header};
use lemon_theme::surface::raised;
use lemon_theme::tokens::{TextSize, Tokens};

const WIDTH: Pixels = px(380.);
const COLUMN: Pixels = px(68.);
const GRAPH_HEIGHT: Pixels = px(44.);
const GRAPH_REFRESHES: f64 = 4.;
const MOMENTS_SHOWN: usize = 3;

impl PerfHud {
    pub(super) fn card(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let body = v_flex()
            .id("perf-hud-body")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(14.))
            .gap(px(10.))
            .child(self.header(cx))
            .when(!self.collapsed, |body| {
                let display = self.pacing.current();
                body.child(
                    v_flex()
                        .gap(px(6.))
                        .child(graph(&self.pacing, cx))
                        .children(display.map(|display| timings(display, cx)))
                        .children(display.map(|display| late_frames(display, cx)))
                        .children(usage(&self.usage, cx))
                        .child(slow_moments(&self.slow, cx)),
                )
            });
        raised(cx)
            .id("perf-hud")
            .occlude()
            .flex()
            .flex_col()
            .w(WIDTH)
            .max_h_full()
            .overflow_hidden()
            .text_color(t.ink)
            .child(SmoothScroll::new("perf-hud-smooth", &self.scroll, body))
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let display = self.pacing.current();
        let (fps, color) = match self.pacing.fps() {
            Some(fps) => {
                let refreshes = display
                    .and_then(Display::hertz)
                    .map_or(1., |hertz| hertz / fps);
                (format!("{fps:.0} FPS"), pace_color(refreshes, t))
            }
            None => ("Idle".to_owned(), t.ink_muted),
        };
        let (toggle_icon, toggle_label) = if self.collapsed {
            (IconName::ChevronUp, "Show details")
        } else {
            (IconName::ChevronDown, "Hide details")
        };
        let buttons = h_flex()
            .flex_none()
            .gap(px(4.))
            .child(
                IconButton::new("perf-hud-save", IconName::Download, "Save report")
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.save_report(window, cx))),
            )
            .child(
                IconButton::new("perf-hud-reset", IconName::RotateCcw, "Start over")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
            .child(
                IconButton::new("perf-hud-toggle", toggle_icon, toggle_label)
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.collapsed = !this.collapsed;
                        cx.notify();
                    })),
            );
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_family(mono(cx))
                            .text_size(TextSize::Heading)
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(fps),
                    )
                    .children(
                        display
                            .and_then(Display::hertz)
                            .map(|hertz| Badge::key(format!("{hertz:.0} Hz"))),
                    ),
            )
            .child(buttons)
    }
}

fn graph(pacing: &Pacing, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let refresh = pacing.current().map_or_else(String::new, |display| {
        format!(
            "line: one refresh, {:.1} ms",
            display.budget().as_secs_f64() * 1e3
        )
    });
    let line = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(relative((1. / GRAPH_REFRESHES) as f32))
        .h(px(1.))
        .bg(t.ink.opacity(0.25));
    let bars = sparkline(pacing.recent(), RECENT, GRAPH_REFRESHES, pace_color, cx).h(GRAPH_HEIGHT);
    stat_card(cx)
        .child(stat_header("Slowest recent frames", refresh, cx))
        .child(div().relative().child(bars).child(line))
}

fn timings(display: &Display, cx: &App) -> Div {
    let rows = display.timings().map(|(label, times)| {
        let values = spread(times).unwrap_or([NOTHING; 3].map(str::to_owned));
        (label, values)
    });
    table(
        "Frame times",
        ["Typical", "95 % under", "Slowest"],
        rows,
        cx,
    )
}

fn usage(usage: &Usage, cx: &App) -> Option<Div> {
    let mut rows = usage
        .readings()
        .map(|reading| {
            let now = reading.now.unwrap_or_else(|| NOTHING.to_owned());
            (reading.label, [now, reading.average, reading.peak])
        })
        .peekable();
    rows.peek()?;
    Some(table("Lemon uses", ["Now", "Average", "Peak"], rows, cx))
}

fn late_frames(display: &Display, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let late = &display.late;
    let (total, moving) = (late.total(), display.moving());
    let share = total as f64 / moving.max(1) as f64 * 100.;
    let causes = || {
        late.causes()
            .into_iter()
            .zip([t.accent, t.danger, t.ink_muted])
    };
    let bar = h_flex()
        .w_full()
        .h(px(6.))
        .gap(px(2.))
        .rounded_full()
        .overflow_hidden()
        .when(total == 0, |bar| bar.bg(t.ink.opacity(0.08)))
        .children(
            causes()
                .filter(|((_, count), _)| *count > 0)
                .map(|((_, count), color)| {
                    div()
                        .h_full()
                        .min_w(px(3.))
                        .flex_basis(px(0.))
                        .flex_grow(count as f32)
                        .bg(color)
                }),
        );
    let legend = causes().map(|((label, count), color)| {
        h_flex()
            .items_center()
            .gap(px(5.))
            .child(div().size(px(6.)).rounded_full().bg(color))
            .child(div().text_color(t.ink_muted).child(label))
            .child(div().font_family(mono(cx)).child(count.to_string()))
    });
    stat_card(cx)
        .child(stat_header(
            "Late frames, by cause",
            format!("{total} of {moving} · {share:.1} %"),
            cx,
        ))
        .child(bar)
        .child(
            h_flex()
                .justify_between()
                .text_size(TextSize::Caption)
                .children(legend),
        )
}

fn slow_moments(slow: &SlowMoments, cx: &App) -> Div {
    let recent = slow.iter().rev().take(MOMENTS_SHOWN);
    stat_card(cx)
        .child(stat_header("Slow moments", slow.count().to_string(), cx))
        .children(recent.map(|moment| slow_row(moment, cx)))
}

fn slow_row(moment: &SlowMoment, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .gap(px(8.))
        .text_size(TextSize::Caption)
        .child(
            div()
                .w(px(52.))
                .flex_none()
                .font_family(mono(cx))
                .text_color(t.danger)
                .child(moment.took.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(moment.cause.clone()),
        )
        .child(
            div()
                .flex_none()
                .font_family(mono(cx))
                .text_color(t.ink_faint)
                .child(moment.at.clone()),
        )
}

fn table(
    title: &'static str,
    columns: [&'static str; 3],
    rows: impl IntoIterator<Item = (&'static str, [String; 3])>,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let cell = || div().w(COLUMN).flex_none().text_right();
    let header = h_flex()
        .text_size(TextSize::Micro)
        .text_color(t.ink_faint)
        .child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(columns.map(|column| cell().child(column)));
    let rows = rows.into_iter().map(|(label, values)| {
        h_flex()
            .text_size(TextSize::Caption)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.ink_muted)
                    .child(label),
            )
            .children(values.map(|value| cell().font_family(mono(cx)).child(value)))
    });
    stat_card(cx)
        .child(header)
        .child(v_flex().gap(px(2.)).children(rows))
}

fn pace_color(refreshes: f64, t: &Tokens) -> Hsla {
    if refreshes > 2. * LATE {
        t.danger
    } else if refreshes > LATE {
        t.idle
    } else {
        t.online
    }
}
