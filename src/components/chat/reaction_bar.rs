//! The reactions under a message: a chip per emoji with its count, and a
//! button to add another. A chip springs in, jellies when its count rises
//! and dips when it falls, its count rolls to the new number, and a chip
//! that drops to nothing shrinks away. Your own reaction also bursts sparks
//! and a ring, and sweeps the accent tint in.

use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::reactions::{Bump, Chip, LEAVE, Leaving, Reactions};
use crate::components::emoji_glyph::EmojiGlyph;
use crate::components::react_actions::ReactActions;
use crate::design::motion;
use crate::design::surface::{Tip as _, press_guard};
use crate::design::tokens::Tokens;
use fluxer_client::Media;
use fluxer_model::ReactionEmoji;

pub(in crate::components) const CHIP_HEIGHT: Pixels = px(26.);
pub(in crate::components) const GLYPH: Pixels = px(16.);
const COUNT_LINE: Pixels = px(16.);
const GAP: Pixels = px(4.);
/// The emoji's center within a chip, where sparks fly from.
const GLYPH_CENTER: (f32, f32) = (16., 12.);
/// How long a chip's spring and its count's roll take.
const POP: Duration = Duration::from_millis(620);
/// How long your own reaction's sparks and ring take.
const BURST: Duration = Duration::from_millis(560);
/// How long your tint takes to sweep in or out.
const TINT: Duration = Duration::from_millis(240);
const SPARKS: usize = 8;
/// The most the emoji grows past its size, which it rasterizes for up front.
const HEADROOM: f32 = 1.6;

#[derive(IntoElement)]
pub struct ReactionBar {
    reactions: Reactions,
    actions: Option<ReactActions>,
    media: Option<Media>,
}

impl ReactionBar {
    pub fn new(reactions: Reactions) -> Self {
        Self {
            reactions,
            actions: None,
            media: None,
        }
    }

    /// Makes the chips toggle and the add button open the picker.
    pub fn actions(mut self, actions: Option<ReactActions>) -> Self {
        self.actions = actions;
        self
    }

    /// Where custom emoji pictures come from.
    pub fn media(mut self, media: Option<Media>) -> Self {
        self.media = media;
        self
    }
}

impl RenderOnce for ReactionBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let media = self.media.as_ref();
        let mut chips: Vec<AnyElement> = self
            .reactions
            .chips()
            .iter()
            .enumerate()
            .map(|(index, chip)| {
                let pose = Pose::of(chip, window, cx);
                render_chip(("reaction", index), chip, pose, &self.actions, media, cx)
            })
            .collect();
        for (index, leaving) in self.reactions.leaving().enumerate() {
            let at = leaving.slot.min(chips.len());
            chips.insert(at, render_leaving(index, leaving, media, window, cx));
        }
        h_flex()
            .flex_wrap()
            .gap(GAP)
            .pt(px(4.))
            .children(chips)
            .when_some(self.actions, |bar, actions| {
                bar.child(add_button(actions, cx))
            })
    }
}

/// How a chip looks at this frame.
struct Pose {
    /// The emoji's size against its rest.
    scale: f32,
    opacity: f32,
    /// How far toward your accent tint the chip is, 0 to 1.
    tint: f32,
    /// The count before the change, and how far it has rolled to the new one.
    roll: Option<(u32, f32)>,
    /// How far your reaction's sparks and ring have flown, 0 to 1.
    burst: Option<f32>,
}

impl Pose {
    fn rest(chip: &Chip) -> Self {
        Self {
            scale: 1.,
            opacity: 1.,
            tint: if chip.me { 1. } else { 0. },
            roll: None,
            burst: None,
        }
    }

