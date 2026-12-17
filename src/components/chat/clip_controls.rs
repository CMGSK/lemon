use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::scrub_track::ScrubTrack;
use super::theater::{Stage, Theater};
use crate::media_player::{MediaPlayer, PlayerState, Sound};

const HEIGHT: Pixels = px(36.);
const BUTTON: Pixels = px(28.);
/// The seek track's row: thin to see, tall enough to grab.
const SEEK_HEIGHT: Pixels = px(16.);
const VOLUME: Pixels = px(56.);

/// The strip along a watched clip's bottom edge: a seek track over play,
/// sound, time, fullscreen and a way out to the browser.
#[derive(IntoElement)]
pub struct ClipControls {
    stage: Stage,
    group: Option<SharedString>,
}

/// Says a clip failed, with a way out to the browser.
#[derive(IntoElement)]
pub struct ClipFailure {
    page: Option<SharedString>,
}

impl ClipControls {
    pub fn new(stage: Stage) -> Self {
        Self { stage, group: None }
    }

    /// Shows the bar only while the pointer is over `group`.
    pub fn on_hover_of(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }
}

impl ClipFailure {
    pub fn new(page: Option<SharedString>) -> Self {
        Self { page }
    }
}

impl RenderOnce for ClipControls {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // GPUI drops hover styles while the pointer is held, and a drag may
        // leave the clip, so a held track keeps the bar up by itself.
        let held = window.use_keyed_state(
            ElementId::NamedInteger("clip-held".into(), self.stage.player.entity_id().as_u64()),
            cx,
            |_, _| false,
        );
        let holding = *held.read(cx);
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
        let time = format!("{} / {}", clock(progress.position), clock(duration));
        let loudness = if sound.muted { 0. } else { sound.level };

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
        let controls = row()
            .child(control(
                "toggle",
                if running {
                    IconName::Pause
                } else {
                    IconName::Play
                },
                move |cx| toggle.update(cx, |player, cx| player.toggle(cx)),
            ))
            .child(control("mute", volume_icon(sound), move |cx| {
                mute.update(cx, |player, cx| player.toggle_muted(cx))
            }))
            .child(div().flex_none().w(VOLUME).h_full().mx_1().child(track(
                "volume",
                &self.stage.player,
                &held,
                loudness,
                |player, level, cx| player.set_level(level, cx),
                |_, _, _| {},
            )))
            .child(
                div()
                    .flex_none()
                    .ml_2()
                    .text_color(white().opacity(0.85))
                    .child(time),
            )
            .child(div().flex_1())
            .child(fullscreen(self.stage.clone(), cx))
            .when_some(self.stage.page, |this, page| this.child(open(page)));

        panel()
            .when_some(self.group.filter(|_| !holding), |this, group| {
                this.invisible().group_hover(group, |this| this.visible())
            })
            .child(div().h(SEEK_HEIGHT).px_3().child(seek))
            .child(controls)
    }
}

impl RenderOnce for ClipFailure {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        panel().child(
            row()
                .text_color(white().opacity(0.7))
                .child(div().flex_1().pl_1().child("Can't play this video"))
                .when_some(self.page, |this, page| this.child(open(page))),
        )
    }
}

/// A shade rising from the clip's bottom edge, dark enough under the
/// controls to read them over any frame. Clicks on it stay off the clip
/// beneath.
fn panel() -> Div {
    v_flex()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .pt_4()
        .bg(linear_gradient(
            0.,
            linear_color_stop(black().opacity(0.75), 0.),
            linear_color_stop(black().opacity(0.), 1.),
        ))
        .text_xs()
        .text_color(white())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn row() -> Div {
    h_flex().h(HEIGHT).px_1p5().pb_1().gap_0p5()
}

fn control(
    id: &'static str,
    icon: IconName,
    on_click: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(BUTTON)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|this| this.bg(white().opacity(0.16)))
        .on_click(move |_, _, cx| on_click(cx))
        .child(Icon::new(icon).size_4().text_color(white()))
}

/// Fills the screen with the clip, or brings it back inline.
fn fullscreen(stage: Stage, cx: &App) -> Stateful<Div> {
    match Theater::stage(cx).is_some_and(|shown| shown.player == stage.player) {
        true => control("fullscreen", IconName::Minimize, Theater::leave),
        false => control("fullscreen", IconName::Maximize, move |cx| {
            Theater::enter(stage.clone(), cx)
        }),
    }
}

fn open(page: SharedString) -> Stateful<Div> {
    control("open", IconName::ExternalLink, move |cx| cx.open_url(&page))
}

/// A track that drives `player`, tells it of a press and its lift, and keeps
/// the bar up while it is held.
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

fn volume_icon(sound: Sound) -> IconName {
    match sound.audible() {
        false => IconName::VolumeX,
        true if sound.level < 0.5 => IconName::Volume1,
        true => IconName::Volume2,
    }
}

/// `m:ss`.
fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
