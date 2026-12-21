use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::layout::row;
use crate::runtime::RUNTIME;
use crate::settings::AppSettings;
use crate::voice::{DeafenHold, VoiceSwitches};
use lemon_theme::controls::button;
use lemon_theme::tokens::{Radius, Tokens};
use lemon_voice::{MicTest, MicTrace};

const DEVICE_GRACE: Duration = Duration::from_millis(900);
// Trail the newest frame a little so bursty delivery never starves the scroll.
const TRAIL_FRAMES: f64 = 3.;
const RESYNC_FRAMES: f64 = 12.;
const CATCH_UP_PER_SECOND: f64 = 3.;
const QUIET_PEAK: f32 = 0.002;
const NEAR_CLIP_PEAK: f32 = 0.98;
const LEVEL_WINDOW_SECONDS: f32 = 0.12;
// Voice bars settle to this opacity once they leave the playhead.
const VOICE_OPACITY: f32 = 0.72;
const REMOVED_OPACITY: f32 = 0.3;
const REMOVED_RATIO: f32 = 1.15;
const IDLE_OPACITY: f32 = 0.1;
const TICK_OPACITY: f32 = 0.16;
const BAR_STEP: f32 = 3.;
const BAR_WIDTH: f32 = 1.5;
// Bars glow at full strength for their first half second.
const FRESH_FRAMES: f32 = 25.;
const GLOW_FRAMES: f32 = 10.;
// Share of the width over which old bars fade out on the left.
const FADE_SPAN: f32 = 0.3;
const INSET_X: f32 = 12.;
const PLAYHEAD_SPACE: f32 = 14.;
const TICK_ZONE: f32 = 14.;
const MINOR_TICK_FRAMES: i64 = 10;
const MAJOR_TICK_FRAMES: i64 = 50;
// Below 1, quiet frames stay visible while loud ones still clearly stand out.
const LOUDNESS_CURVE: f32 = 0.6;
// Puts leveled speech at about two thirds of the height.
const LOUDNESS_SCALE: f32 = 2.;

pub(super) struct MicTestControl {
    session: Option<MicTest>,
    /// Keeps you deafened in a call so it neither hears the test nor plays over it.
    deafen: Option<DeafenHold>,
    unavailable_since: Option<Instant>,
    start_failed: bool,
    scroll: ScrollClock,
    _settings: Subscription,
    _release: Subscription,
}

impl MicTestControl {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            session: None,
            deafen: None,
            unavailable_since: None,
            start_failed: false,
            scroll: ScrollClock::default(),
            _settings: cx.observe_global::<AppSettings>(|this, cx| {
                if let Some(session) = &mut this.session {
                    session.apply_settings(&AppSettings::get(cx).audio);
                }
            }),
            _release: cx.on_release(|this, cx| this.undeafen(cx)),
        }
    }

    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        self.session = None;
        self.undeafen(cx);
        self.unavailable_since = None;
        self.start_failed = false;
        self.scroll = ScrollClock::default();
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() {
            self.stop(cx);
            return;
        }

        match MicTest::start(RUNTIME.handle(), AppSettings::get(cx).audio.clone()) {
            Ok(session) => {
                self.session = Some(session);
                self.deafen
                    .get_or_insert_with(|| VoiceSwitches::hold_deafened(cx));
                self.start_failed = false;
            }
            Err(error) => {
                eprintln!("voice: couldn't start microphone test: {error}");
                self.start_failed = true;
            }
        }
        cx.notify();
    }

    fn undeafen(&mut self, cx: &mut App) {
        if let Some(hold) = self.deafen.take() {
            hold.release(cx);
        }
    }
}

impl Render for MicTestControl {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let mut notice = self.start_failed.then_some("Couldn't start test");
        let mut live = None;
        let action = if let Some(session) = self.session.as_ref() {
            window.request_animation_frame();
            let (input_ready, output_ready) = session.devices_ready();
            if input_ready {
                live = session.trace().map(|trace| {
                    let playhead = self.scroll.advance(trace.newest, now);
                    (trace, playhead)
                });
            }
            if input_ready && output_ready {
                self.unavailable_since = None;
            } else if self
                .unavailable_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= DEVICE_GRACE
            {
                notice = Some(match (input_ready, output_ready) {
                    (false, false) => "Audio devices unavailable",
                    (false, true) => "Microphone unavailable",
                    _ => "Output device unavailable",
                });
            }
            button::raised("mic-test", "Stop test", cx)
        } else {
            button::primary_with_icon("mic-test", IconName::Mic, "Test mic", cx)
        };

