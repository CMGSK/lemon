use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::timeline::{Body, Delivery, Entry};
use crate::components::user_avatar::{AvatarSource, UserAvatar};

type RetryHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// One message: a header with avatar, name and time, or just the body when it
/// continues the previous message's group.
#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    author: SharedString,
    avatar: Option<AvatarSource>,
    time: SharedString,
    body: Body,
    status: Status,
    continues_group: bool,
    on_retry: Option<RetryHandler>,
    playing: bool,
    on_hover: Option<HoverHandler>,
}

enum Status {
    Sent,
    Sending,
    Failed(SharedString),
}

impl MessageRow {
    pub fn new(index: usize, entry: &Entry, continues_group: bool) -> Self {
        let status = match &entry.delivery {
            Delivery::Sent(_) => Status::Sent,
            Delivery::Sending(_) => Status::Sending,
            Delivery::Failed { error, .. } => Status::Failed(error.clone()),
        };
        Self {
            id: ElementId::NamedInteger("message".into(), index as u64),
            author: entry.author.name.clone(),
            avatar: entry.author.avatar.clone(),
            time: entry.time_label.clone(),
            body: entry.body.clone(),
            status,
            continues_group,
            on_retry: None,
            playing: false,
            on_hover: None,
        }
    }

    /// Plays an animated avatar, as while the row is hovered.
    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }

    pub fn on_retry(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_retry = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for MessageRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;

        let gutter = div()
            .w_10()
            .flex_none()
            .when(!self.continues_group, |this| {
                this.child(UserAvatar::new(self.author.clone(), self.avatar).playing(self.playing))
            });

        let header = h_flex()
            .gap_2()
            .items_baseline()
            .child(div().text_sm().font_semibold().child(self.author))
            .child(div().text_xs().text_color(muted).child(self.time));

        let body = match self.body {
            Body::Text(text) => div()
                .text_sm()
                .when(matches!(self.status, Status::Sending), |this| {
                    this.text_color(muted)
                })
                .child(text),
            Body::Notice(text) => div().text_sm().italic().text_color(muted).child(text),
        };

        let failure = match self.status {
            Status::Failed(error) => Some(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(format!("Couldn't send. {error}"))
                    .when_some(self.on_retry, |this, on_retry| {
                        this.child(
                            Button::new(self.id.clone())
                                .ghost()
                                .xsmall()
                                .label("Retry")
                                .on_click(on_retry),
                        )
                    }),
            ),
            Status::Sent | Status::Sending => None,
        };

        h_flex()
            .id(self.id)
            .w_full()
            .items_start()
            .gap_3()
            .px_4()
            .py_0p5()
            .when(!self.continues_group, |this| this.mt_3())
            .hover(|this| this.bg(theme.muted.opacity(0.4)))
            .when_some(self.on_hover, |this, on_hover| this.on_hover(on_hover))
            .child(gutter)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!self.continues_group, |this| this.child(header))
                    .child(body)
                    .children(failure),
            )
    }
}
