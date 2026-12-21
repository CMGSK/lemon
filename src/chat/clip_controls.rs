use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::scrub_track::ScrubTrack;
use super::theater::{Stage, Theater};
use crate::media::player::{MediaPlayer, PlayerState, Sound};
use lemon_components::control::{focusable, pressable};
use lemon_components::glyph::IconSwap;
use lemon_theme::motion;
use lemon_theme::tokens::TextSize;

const HEIGHT: Pixels = px(36.);
const BUTTON: Pixels = px(28.);
const INSET: Pixels = px(8.);
const SEEK_HEIGHT: Pixels = px(16.);
const VOLUME: Pixels = px(56.);
const SNUG: Pixels = px(180.);
const ROOMY: Pixels = px(280.);

#[derive(IntoElement)]
pub struct ClipControls {
    stage: Stage,
    fit: Fit,
    held: Entity<bool>,
    shown: f32,
}

#[derive(IntoElement)]
pub struct ClipFailure {
    page: Option<SharedString>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Tight,
    Snug,
    Roomy,
}

impl Fit {
    fn across(width: Pixels) -> Self {
        match width {
            width if width >= ROOMY => Fit::Roomy,
            width if width >= SNUG => Fit::Snug,
            _ => Fit::Tight,
        }
    }

    fn time(self, position: Duration, duration: Duration) -> Option<String> {
        match self {
            Fit::Tight => None,
            Fit::Snug => Some(clock(position)),
            Fit::Roomy => Some(format!("{} / {}", clock(position), clock(duration))),
        }
    }
}

impl ClipControls {
    pub fn new(stage: Stage, width: Pixels, held: Entity<bool>, shown: f32) -> Self {
        Self {
            stage,
            fit: Fit::across(width),
            held,
            shown,
        }
    }
}

impl ClipFailure {
    pub fn new(page: Option<SharedString>) -> Self {
        Self { page }
    }
}

impl RenderOnce for ClipControls {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let held = self.held;
        let player = self.stage.player.read(cx);
        let progress = player.state().progress().unwrap_or_default();
        let running = matches!(
            player.state(),
            PlayerState::Playing(_) | PlayerState::Loading(Some(_))
        );
        let sound = player.sound();
        let duration = progress.duration.unwrap_or_default();
        let filled = match duration.is_zero() {
            true => 0.,
            false => (progress.position.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.),
        };
        let time = self.fit.time(progress.position, duration);
        let loudness = if sound.muted { 0. } else { sound.level };

        let clip = self.stage.player.entity_id().as_u64();
        let mut swap = |name: &'static str, from, to, on| {
            let key = ElementId::NamedInteger(name.into(), clip);
            IconSwap::new(
                from,
                to,
                motion::ease(key, on, motion::QUICK, window, cx),
                px(16.),
            )
        };
        let play_or_pause = swap("clip-toggle", IconName::Play, IconName::Pause, running);
        let volume_or_none = swap(
            "clip-mute",
            loudness_icon(sound),
            IconName::VolumeX,
            !sound.audible(),
        );

        let toggle = self.stage.player.clone();
        let mute = self.stage.player.clone();
        let seek = track(
            "seek",
            &self.stage.player,
            &held,
            filled,
            |player, fraction, cx| player.seek(fraction, cx),
            |player, held, cx| player.hold_scrub(held, cx),
        );
        let volume = track(
            "volume",
            &self.stage.player,
            &held,
            loudness,
            |player, level, cx| player.set_level(level, cx),
            |_, _, _| {},
        );
        let sound_pill = glass()
            .h(HEIGHT)
            .min_w_0()
            .pl(px(3.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .child(control(
                "mute",
                if sound.audible() { "Mute" } else { "Unmute" },
                volume_or_none,
                move |cx| mute.update(cx, |player, cx| player.toggle_muted(cx)),
            ))
            .child(
                div()
                    .w(VOLUME)
                    .min_w(px(24.))
                    .h(SEEK_HEIGHT)
                    .ml_1()
                    .child(volume),
            );
        let top = div()
            .absolute()
            .top(INSET)
            .left(INSET)
            .right(INSET)
            .flex()
            .items_center()
            .justify_between()
            .gap(INSET)
            .child(sound_pill)
            .when_some(self.stage.page.clone(), |this, page| {
                this.child(
                    glass()
                        .size(HEIGHT)
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .child(open(page)),
                )
            });
        let bar = pill()
            .child(control(
                "toggle",
                if running { "Pause" } else { "Play" },
                play_or_pause,
                move |cx| toggle.update(cx, |player, cx| player.toggle(cx)),
            ))
            .when_some(time, |this, time| {
                this.child(
                    div()
                        .flex_none()
                        .px_1()
                        .text_color(white().opacity(0.85))
                        .child(time),
                )
            })
            .child(div().flex_1().min_w_0().h(SEEK_HEIGHT).mx_1p5().child(seek))
            .child(fullscreen(self.stage, cx));

        div()
            .absolute()
            .inset_0()
            .when(self.shown <= 0., |this| this.invisible())
            .opacity(self.shown)
            .child(top)
            .child(bar)
    }
}

