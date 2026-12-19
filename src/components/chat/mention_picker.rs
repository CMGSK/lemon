use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::mention_query::heading;
use super::mention_target::MentionTarget;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::motion;
use crate::design::surface::{capsule, raised};
use crate::design::tokens::{Radius, Tokens};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The suggestions for an `@query`, floating above the composer.
#[derive(IntoElement)]
pub struct MentionPicker {
    suggestions: Vec<MentionTarget>,
    selected: usize,
    scroll: ScrollHandle,
    on_pick: OnPick,
}

impl MentionPicker {
    pub fn new(
        suggestions: Vec<MentionTarget>,
        selected: usize,
        scroll: ScrollHandle,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            suggestions,
            selected,
            scroll,
            on_pick: Rc::new(on_pick),
        }
    }
}

impl RenderOnce for MentionPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Rises into place over the composer as it opens.
        let shown =
            motion::presence("mention-picker", true, motion::STANDARD, window, cx).unwrap_or(1.);
        let t = Tokens::get(cx);
        let (ink, faint, hover, hairline, ring) = (
            t.ink,
            t.ink_faint,
            t.hover,
            t.hairline,
            Hsla { a: 1., ..t.raised },
        );
        let row_r = t.radius(Radius::Control);
        let heading = heading(&self.suggestions);
        let sections: Vec<_> = self
            .suggestions
            .iter()
            .map(MentionTarget::section)
            .collect();
        // Each row is one child of the scroller, its divider included, so the
        // scroll handle finds a row by its index.
        let rows = self
            .suggestions
            .into_iter()
            .enumerate()
            .map(|(index, target)| {
                let on_pick = self.on_pick.clone();
                let starts_section = index > 0 && sections[index - 1] != sections[index];
                let selected = index == self.selected;
                let row = h_flex()
                    .id(("mention", index))
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(row_r)
                    .cursor_pointer()
                    .map(|row| {
                        if selected {
                            capsule(row, cx)
                        } else {
                            row.hover(move |row| row.bg(hover))
                        }
                    })
                    // On mouse down, before the input would lose focus.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        on_pick(index, window, cx);
                    })
                    .children(avatar(&target, ring))
                    .child(
                        div()
                            .min_w(px(80.))
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(name_color(&target, ink))
                            .child(label(&target)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(80.))
                            .ml_4()
                            .truncate()
                            .text_right()
                            .text_size(px(12.))
                            .text_color(faint)
                            .child(description(&target)),
                    );
                v_flex()
                    .px(px(6.))
                    .when(starts_section, |rows| {
                        rows.child(div().my(px(4.)).mx(px(4.)).h(px(1.)).bg(hairline))
                    })
                    .child(row)
            });
        raised(cx)
            .flex()
            .flex_col()
            .absolute()
            .bottom_full()
            .left_0()
            .right_0()
            .mb(px(2. + 6. * shown))
            .opacity(shown)
            .py(px(8.))
            .gap(px(4.))
            .text_color(ink)
            .occlude()
            .child(
                div()
                    .px(px(14.))
                    .py(px(2.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(faint)
                    .child(heading),
            )
            .child(SmoothScroll::new(
                "mention-picker-smooth",
                &self.scroll,
                v_flex()
                    .id("mention-picker")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            ))
    }
}

fn avatar(target: &MentionTarget, ring: Hsla) -> Option<PresenceAvatar> {
    match target {
        MentionTarget::User {
            name,
            avatar,
            presence,
            ..
        } => Some(PresenceAvatar::new(
            name.clone(),
            avatar.clone(),
            *presence,
            px(24.),
            ring,
        )),
        MentionTarget::Role { .. } | MentionTarget::Everyone | MentionTarget::Here => None,
    }
}

/// Members go by their name; everything else by what is typed to mention it.
fn label(target: &MentionTarget) -> SharedString {
    match target {
        MentionTarget::User { name, .. } => name.clone(),
        MentionTarget::Role { .. } | MentionTarget::Everyone | MentionTarget::Here => {
            format!("@{}", target.name()).into()
        }
    }
}

fn name_color(target: &MentionTarget, ink: Hsla) -> Hsla {
    match target {
        MentionTarget::Role { color, .. } if *color != 0 => rgb(*color).into(),
        _ => ink,
    }
}

fn description(target: &MentionTarget) -> SharedString {
    match target {
        MentionTarget::User { username, .. } => username.clone(),
        MentionTarget::Everyone => {
            "Notify everyone who has permission to view this channel.".into()
        }
        MentionTarget::Here => {
            "Notify everyone online who has permission to view this channel.".into()
        }
        MentionTarget::Role { .. } => {
            "Notify users with this role who have permission to view this channel.".into()
        }
    }
}
