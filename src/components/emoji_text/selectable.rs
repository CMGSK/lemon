//! Laid-out text that joins the window's text selection, so a drag across
//! messages selects them in reading order and copies them as they read.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::input::Copy;
use gpui_kit::base::{
    TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun, Theme,
};
use gpui_kit::*;

/// Copies the window's text selection on the Copy shortcut while nothing in
/// the window holds focus. `gpui_kit::base::Root` binds Copy under its own
/// `"Root"` key context, which GPUI only reaches when a descendant is focused;
/// clicking in the chat blurs the composer, leaving no focused element.
pub fn copy_when_unfocused(window: &Window, cx: &mut App) -> Subscription {
    let window_handle = window.window_handle();
    cx.observe_keystrokes(move |event, window, cx| {
        if event.action.is_some()
            || !(event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            || window.window_handle() != window_handle
        {
            return;
        }
        let is_copy = cx
            .key_bindings()
            .borrow()
            .bindings_for_action(&Copy)
            .any(|binding| {
                binding.match_keystrokes(std::slice::from_ref(&event.keystroke)) == Some(false)
            });
        if !is_copy {
            return;
        }
        let text = TextSelection::selected_text(window, cx);
        let text = text.trim();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    })
}

use super::copied::copied;
use super::paint::Placed;

/// `text`, already built over `content`, painted with the part of the
/// window's selection that falls in it. `order` places it among the other
/// selectable text in the window.
pub struct Selectable {
    id: ElementId,
    order: u64,
    content: SharedString,
    layout: TextLayout,
    placed: Arc<[Placed]>,
    text: AnyElement,
}

/// What a copy needs from the last frame painted.
#[derive(Default)]
pub struct Selected {
    content: SharedString,
    placed: Arc<[Placed]>,
    range: Option<Range<usize>>,
}

/// Kept between frames, so a selection outlives the frame that drew it.
struct Retained {
    handle: TextSelectionHandle,
    selected: Rc<RefCell<Selected>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

impl Selectable {
    /// `layout` is the layout of `text`, laid out over `content`.
    pub fn new(
        id: ElementId,
        order: u64,
        content: SharedString,
        layout: TextLayout,
        placed: Arc<[Placed]>,
        text: AnyElement,
    ) -> Self {
        Self {
            id,
            order,
            content,
            layout,
            placed,
            text,
        }
    }
}

impl Element for Selectable {
    type RequestLayoutState = (TextSelectionHandle, Rc<RefCell<Selected>>);
    // The whole block, for the selection, then one box per laid-out line,
    // only as wide as its glyphs, for the text cursor.
    type PrepaintState = (Hitbox, Vec<Hitbox>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let retained = window.with_element_state(
            id.expect("Selectable has an id"),
            |retained: Option<Retained>, window| {
                let retained = retained.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.content.clone(), cx);
                    let selected = Rc::new(RefCell::new(Selected::default()));
                    let copy = selected.clone();
                    handle.copy_with(
                        move |_| {
                            let copy = copy.borrow();
                            copy.range.clone().map_or_else(String::new, |range| {
                                copied(&copy.content, &copy.placed, range)
                            })
                        },
                        cx,
                    );
                    let refresh = handle.refresh_window_on_change(window, cx);
                    Retained {
                        handle,
                        selected,
                        _refresh: refresh,
                    }
                });
                (
                    (retained.handle.clone(), retained.selected.clone()),
                    retained,
                )
            },
        );
        (self.text.request_layout(window, cx), retained)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, _): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.text.prepaint(window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx);
        handle.register(registration, window, cx);
        let lines = line_boxes(&self.layout)
            .into_iter()
            .map(|line| window.insert_hitbox(line, HitboxBehavior::Normal))
            .collect();
        (hitbox, lines)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, selected): &mut Self::RequestLayoutState,
        (_, lines): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let run = TextSelectionRun::new(self.content.clone(), self.layout.clone(), bounds)
            .with_document_order(self.order);
        let range = handle.update_runs(&[run], cx).ranges()[0]
            .clone()
            .filter(|range| !range.is_empty());
        if let Some(range) = range.clone() {
            let color = Theme::global(cx).tokens.colors.selection;
            for quad in highlight(&self.layout, range) {
                window.paint_quad(fill(quad, color));
            }
        }
        *selected.borrow_mut() = Selected {
            content: self.content.clone(),
            placed: self.placed.clone(),
            range,
        };
        // Before the text paints, so a link's pointer wins over it.
        for line in lines.iter() {
            window.set_cursor_style(CursorStyle::IBeam, line);
        }
        self.text.paint(window, cx);
    }
}

/// Where `layout` has glyphs: one box per visual line, from its left edge to
/// the end of its text, so the space beside a short line is not text.
fn line_boxes(layout: &TextLayout) -> Vec<Bounds<Pixels>> {
    let (origin, line_height) = (layout.bounds().origin, layout.line_height());
    let mut boxes = Vec::new();
    let mut top = origin.y;
    for line in layout.line_layouts() {
        let glyph_x = |boundary: &WrapBoundary| {
            line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix]
                .position
                .x
        };
        let mut start = Pixels::ZERO;
        let ends = line
            .wrap_boundaries
            .iter()
            .map(glyph_x)
            .chain(std::iter::once(line.unwrapped_layout.width));
        for end in ends {
            if end > start {
                boxes.push(Bounds::new(
                    point(origin.x, top),
                    size(end - start, line_height),
                ));
            }
            start = end;
            top += line_height;
        }
    }
    boxes
}

