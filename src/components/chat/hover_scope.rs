//! Content that draws its hover from its own hover listener, in a leaf view.
//!
//! gpui-fast hides `.hover()` styles in every frame drawn within a moment of
//! a wheel event, whatever drew it: a playing GIF, a voice indicator lighting
//! up as someone talks. So `.hover()` looks flicker off mid-scroll even when
//! the list cannot move. Hover listeners are held still through the wheel, so
//! a look driven by one stays put, and as a view of its own a hover change
//! re-renders only the scope.

use std::rc::Rc;

use gpui_kit::*;

use crate::components::HoverHandler;

/// Builds the content, hovered or not. It must hang the handler on the
/// element whose hover counts.
type Content = Rc<dyn Fn(bool, HoverHandler, &mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
pub struct HoverScope {
    id: ElementId,
    content: Content,
}

impl HoverScope {
    pub fn new(
        id: impl Into<ElementId>,
        content: impl Fn(bool, HoverHandler, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            content: Rc::new(content),
        }
    }
}

impl RenderOnce for HoverScope {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Kept in element state without subscribing the enclosing view, so
        // a hover change never re-renders it.
        let view = window.with_global_id(self.id, |global_id, window| {
            window.with_element_state(global_id, |state: Option<Entity<ScopeView>>, _| {
                let view = state.unwrap_or_else(|| {
                    cx.new(|_| ScopeView {
                        hovered: false,
                        content: self.content.clone(),
                    })
                });
                (view.clone(), view)
            })
        });
        // The enclosing view renders this one again whenever it renders.
        view.update(cx, |view, _| view.content = self.content);
        view
    }
}

struct ScopeView {
    hovered: bool,
    content: Content,
}

impl Render for ScopeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_hover = cx.listener(|this, hovered: &bool, _, cx| {
            if this.hovered != *hovered {
                this.hovered = *hovered;
                cx.notify();
            }
        });
        (self.content.clone())(self.hovered, Box::new(on_hover), window, cx)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::{
        Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render,
        ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _, TestAppContext,
        Window, div, point, px,
    };

    use super::{HoverScope, Rc};

    struct Page {
        seen: Rc<Cell<Option<bool>>>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            div()
                .size_full()
                .pt(px(40.))
                .pl(px(30.))
                .child(HoverScope::new("scope", move |hovered, on_hover, _, _| {
                    seen.set(Some(hovered));
                    div()
                        .id("content")
                        .w(px(100.))
                        .h(px(20.))
                        .on_hover(on_hover)
                        .into_any_element()
                }))
        }
    }

    #[gpui_kit::test]
    fn keeps_its_hover_in_frames_drawn_while_the_wheel_turns(cx: &mut TestAppContext) {
        let seen = Rc::new(Cell::new(None));
        let (page, cx) = cx.add_window_view(|_, _| Page { seen: seen.clone() });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(seen.get(), Some(false));

        let over = point(px(80.), px(50.));
        cx.simulate_mouse_move(over, None, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(seen.get(), Some(true));

        // Something else in the window draws a frame right after the wheel
        // turns: a playing GIF, a voice indicator.
        cx.simulate_event(ScrollEvent {
            position: over,
            delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
            ..Default::default()
        });
        seen.set(None);
        page.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(seen.get(), Some(true), "the content lost its hover");
    }
}
