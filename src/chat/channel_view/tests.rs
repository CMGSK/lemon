use std::path::Path;

use gpui_kit::{Bounds, Context, Window, point, px, size};

use super::ChannelView;
use super::jump::{Reveal, reveal_step};
use crate::chat::timeline::Delivery;

impl ChannelView {
    pub(in crate::chat) fn submit_for_test(
        &self,
        text: &str,
        path: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.composer.update(cx, |composer, cx| {
            composer.submit_for_test(text, path, window, cx)
        })
    }

    pub(crate) fn composer_focus_for_test(&self, cx: &gpui_kit::App) -> gpui_kit::FocusHandle {
        self.composer.read(cx).focus_for_test(cx)
    }

    pub(in crate::chat) fn rows_for_test(&self) -> Vec<Bounds<gpui_kit::Pixels>> {
        (0..self.timeline.len())
            .filter_map(|index| self.scroller.bounds_for_item(index))
            .collect()
    }

    pub(in crate::chat) fn deliveries_for_test(&self) -> Vec<&'static str> {
        (0..)
            .map_while(|index| self.timeline.get(index))
            .map(|entry| match entry.delivery {
                Delivery::Sent(_) => "sent",
                Delivery::Sending(_) => "sending",
                Delivery::Failed { .. } => "failed",
            })
            .collect()
    }

    pub(in crate::chat) fn author_colors_for_test(&self, cx: &gpui_kit::App) -> Vec<Option<u32>> {
        (0..)
            .map_while(|index| self.timeline.get(index))
            .map(|row| self.author_color(&row.item, cx))
            .collect()
    }

    pub(in crate::chat) fn reacted_for_test(
        &self,
        message: &fluxer_model::MessageId,
        emoji: &fluxer_model::ReactionEmoji,
    ) -> bool {
        self.timeline
            .reactions(message)
            .is_some_and(|reactions| reactions.mine(emoji))
    }

    pub(in crate::chat) fn retry_for_test(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Delivery::Failed { nonce, .. }) =
            self.timeline.get(index).map(|row| &row.delivery)
        else {
            panic!("expected failed message at row {index}");
        };
        self.retry_send(&nonce.clone(), cx);
    }
}

#[test]
fn a_jump_leaves_a_message_in_full_view_and_settles_one_that_is_not() {
    let view = Bounds::new(point(px(0.), px(100.)), size(px(800.), px(600.)));
    let row = |top: f32, height: f32| {
        Some(Bounds::new(
            point(px(16.), px(top)),
            size(px(700.), px(height)),
        ))
    };
    assert_eq!(reveal_step(view, row(300., 80.)), Reveal::Stay);
    assert_eq!(
        reveal_step(view, row(650., 80.)),
        Reveal::By(px(650. - 100. - 260.))
    );
    assert_eq!(
        reveal_step(view, row(150., 900.)),
        Reveal::By(px(150. - 100. - 16.))
    );
    assert_eq!(reveal_step(view, None), Reveal::Unmeasured);
}
