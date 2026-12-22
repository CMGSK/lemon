use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::*;

use super::ChannelView;
use fluxer_model::ChannelId;
use lemon_components::button::IconButton;

const JUMP_BUTTON_TRANSITION: Duration = Duration::from_millis(200);

pub(super) struct JumpButton {
    channel_key: SharedString,
    shown: bool,
    channel: WeakEntity<ChannelView>,
}

impl JumpButton {
    pub(super) fn new(channel: &ChannelId, view: WeakEntity<ChannelView>) -> Self {
        Self {
            channel_key: channel.to_string().into(),
            shown: false,
            channel: view,
        }
    }

    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }
}

impl Render for JumpButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jump_visibility = transition(
            (ElementId::from(self.channel_key.clone()), "jump-visibility"),
            if self.shown { 1. } else { 0. },
            Transition::new(JUMP_BUTTON_TRANSITION),
            window,
            cx,
        );
        if jump_visibility <= 0. {
            return Empty.into_any_element();
        }
        let channel = self.channel.clone();
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(rems(0.5 + jump_visibility * 0.5))
            .flex()
            .justify_center()
            .opacity(jump_visibility)
            .child(
                div().occlude().child(
                    IconButton::new(
                        (ElementId::from(self.channel_key.clone()), "jump-to-latest"),
                        IconName::ArrowDown,
                        "Jump to latest",
                    )
                    .floating()
                    .on_click(move |_, _, cx| {
                        let _ = channel.update(cx, |this, cx| this.scroll_to_end(cx));
                    }),
                ),
            )
            .into_any_element()
    }
}
