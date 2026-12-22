use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::ChannelView;
use super::history::History;
use super::rows::list_item;
use lemon_components::smooth_scroll::SmoothScroll;

impl ChannelView {
    pub(super) fn render_messages(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.timeline.is_empty() {
            return self.render_empty(cx);
        }
        self.remeasure_moving_rows(cx);
        let view = cx.entity();
        let item_count = self.timeline.len();
        let message_list = list(self.scroller.clone(), move |index, window, cx| {
            list_item(&view, index, index + 1 == item_count, window, cx)
        })
        .size_full()
        .min_h_0();

        let weak = cx.weak_entity();
        let channel_key = SharedString::from(self.channel.to_string());
        let smooth = SmoothScroll::new(
            (ElementId::from(channel_key.clone()), "smooth"),
            &self.scroller,
            message_list,
        )
        .on_scroll(move |_, cx| {
            let _ = weak.update(cx, |this, cx| this.on_scrolled(cx));
        });

        // Reading the pixel offset here would turn off gpui-fast's scroll layer.
        let scrolled_up =
            !matches!(self.newer, History::Complete) || self.is_scrolled_up_for_render();
        if scrolled_up != self.scrolled_up {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.set_scrolled_up(scrolled_up, cx));
            });
        }

        div()
            .id((ElementId::from(channel_key.clone()), "messages"))
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .id((ElementId::from(channel_key.clone()), "viewport"))
                    .role(Role::Log)
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .child(smooth)
                    .vertical_scrollbar(&self.scroller),
            )
            .when(scrolled_up, |this| {
                let scroller = self.scroller.clone();
                let view = cx.weak_entity();
                this.child(
                    canvas(
                        move |_, _, cx| {
                            if scroller.max_offset_for_scrollbar().y <= px(0.)
                                || scroller.is_following_tail()
                            {
                                let view = view.clone();
                                cx.defer(move |cx| {
                                    let _ = view.update(cx, |this, cx| this.on_scrolled(cx));
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_0(),
                )
            })
            .child(self.jump_button.clone())
            .into_any_element()
    }
}