/// The boxes `range` of `layout` covers: its first line from the start on,
/// the lines between whole, and its last line up to the end.
fn highlight(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let (bounds, line) = (layout.bounds(), layout.line_height());
    if start.y == end.y {
        return vec![Bounds::from_corners(start, point(end.x, end.y + line))];
    }
    let mut quads = vec![Bounds::from_corners(
        start,
        point(bounds.right(), start.y + line),
    )];
    if end.y > start.y + line {
        quads.push(Bounds::from_corners(
            point(bounds.left(), start.y + line),
            point(bounds.right(), end.y),
        ));
    }
    quads.push(Bounds::from_corners(
        point(bounds.left(), end.y),
        point(end.x, end.y + line),
    ));
    quads
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::{Root, TextSelection, TextSelectionLayer};
    use gpui_kit::component::input::{Textarea, TextareaState};
    use gpui_kit::{
        AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement as _,
        IntoElement, Modifiers, MouseButton, ParentElement as _, Render, Styled as _, Subscription,
        TestAppContext, Window, div, point, px,
    };

    use super::super::EmojiText;
    use super::copy_when_unfocused;
    use crate::markup::Rich;

    #[cfg(target_os = "macos")]
    const COPY_KEY: &str = "cmd-c";
    #[cfg(not(target_os = "macos"))]
    const COPY_KEY: &str = "ctrl-c";

    struct Messages;

    impl Render for Messages {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let message = |id: &'static str, order, text: &'static str| {
                div()
                    .w(px(240.))
                    .h(px(24.))
                    .child(EmojiText::message(id, Rich::plain(text)).selectable(order))
            };
            div()
                .size_full()
                .child(TextSelectionLayer)
                .child(message("first", 1, "yo juraria"))
                .child(message("second", 2, "maybe? pero"))
        }
    }

    struct ChatInRoot {
        input: Entity<TextareaState>,
        _copy: Subscription,
    }

    impl Render for ChatInRoot {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let message = |id: &'static str, order, text: &'static str| {
                div()
                    .w(px(240.))
                    .h(px(24.))
                    .child(EmojiText::message(id, Rich::plain(text)).selectable(order))
            };
            div()
                .size_full()
                .child(message("first", 1, "yo juraria"))
                .child(message("second", 2, "maybe? pero"))
                .child(
                    div()
                        .w(px(240.))
                        .h(px(40.))
                        .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                            if this.input.read(cx).focus_handle(cx).is_focused(window) {
                                window.blur(cx);
                            }
                        }))
                        .child(Textarea::new(&self.input)),
                )
        }
    }

    #[gpui_kit::test]
    fn a_drag_selects_across_messages_and_copies_them(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Messages);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let (from, to) = (point(px(1.), px(10.)), point(px(239.), px(34.)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            assert_eq!(
                TextSelection::selected_text(window, cx),
                "yo juraria\nmaybe? pero"
            );
        });
    }

    #[gpui_kit::test]
    fn ctrl_c_copies_selected_messages_after_blurring_composer(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut input_entity = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| TextareaState::new(window, cx));
            input_entity = Some(input.clone());
            let view = cx.new(|cx| ChatInRoot {
                input,
                _copy: copy_when_unfocused(window, cx),
            });
            Root::new(view, window, cx)
        });
        let input = input_entity.unwrap();
        cx.update(|window, cx| {
            input.read(cx).focus_handle(cx).focus(window, cx);
            window.draw(cx).clear(cx);
            assert!(window.focused(cx).is_some());
        });

        let (from, to) = (point(px(1.), px(10.)), point(px(239.), px(34.)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            // Dragging outside the composer blurred it, leaving nothing focused.
            assert!(window.focused(cx).is_none());
        });

        cx.simulate_keystrokes(COPY_KEY);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("yo juraria\nmaybe? pero".to_owned()),
        );
    }

    #[gpui_kit::test]
    fn ctrl_c_in_focused_composer_copies_composer_and_empty_copy_keeps_clipboard(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let mut input_entity = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| TextareaState::new(window, cx));
            input_entity = Some(input.clone());
            let view = cx.new(|cx| ChatInRoot {
                input,
                _copy: copy_when_unfocused(window, cx),
            });
            Root::new(view, window, cx)
        });
        let input = input_entity.unwrap();
        cx.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("kept".to_owned()));
            window.draw(cx).clear(cx);
        });

        // Pressing Copy with no selection anywhere keeps the clipboard as is.
        cx.simulate_keystrokes(COPY_KEY);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("kept".to_owned()),
        );

        // Selecting text in the focused composer still copies the composer.
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.set_value("draft", window, cx);
                state.focus_handle(cx).focus(window, cx);
            });
            window.draw(cx).clear(cx);
        });
        #[cfg(target_os = "macos")]
        cx.simulate_keystrokes("cmd-a");
        #[cfg(not(target_os = "macos"))]
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_keystrokes(COPY_KEY);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("draft".to_owned()),
        );
    }
}
