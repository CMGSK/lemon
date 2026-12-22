use gpui_kit::component::{h_flex, spinner::Spinner, v_flex};
use gpui_kit::*;

use super::ChannelView;
use super::history::History;
use crate::chat::channel_welcome::ChannelWelcome;
use lemon_components::button::Button;
use lemon_components::feedback::Note;
use lemon_theme::tokens::Tokens;

impl ChannelView {
    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.history {
            History::Loading { .. } | History::Idle => Spinner::new().into_any_element(),
            History::Failed(error) => self.render_history_error(error.clone(), cx),
            History::Complete => {
                return v_flex()
                    .size_full()
                    .justify_end()
                    .pb_4()
                    .child(ChannelWelcome::new(self.name.clone(), self.kind))
                    .into_any_element();
            }
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(content)
            .into_any_element()
    }

    fn render_history_error(&self, error: SharedString, cx: &mut Context<Self>) -> AnyElement {
        Note::error(error)
            .action(
                Button::new("retry-history", "Retry")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.retry_history(cx))),
            )
            .into_any_element()
    }

    pub(super) fn render_history_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.timeline.is_empty() {
            return None;
        }
        let error = match (&self.newer, &self.history) {
            (History::Failed(error), _) | (_, History::Failed(error)) => error,
            _ => return None,
        };
        let content = self.render_history_error(error.clone(), cx);
        Some(
            h_flex()
                .absolute()
                .top_2()
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    div()
                        .occlude()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(Tokens::get(cx).raised)
                        .shadow(Tokens::get(cx).float_shadow())
                        .text_color(Tokens::get(cx).ink_muted)
                        .child(content),
                )
                .into_any_element(),
        )
    }
}