    fn of(chip: &Chip, window: &mut Window, cx: &App) -> Self {
        let Some(Bump {
            at,
            rose,
            fresh,
            mine,
        }) = chip.bump
        else {
            return Self::rest(chip);
        };
        if at.elapsed() >= POP.max(BURST) {
            return Self::rest(chip);
        }
        let t = motion::progress(at, POP, window, cx);
        let ease = 1. - (1. - t).powi(3);
        let mut pose = Self::rest(chip);
        // Yours springs further, so your own reaction lands with more weight.
        let (overshoot, jelly) = if mine { (0.45, 0.6) } else { (0.25, 0.35) };
        pose.scale = if fresh {
            spring_in(t, overshoot)
        } else if rose {
            1. + jelly * (-4. * t).exp() * (4. * PI * t).sin()
        } else {
            1. - 0.28 * (-3. * t).exp() * (3. * PI * t).sin()
        };
        if fresh {
            pose.opacity = (t * 4.).min(1.);
        } else {
            let before = if rose { chip.count - 1 } else { chip.count + 1 };
            pose.roll = Some((before, ease));
        }
        if mine {
            let sweep = motion::since(at, TINT, window, cx);
            pose.tint = if rose { sweep } else { 1. - sweep };
            if rose {
                pose.burst = Some(motion::progress(at, BURST, window, cx)).filter(|b| *b < 1.);
            }
        }
        pose
    }
}

/// A damped spring from 0 to 1 that overshoots by about `overshoot` once,
/// wobbles back and settles by `t` = 1.
fn spring_in(t: f32, overshoot: f32) -> f32 {
    let wobble = 3.5 * PI;
    let damping = -overshoot.ln() * wobble / PI;
    1. - (-damping * t).exp() * (wobble * t).cos()
}

fn render_chip(
    id: impl Into<ElementId>,
    chip: &Chip,
    pose: Pose,
    actions: &Option<ReactActions>,
    media: Option<&Media>,
    cx: &App,
) -> AnyElement {
    let t = Tokens::get(cx);
    let (accent, tint) = (t.accent, pose.tint);
    let fill = motion::mix(t.capsule, accent.opacity(0.16), tint);
    let hover_fill = if chip.me {
        accent.opacity(0.24)
    } else {
        t.capsule.blend(t.hover)
    };
    let ring = accent.opacity(0.55 * tint);
    let count_ink = motion::mix(t.ink_muted, t.accent_text, tint);
    let picture = media.and_then(|media| media.emoji(&chip.emoji));
    h_flex()
        .id(id)
        .relative()
        .flex_none()
        .h(CHIP_HEIGHT)
        .pl(px(8.))
        .pr(px(10.))
        .gap(px(6.))
        .items_center()
        .rounded(t.pill(CHIP_HEIGHT))
        .bg(fill)
        .shadow(t.capsule_shadow())
        .border_1()
        .border_color(ring)
        .opacity(pose.opacity)
        .tip(label(&chip.emoji))
        .child(
            EmojiGlyph::new(chip.emoji.name.clone(), GLYPH)
                .picture(picture)
                .scale(pose.scale.max(0.))
                .headroom(HEADROOM),
        )
        .child(render_count(chip.count, pose.roll, count_ink))
        .when_some(pose.burst, |chip_el, burst| {
            chip_el
                .child(render_ring(burst, t))
                .children(render_sparks(burst, t))
        })
        .when_some(actions.clone(), |chip_el, actions| {
            let emoji = chip.emoji.clone();
            press_guard(chip_el)
                .cursor_pointer()
                .hover(move |el| el.bg(hover_fill))
                .active(|el| el.opacity(0.85))
                .on_click(move |_, window, cx| actions.toggle(emoji.clone(), window, cx))
        })
        .into_any_element()
}

/// A chip that dropped to nothing: it fades, its emoji shrinks and its place
/// closes up, so its neighbours slide over instead of jumping.
fn render_leaving(
    index: usize,
    leaving: &Leaving,
    media: Option<&Media>,
    window: &mut Window,
    cx: &App,
) -> AnyElement {
    let p = motion::since(leaving.at, LEAVE, window, cx);
    let pose = Pose {
        scale: 1. - 0.7 * p,
        opacity: (1. - p * 1.4).max(0.),
        tint: if leaving.chip.me { 1. - p } else { 0. },
        roll: None,
        burst: None,
    };
    let digits = leaving.chip.count.to_string().len() as f32;
    let width = px(44. + 7.5 * digits);
    div()
        .flex_none()
        .w(width * (1. - p))
        // Closes the gap after it too, so the row ends where it will rest.
        .mr(-GAP * p)
        .h(CHIP_HEIGHT)
        .overflow_hidden()
        .child(render_chip(
            ("reaction-leaving", index),
            &leaving.chip,
            pose,
            &None,
            media,
            cx,
        ))
        .into_any_element()
}