        v_flex()
            .debug_selector(|| "mic-test-card".to_owned())
            .child(row(
                "Microphone test",
                Some(
                    "Use headphones to hear your mic with the current noise suppression settings.",
                ),
                action
                    .w(px(102.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                cx,
            ))
            .child(level_panel(live, notice, now, cx))
    }
}

/// Smooth playhead, in frames, so bars scroll at a steady pace even when the
/// audio worker delivers frames in bursts.
#[derive(Default)]
struct ScrollClock {
    last: Option<(f64, Instant)>,
}

impl ScrollClock {
    fn advance(&mut self, newest: i64, now: Instant) -> f64 {
        let target = newest as f64 - TRAIL_FRAMES;
        let position = match self.last {
            Some((position, at)) => {
                let elapsed = now.saturating_duration_since(at).as_secs_f64();
                let predicted = position + elapsed * MicTrace::FRAMES_PER_SECOND;
                let error = target - predicted;
                if error.abs() > RESYNC_FRAMES {
                    target
                } else {
                    let correction = error * (elapsed * CATCH_UP_PER_SECOND).min(1.);
                    (predicted + correction).min(newest as f64)
                }
            }
            None => target,
        };
        self.last = Some((position, now));
        position
    }
}

fn level_panel(
    live: Option<(MicTrace, f64)>,
    notice: Option<&'static str>,
    now: Instant,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let live_level = live
        .as_ref()
        .map_or(0., |(trace, _)| recent_level(trace, now));
    let colors = BarColors::new(t);
    v_flex()
        .px(px(18.))
        .pb(px(14.))
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .h(px(96.))
                .rounded(t.radius(Radius::Control))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(t.well, 0.),
                    linear_color_stop(t.well.blend(t.ink.opacity(0.035)), 1.),
                ))
                .shadow(vec![t.edge()])
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            paint_bars(
                                bounds,
                                live.as_ref().map(|(trace, playhead)| (trace, *playhead)),
                                live_level,
                                colors,
                                window,
                            );
                        },
                    )
                    .size_full(),
                ),
        )
        .child(
            h_flex()
                .h(px(18.))
                .gap(px(12.))
                .items_center()
                .child(legend(t))
                .children(notice.map(|notice| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .text_size(px(12.))
                        .text_color(t.danger)
                        .child(notice)
                })),
        )
}

/// Names the two bar colors, each with a hairline drawn the way the bars are.
fn legend(t: &Tokens) -> Div {
    let colors = BarColors::new(t);
    let entry = |color: Hsla, label: &'static str| {
        h_flex()
            .gap(px(6.))
            .items_center()
            .child(div().w(px(2.)).h(px(10.)).rounded_full().bg(color))
            .child(label)
    };
    h_flex()
        .flex_none()
        .gap(px(12.))
        .items_center()
        .text_size(px(11.))
        .text_color(t.ink_faint)
        .child(entry(colors.voice, "Your voice"))
        .child(entry(colors.removed, "Removed noise"))
}

/// Loudness over the last moment, from 0 to 1, for sizing the pen dot.
fn recent_level(trace: &MicTrace, now: Instant) -> f32 {
    let (mut power, mut weights) = (0., 0.);
    for frame in trace.frames.iter().rev().flatten() {
        let age = now
            .saturating_duration_since(frame.captured_at)
            .as_secs_f32();
        if age > LEVEL_WINDOW_SECONDS {
            break;
        }
        let weight = 1. - age / LEVEL_WINDOW_SECONDS;
        power += weight * frame.rms * frame.rms;
        weights += weight;
    }
    if weights <= 0. {
        return 0.;
    }
    eased(meter_fraction(amplitude_dbfs((power / weights).sqrt())))
}

fn amplitude_dbfs(amplitude: f32) -> f32 {
    if amplitude.is_finite() && amplitude > 1e-5 {
        (20. * amplitude.log10()).min(0.)
    } else {
        f32::NEG_INFINITY
    }
}

