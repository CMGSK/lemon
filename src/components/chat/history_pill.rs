//! "Loading older messages…" pill, isolated in its own leaf view so toggling
//! it and its spinning icon never re-render `ChannelView` or mark it as
//! animating, which would cost `gpui-fast`'s GPU scroll layer mid-scroll.

use gpui_kit::component::{Sizable as _, h_flex, spinner::Spinner};
use gpui_kit::*;

use crate::design::tokens::Tokens;

pub(super) struct HistoryPill {
    shown: bool,
}

impl HistoryPill {
    pub(super) fn new() -> Self {
        Self { shown: false }
    }

    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }
}

impl Render for HistoryPill {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.shown {
            return Empty.into_any_element();
        }
        let t = Tokens::get(cx);
        h_flex()
            .absolute()
            .top_2()
            .left_0()
            .right_0()
            .justify_center()
            .child(
                h_flex()
                    .occlude()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(t.raised)
                    .shadow(t.float_shadow())
                    .text_xs()
                    .text_color(t.ink_muted)
                    .child(Spinner::new().xsmall())
                    .child("Loading older messages…"),
            )
            .into_any_element()
    }
}