/// A ring that swells off your chip and fades.
fn render_ring(burst: f32, t: &Tokens) -> impl IntoElement {
    let p = (burst / 0.75).min(1.);
    let spread = px(7. * (1. - (1. - p).powi(2)));
    div()
        .absolute()
        .top(-spread - px(1.))
        .bottom(-spread - px(1.))
        .left(-spread - px(1.))
        .right(-spread - px(1.))
        .rounded(t.pill(CHIP_HEIGHT) + spread)
        .border_2()
        .border_color(t.accent.opacity(0.5 * (1. - p)))
}

/// Sparks that fly out from your emoji and burn out.
fn render_sparks(burst: f32, t: &Tokens) -> Vec<AnyElement> {
    let travel = 1. - (1. - burst).powi(3);
    let (cx, cy) = GLYPH_CENTER;
    (0..SPARKS)
        .map(|index| {
            // Alternate long and short sparks, tilted off the axes.
            let long = index % 2 == 0;
            let angle = index as f32 / SPARKS as f32 * TAU - PI / 2. + 0.2;
            let reach = if long { 20. } else { 14. };
            let distance = 5. + reach * travel;
            let size = (if long { 4.5 } else { 3.5 }) * (1. - burst) + 1.;
            let color = if long { t.accent } else { t.accent_text };
            div()
                .absolute()
                .left(px(cx + angle.cos() * distance - size / 2.))
                .top(px(cy + angle.sin() * distance - size / 2.))
                .size(px(size))
                .rounded_full()
                .bg(color.opacity(1. - burst * burst))
                .into_any_element()
        })
        .collect()
}

/// The count, rolling up from the number before when it rose and down when
/// it fell.
fn render_count(count: u32, roll: Option<(u32, f32)>, ink: Hsla) -> impl IntoElement {
    let number = |value: u32| {
        div()
            .h(COUNT_LINE)
            .flex()
            .items_center()
            .child(value.to_string())
    };
    let column = match roll {
        None => v_flex().child(number(count)),
        Some((before, p)) if before < count => v_flex()
            .relative()
            .top(-COUNT_LINE * p)
            .child(number(before))
            .child(number(count)),
        Some((before, p)) => v_flex()
            .relative()
            .top(-COUNT_LINE * (1. - p))
            .child(number(count))
            .child(number(before)),
    };
    div()
        .h(COUNT_LINE)
        .overflow_hidden()
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .child(column)
}

fn add_button(actions: ReactActions, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (fill, shadow, ink) = (t.capsule, t.capsule_shadow(), t.ink_muted);
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measured = bounds.clone();
    press_guard(
        div()
            .id("add-reaction")
            .h(CHIP_HEIGHT)
            .w(CHIP_HEIGHT + px(8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.pill(CHIP_HEIGHT))
            .text_color(t.ink_faint)
            .cursor_pointer()
            .hover(move |el| el.bg(fill).shadow(shadow.clone()).text_color(ink))
            .tip("Add reaction")
            .on_prepaint(move |bounds, _, _| measured.set(bounds))
            .on_click(move |_, window, cx| actions.pick(bounds.get(), window, cx))
            .child(Icon::new(IconName::FaceSlightlySmilingPlus).size(GLYPH)),
    )
}

/// What a chip's tooltip names: the shortcode, or the custom emoji's name.
fn label(emoji: &ReactionEmoji) -> SharedString {
    match emojis::get(&emoji.name).and_then(|known| known.shortcode()) {
        Some(code) => format!(":{code}:").into(),
        None if emoji.id.is_some() => format!(":{}:", emoji.name).into(),
        None => emoji.name.clone().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::spring_in;

    #[test]
    fn the_spring_starts_still_overshoots_once_and_settles() {
        assert_eq!(spring_in(0., 0.45), 0.);
        let peak = (0..=100)
            .map(|step| spring_in(step as f32 / 100., 0.45))
            .fold(0., f32::max);
        assert!((peak - 1.45).abs() < 0.05, "peak {peak}");
        assert!((spring_in(1., 0.45) - 1.).abs() < 0.02);
    }
}
