use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::scrub_track::ScrubTrack;
use super::theater::{Stage, Theater};
use crate::media::player::{MediaPlayer, PlayerState, Sound};

const HEIGHT: Pixels = px(36.);
const BUTTON: Pixels = px(28.);
/// The gap between the clip's edges and the pill and corner button floating
/// over it.
const INSET: Pixels = px(8.);
/// The seek track's box: thin to see, tall enough to grab.
const SEEK_HEIGHT: Pixels = px(16.);
const VOLUME: Pixels = px(56.);
/// From this width the bottom pill has room for the elapsed time, and from
/// `ROOMY` for the length too.
const SNUG: Pixels = px(180.);
const ROOMY: Pixels = px(280.);

/// Controls floating over a watched clip: sound (mute and volume) in a
/// top-left pill, an optional "open in browser" disc in the top-right, and a
/// bottom pill with play, time, a seek track, and fullscreen. The bottom pill
/// keeps only the time that fits the clip's width so narrow portrait clips
/// retain a usable seek track.
#[derive(IntoElement)]
pub struct ClipControls {
    stage: Stage,
    fit: Fit,
    group: Option<SharedString>,
}

/// Says a clip failed, with a way out to the browser.
#[derive(IntoElement)]
pub struct ClipFailure {
    page: Option<SharedString>,
}

/// How much of the bottom bar fits across a clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    /// Play, seek and fullscreen.
    Tight,
    /// Adds the elapsed time.
    Snug,
    /// Adds the total length.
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
    /// Controls for a clip shown `width` wide.
    pub fn new(stage: Stage, width: Pixels) -> Self {
        Self {
            stage,
            fit: Fit::across(width),
            group: None,
        }
    }

    /// Shows the controls only while the pointer is over `group`.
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
        // leave the clip, so a held track keeps the controls up by itself.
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
        let time = self.fit.time(progress.position, duration);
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
            .child(control("mute", volume_icon(sound), move |cx| {
                mute.update(cx, |player, cx| player.toggle_muted(cx))
            }))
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
                if running {
                    IconName::Pause
                } else {
                    IconName::Play
                },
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
            .when_some(self.group.filter(|_| !holding), |this, group| {
                this.invisible().group_hover(group, |this| this.visible())
            })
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

/// The dark ringed pane the controls sit on, like the play button's disc, so
/// they read over a dark frame as well as a light one. Clicks on it stay off
/// the clip beneath.
fn glass() -> Div {
    div()
        .bg(black().opacity(0.6))
        .border_1()
        .border_color(white().opacity(0.14))
        .shadow_lg()
        .text_xs()
        .text_color(white())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// `glass` as a capsule floating just above the clip's bottom edge.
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