impl RenderOnce for ClipFailure {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        pill()
            .text_color(white().opacity(0.7))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .child("Can't play this video"),
            )
            .when_some(self.page, |this, page| this.child(open(page)))
    }
}

fn glass() -> Div {
    div()
        .bg(black().opacity(0.6))
        .border_1()
        .border_color(white().opacity(0.14))
        .shadow_lg()
        .text_size(TextSize::Caption)
        .text_color(white())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn pill() -> Div {
    glass()
        .absolute()
        .bottom(INSET)
        .left(INSET)
        .right(INSET)
        .h(HEIGHT)
        .px(px(3.))
        .flex()
        .items_center()
        .gap_0p5()
        .rounded_full()
}

fn control(
    id: &'static str,
    label: &'static str,
    icon: impl IntoElement,
    on_click: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .size(BUTTON)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|this| this.bg(white().opacity(0.16)))
        .text_color(white())
        .child(icon);
    pressable(
        focusable(button, Vec::new(), white()),
        Some(Box::new(move |_, _, cx| on_click(cx))),
    )
}

fn glyph(icon: IconName) -> Icon {
    Icon::new(icon).size_4()
}

fn fullscreen(stage: Stage, cx: &App) -> Stateful<Div> {
    match Theater::stage(cx).is_some_and(|shown| shown.player == stage.player) {
        true => control(
            "fullscreen",
            "Leave full screen",
            glyph(IconName::Minimize),
            Theater::leave,
        ),
        false => control(
            "fullscreen",
            "Full screen",
            glyph(IconName::Maximize),
            move |cx| Theater::enter(stage.clone(), cx),
        ),
    }
}

fn open(page: SharedString) -> Stateful<Div> {
    control(
        "open",
        "Open in browser",
        glyph(IconName::ExternalLink),
        move |cx| cx.open_url(&page),
    )
}

fn track(
    name: &'static str,
    player: &Entity<MediaPlayer>,
    held: &Entity<bool>,
    filled: f32,
    on_scrub: impl Fn(&mut MediaPlayer, f32, &mut Context<MediaPlayer>) + 'static,
    on_hold: impl Fn(&mut MediaPlayer, bool, &mut Context<MediaPlayer>) + 'static,
) -> ScrubTrack {
    let id = ElementId::NamedInteger(name.into(), player.entity_id().as_u64());
    let (scrubbed, held_by, held) = (player.clone(), player.clone(), held.clone());
    ScrubTrack::new(
        id,
        filled,
        move |fraction, _, cx| scrubbed.update(cx, |player, cx| on_scrub(player, fraction, cx)),
        move |hold, _, cx| {
            held_by.update(cx, |player, cx| on_hold(player, hold, cx));
            held.update(cx, |held, cx| {
                *held = hold;
                cx.notify();
            })
        },
    )
}

fn loudness_icon(sound: Sound) -> IconName {
    if sound.level < 0.5 {
        IconName::Volume1
    } else {
        IconName::Volume2
    }
}

fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::px;

    use super::Fit;

    #[test]
    fn a_narrow_clip_keeps_only_what_fits() {
        let (at, length) = (Duration::from_secs(1), Duration::from_secs(144));
        assert_eq!(Fit::across(px(150.)).time(at, length), None);
        assert_eq!(
            Fit::across(px(190.)).time(at, length).as_deref(),
            Some("0:01")
        );
        assert_eq!(
            Fit::across(px(280.)).time(at, length).as_deref(),
            Some("0:01 / 2:24")
        );
    }
}
