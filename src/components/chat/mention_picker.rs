use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::mention_query::heading;
use super::mention_target::MentionTarget;
use crate::components::presence_avatar::PresenceAvatar;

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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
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
                let row = h_flex()
                    .id(("mention", index))
                    .gap_2()
                    .p_2()
                    .rounded(px(8.))
                    .when(index == self.selected, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.list_hover))
                    // On mouse down, before the input would lose focus.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        on_pick(index, window, cx);
                    })
                    .children(avatar(&target, theme.popover))
                    .child(
                        div()
                            .min_w(px(80.))
                            .truncate()
                            .text_base()
                            .text_color(name_color(&target, cx))
                            .child(label(&target)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(80.))
                            .ml_4()
                            .truncate()
                            .text_right()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(description(&target)),
                    );
                v_flex()
                    .px(px(6.))
                    .when(starts_section, |rows| {
                        rows.child(div().my_1().h(px(1.)).bg(theme.border))
                    })
                    .child(row)
            });
        v_flex()
            .absolute()
            .bottom_full()
            .left_0()
            .right_0()
            .mb_1()
            .py_2()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_md()
            .occlude()
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child(heading),
            )
            .child(
                v_flex()
                    .id("mention-picker")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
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

fn name_color(target: &MentionTarget, cx: &App) -> Hsla {
    match target {
        MentionTarget::Role { color, .. } if *color != 0 => rgb(*color).into(),
        _ => cx.theme().popover_foreground,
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