fn meter_fraction(dbfs: f32) -> f32 {
    ((dbfs + 60.) / 60.).clamp(0., 1.)
}

fn eased(level: f32) -> f32 {
    level * level * (3. - 2. * level)
}

/// Waveform colors, all taken from the theme. Built from opaque tokens with
/// explicit opacity, since `Hsla::blend` keeps the base color's alpha and
/// theme surfaces like `well` are translucent.
#[derive(Clone, Copy)]
struct BarColors {
    accent: Hsla,
    /// What you said, in the accent tuned to read on this surface.
    voice: Hsla,
    /// Sound noise suppression took out, in quiet neutral ink.
    removed: Hsla,
    idle: Hsla,
    tick: Hsla,
    danger: Hsla,
}

impl BarColors {
    fn new(t: &Tokens) -> Self {
        let opaque = |color: Hsla| Hsla { a: 1., ..color };
        Self {
            accent: opaque(t.accent),
            voice: opaque(t.accent_text),
            removed: opaque(t.ink).opacity(REMOVED_OPACITY),
            idle: opaque(t.ink).opacity(IDLE_OPACITY),
            tick: opaque(t.ink).opacity(TICK_OPACITY),
            danger: opaque(t.danger),
        }
    }
}

/// Scrolling hairline bars: what you said in the accent, and above and below
/// each bar, in faint ink, whatever noise suppression removed.
fn paint_bars(
    bounds: Bounds<Pixels>,
    live: Option<(&MicTrace, f64)>,
    live_level: f32,
    colors: BarColors,
    window: &mut Window,
) {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let span = width - INSET_X - PLAYHEAD_SPACE;
    let wave_height = height - TICK_ZONE;
    if span < 8. || wave_height < 16. {
        return;
    }
    // Whole device pixels per step and per bar put every bar on the same
    // subpixel phase, so gaps stay identical while the trace scrolls.
    let scale = window.scale_factor();
    let snap = |value: f32| (value * scale).round() / scale;
    let hairline = 1. / scale;
    let step = (BAR_STEP * scale).round().max(2.) / scale;
    let bar_width = (BAR_WIDTH * scale).floor().max(1.) / scale;
    let dot = bar_width / 2.;
    // Space between a bar and its removed tips.
    let gap = hairline;
    let radius = px(dot);
    let left = f32::from(bounds.origin.x) + INSET_X;
    let top = f32::from(bounds.origin.y);
    let mid_y = snap(top + wave_height * 0.5 + 3.);
    let half_height = wave_height * 0.5 - 8.;
    let tick_base = snap(top + height - 5.);
    let bar = |x: f32, half: f32| {
        let half = snap(half.max(dot));
        Bounds::new(
            point(px(snap(left + x - dot)), px(mid_y - half)),
            size(px(bar_width), px(2. * half)),
        )
    };
    // Old bars fade out on the left; new ones grow in over their first step.
    let fade = |x: f32| (x / (span * FADE_SPAN)).clamp(0., 1.);
    let entry = |x: f32| ((span + step - x) / step).clamp(0., 1.);

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let playhead = live.map_or(0., |(_, playhead)| playhead);
        paint_ticks(window, playhead, span, step, |x, tall| {
            let length = if tall { 6. } else { 3. };
            let tick = Bounds::new(
                point(px(snap(left + x)), px(tick_base - length)),
                size(px(hairline), px(length)),
            );
            (
                tick,
                colors.tick.opacity(fade(x) * if tall { 1. } else { 0.6 }),
            )
        });

        let Some((trace, playhead)) = live else {
            let mut x = span;
            while x >= 0. {
                window.paint_quad(
                    fill(bar(x, dot), colors.idle.opacity(fade(x))).corner_radii(radius),
                );
                x -= step;
            }
            return;
        };

        for (seq, frame) in trace.sequenced() {
            let behind = (playhead - seq as f64) as f32;
            let x = span - behind * step;
            if x < -bar_width || x > span + step {
                continue;
            }
            let (entry, alpha) = (entry(x), fade(x) * entry(x));
            let level = bar_height(frame.peak, frame.rms);
            let body = bar(x, half_height * level * entry);
            let kept_half = f32::from(body.size.height) / 2.;
            let raw_half = snap(half_height * bar_height(frame.raw_peak, frame.raw_rms) * entry);
            // Leave the leveler's gain ramp and soft limiter out: only a clear
            // cut shows as removed.
            if raw_half > kept_half * REMOVED_RATIO + gap + dot {
                let tip = |from: f32, to: f32| {
                    Bounds::new(
                        point(body.origin.x, px(from)),
                        size(body.size.width, px(to - from)),
                    )
                };
                for removed in [
                    tip(mid_y - raw_half, mid_y - kept_half - gap),
                    tip(mid_y + kept_half + gap, mid_y + raw_half),
                ] {
                    window.paint_quad(
                        fill(removed, colors.removed.opacity(alpha)).corner_radii(radius),
                    );
                }
            }
            let clipping = frame.peak >= NEAR_CLIP_PEAK;
            let fresh = (1. - behind / FRESH_FRAMES).clamp(0., 1.);
            let color = if clipping {
                colors.danger
            } else {
                colors.voice
            };
            let glow = (1. - behind / GLOW_FRAMES).clamp(0., 1.) * level;
            if glow > 0. {
                window.paint_drop_shadows(
                    body,
                    radius.into(),
                    &[
                        BoxShadow::new(px(0.), px(0.), color.opacity(0.6 * glow * alpha))
                            .blur_radius(px(5.)),
                    ],
                );
            }
            // Louder bars read brighter, which keeps busy stretches from
            // flattening into one block.
            let brightness = 0.45 + 0.55 * level.sqrt();
            let strength = VOICE_OPACITY + (1. - VOICE_OPACITY) * eased(fresh);
            window.paint_quad(
                fill(body, color.opacity(strength * alpha * brightness)).corner_radii(radius),
            );
        }

        let pen_x = snap(left + span + PLAYHEAD_SPACE * 0.5);
        window.paint_quad(fill(
            Bounds::new(
                point(px(pen_x - hairline / 2.), px(top + 8.)),
                size(px(hairline), px(tick_base - top - 8.)),
            ),
            colors.accent.opacity(0.35),
        ));
        let pen_radius = 2. + 2.5 * live_level;
        let pen = Bounds::centered_at(
            point(px(pen_x), px(mid_y)),
            size(px(2. * pen_radius), px(2. * pen_radius)),
        );
        window.paint_drop_shadows(
            pen,
            px(pen_radius).into(),
            &[BoxShadow::new(
                px(0.),
                px(0.),
                colors.accent.opacity(0.3 + 0.6 * live_level),
            )
            .blur_radius(px(10.))],
        );
        window.paint_quad(
            fill(pen, colors.accent.opacity(0.6 + 0.4 * live_level)).corner_radii(px(pen_radius)),
        );
    });
}

