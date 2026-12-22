use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{
    Bounds, Context, FollowMode, InteractiveElement as _, IntoElement, ListAlignment, ListState,
    Modifiers, MouseButton, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, Window, div, list, point, px, rems, size,
};

use super::ChannelView;
use super::jump::{Reveal, reveal_step};
use crate::chat::timeline::Delivery;
use lemon_components::button::IconButton;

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

struct JumpButtonOverlay {
    underneath_clicks: Rc<Cell<usize>>,
    jump_clicks: Rc<Cell<usize>>,
}

impl Render for JumpButtonOverlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let underneath = self.underneath_clicks.clone();
        let jump = self.jump_clicks.clone();
        div()
            .relative()
            .w(px(300.))
            .h(px(200.))
            .child(
                div()
                    .id("underneath")
                    .size_full()
                    .on_click(move |_, _, _| underneath.set(underneath.get() + 1)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(rems(1.))
                    .flex()
                    .justify_center()
                    .child(
                        div().occlude().child(
                            IconButton::new(
                                "jump-to-latest",
                                IconName::ArrowDown,
                                "Jump to latest",
                            )
                            .on_click(move |_, _, _| jump.set(jump.get() + 1)),
                        ),
                    ),
            )
    }
}

#[gpui_kit::test]
fn clicking_jump_button_does_not_click_through_to_messages_below(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::settings::AppSettings::default().install(cx);
    });
    let underneath_clicks = Rc::new(Cell::new(0));
    let jump_clicks = Rc::new(Cell::new(0));
    let (_, cx) = cx.add_window_view({
        let underneath_clicks = underneath_clicks.clone();
        let jump_clicks = jump_clicks.clone();
        move |_, _| JumpButtonOverlay {
            underneath_clicks,
            jump_clicks,
        }
    });
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });

    let on_button = point(px(150.), px(170.));
    cx.simulate_mouse_down(on_button, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(on_button, MouseButton::Left, Modifiers::default());
    assert_eq!(jump_clicks.get(), 1);
    assert_eq!(underneath_clicks.get(), 0);

    let beside_button = point(px(20.), px(170.));
    cx.simulate_mouse_down(beside_button, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(beside_button, MouseButton::Left, Modifiers::default());
    assert_eq!(jump_clicks.get(), 1);
    assert_eq!(underneath_clicks.get(), 1);
}

struct TailList {
    scroller: ListState,
}

impl Render for TailList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(200.)).h(px(100.)).child(
            list(self.scroller.clone(), |_, _, _| {
                div().w_full().h(px(40.)).into_any_element()
            })
            .size_full(),
        )
    }
}

#[gpui_kit::test]
fn scrollbar_drag_to_bottom_resumes_tail_follow_even_with_unmeasured_rows(cx: &mut TestAppContext) {
    let scroller = ListState::new(50, ListAlignment::Top, px(0.));
    scroller.set_follow_mode(FollowMode::Tail);
    let (_, cx) = cx.add_window_view({
        let scroller = scroller.clone();
        move |_, _| TailList { scroller }
    });
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        assert!(scroller.is_following_tail());
        let max = scroller.max_offset_for_scrollbar().y;
        assert!(max > px(0.));
        scroller.set_offset_from_scrollbar(point(px(0.), -(max - px(80.))));
        window.draw(cx).clear(cx);
        assert!(!scroller.is_following_tail());
        assert_eq!(scroller.is_scrolled_to_end(), None);

        let max = scroller.max_offset_for_scrollbar().y;
        scroller.set_offset_from_scrollbar(point(px(0.), -max));
        assert!(scroller.is_following_tail());
    });
}