/// Time ruler along the bottom that scrolls with the bars: a short tick every
/// 200 ms and a tall one every second.
fn paint_ticks(
    window: &mut Window,
    playhead: f64,
    span: f32,
    step: f32,
    tick: impl Fn(f32, bool) -> (Bounds<Pixels>, Hsla),
) {
    let first = (playhead - f64::from(span / step)).floor() as i64;
    let first = first.div_euclid(MINOR_TICK_FRAMES) * MINOR_TICK_FRAMES;
    for seq in (first..=playhead.ceil() as i64).step_by(MINOR_TICK_FRAMES as usize) {
        let x = span - (playhead - seq as f64) as f32 * step;
        if !(0. ..=span).contains(&x) {
            continue;
        }
        let (bounds, color) = tick(x, seq.rem_euclid(MAJOR_TICK_FRAMES) == 0);
        window.paint_quad(fill(bounds, color));
    }
}

/// How tall a frame reads, from the geometric mean of its peak and RMS. Peak
/// alone blows a keyboard click up to full height next to speech that sounds
/// just as loud; RMS alone flattens speech into a smooth block.
fn bar_height(peak: f32, rms: f32) -> f32 {
    if peak <= QUIET_PEAK {
        return 0.;
    }
    ((peak * rms).sqrt() * LOUDNESS_SCALE)
        .min(1.)
        .powf(LOUDNESS_CURVE)
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::{
        AppSettings, BarColors, MicTestControl, MicTrace, REMOVED_OPACITY, ScrollClock,
        TRAIL_FRAMES, bar_height, recent_level,
    };
    use lemon_voice::MicMeterFrame;
    use std::time::{Duration, Instant};

    fn trace_with_peak(captured_at: Instant, peak: f32) -> MicTrace {
        let mut trace = MicTrace {
            frames: std::array::from_fn(|_| None),
            newest: 0,
        };
        *trace.frames.last_mut().unwrap() = Some(MicMeterFrame {
            captured_at,
            peak,
            raw_peak: peak,
            rms: peak * 0.3,
            raw_rms: peak * 0.3,
        });
        trace
    }

    #[test]
    fn scroll_keeps_a_steady_pace_when_frames_arrive_in_bursts() {
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        let mut previous = clock.advance(10, start);
        // Two frames land every 40 ms while the UI paints every 10 ms.
        for tick in 1..=200 {
            let newest = 10 + (tick / 4) * 2;
            let position = clock.advance(newest, start + Duration::from_millis(tick as u64 * 10));
            let moved = position - previous;
            assert!(
                (moved - 0.5).abs() < 0.1,
                "tick {tick} moved {moved} frames"
            );
            assert!(position <= newest as f64);
            previous = position;
        }
    }

    #[test]
    fn scroll_jumps_to_a_new_device_instead_of_crawling() {
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        clock.advance(500, start);
        let reset = clock.advance(0, start + Duration::from_millis(16));
        assert_eq!(reset, -TRAIL_FRAMES);
    }

    #[test]
    fn bars_follow_loudness_not_spikes() {
        let speech = bar_height(0.5, 0.15);
        assert_eq!(bar_height(0., 0.), 0.);
        assert_eq!(bar_height(0.001, 0.0005), 0.);
        assert!((0.6..0.8).contains(&speech));
        // A keyboard click: a full-scale spike with little energy behind it.
        assert!((bar_height(1., 0.05) - speech).abs() < 0.15);
        assert!(bar_height(0.05, 0.015) < speech / 2.);
        assert_eq!(bar_height(1., 0.7), 1.);
    }

    #[test]
    fn pen_follows_the_last_moment_of_sound() {
        let start = Instant::now();
        let trace = trace_with_peak(start, 0.3);
        assert!(recent_level(&trace, start) > 0.5);
        assert_eq!(recent_level(&trace, start + Duration::from_millis(200)), 0.);
        assert_eq!(recent_level(&trace_with_peak(start, 0.), start), 0.);
    }

    #[test]
    fn waveform_colors_are_solid_in_every_theme() {
        use lemon_theme::tokens::{
            AvatarShape, DarkTheme, LightTheme, Look, Palette, Radius, Tokens,
        };
        let palettes = [
            DarkTheme::Default,
            DarkTheme::GruvboxHard,
            DarkTheme::GruvboxMedium,
            DarkTheme::GruvboxSoft,
        ]
        .map(Palette::Dark)
        .into_iter()
        .chain(
            [
                LightTheme::Default,
                LightTheme::GruvboxHard,
                LightTheme::GruvboxMedium,
                LightTheme::GruvboxSoft,
            ]
            .map(Palette::Light),
        )
        .chain([Palette::Lemon]);
        for palette in palettes {
            for glass in [false, true] {
                let colors = BarColors::new(&Tokens::new(Look {
                    palette,
                    glass,
                    corner_radius: Radius::DEFAULT_SCALE,
                    avatar_shape: AvatarShape::default(),
                }));
                assert_eq!(colors.voice.a, 1.);
                assert_eq!(colors.accent.a, 1.);
                assert_eq!(colors.removed.a, REMOVED_OPACITY);
            }
        }
    }

    #[gpui_kit::test]
    fn microphone_test_card_keeps_its_size_when_showing_a_warning(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let control = cx.new(MicTestControl::new);
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(control.clone(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let idle = cx.debug_bounds("mic-test-card").unwrap().size;

        control.update(cx, |control, cx| {
            control.start_failed = true;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(cx.debug_bounds("mic-test-card").unwrap().size, idle);
    }
}
