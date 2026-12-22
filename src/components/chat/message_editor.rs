//! The field a message turns into while its author edits it, as Fluxer's
//! `EditingMessageInput`: Enter saves, Shift+Enter starts a new line and
//! Escape cancels.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::input::EditorScrollbarContext;
use gpui_kit::base::{Scrollbar, ScrollbarHandle};
use gpui_kit::component::input::{
    Escape, InputContent, InputEvent, InputGroup, Textarea, TextareaState,
};
use gpui_kit::component::{FocusableExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::smooth_scroll::SmoothScroll;
use crate::design::tokens::{Radius, Tokens};

pub enum EditorEvent {
    Save,
    Cancel,
    /// The text changed, so the field may have grown or shrunk.
    Changed,
}

pub struct MessageEditor {
    input: Entity<TextareaState>,
    scroll: FieldScroll,
    saving: bool,
    error: Option<SharedString>,
    _input_events: Subscription,
}

/// The field's own scrolling, known once it is drawn. Without it the wheel
/// over the field would go to the message list.
#[derive(Clone, Default)]
struct FieldScroll(Rc<RefCell<Option<EditorScrollbarContext>>>);

impl FieldScroll {
    fn read<T: Default>(&self, read: impl FnOnce(&EditorScrollbarContext) -> T) -> T {
        self.0.borrow().as_ref().map(read).unwrap_or_default()
    }
}

impl ScrollbarHandle for FieldScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.read(ScrollbarHandle::viewport_bounds)
    }

    fn offset(&self) -> Point<Pixels> {
        self.read(ScrollbarHandle::offset)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.read(|scroll| scroll.set_offset(offset))
    }

    fn content_size(&self) -> Size<Pixels> {
        self.read(ScrollbarHandle::content_size)
    }
}

impl EventEmitter<EditorEvent> for MessageEditor {}

impl MessageEditor {
    /// Opens on `draft`, focused, with the cursor at its end.
    pub fn new(draft: InputContent, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let end = draft.text().len();
        let scroll = FieldScroll::default();
        let drawn = scroll.clone();
        let max_rows = max_rows(window);
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .auto_grow(1, max_rows)
                .submit_on_enter(true);
            input.set_scrollbar_renderer(Some(Rc::new(move |scroll, _, _| {
                let bar = Scrollbar::vertical(&scroll).placement(scroll.placement());
                *drawn.0.borrow_mut() = Some(scroll);
                bar.into_any_element()
            })));
            input.set_value(draft, window, cx);
            input.set_selected_range(end..end, cx);
            input.focus(window, cx);
            input
        });
        let input_events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => cx.emit(EditorEvent::Save),
                    InputEvent::Change => {
                        if this.error.take().is_some() {
                            cx.notify();
                        }
                        cx.emit(EditorEvent::Changed);
                    }
                    _ => {}
                },
            );
        Self {
            input,
            scroll,
            saving: false,
            error: None,
            _input_events: input_events,
        }
    }

    /// The text as it would be sent: mentions as their `<@id>` tags.
    pub fn text(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Holds the text still while the edit is on its way.
    pub fn set_saving(&mut self, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        cx.notify();
    }

    /// Keeps the text to try again, and says why it wasn't saved.
    pub fn fail(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.saving = false;
        self.error = Some(error);
        cx.notify();
    }
}

/// The rows the field grows to before it scrolls: as many as fill half the
/// window, as Fluxer's, so most messages open whole.
fn max_rows(window: &Window) -> usize {
    let rows = window.viewport_size().height / 2. / window.line_height();
    (rows as usize).max(1)
}

impl Render for MessageEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (link, muted, danger) = (t.link, t.ink_muted, t.danger);
        let field = InputGroup::new("message-editor")
            .rounded(t.radius(Radius::Control))
            .border_0()
            .focus_ring(false)
            .px(px(12.))
            .py(px(6.))
            .bg(t.bar())
            .readonly(self.saving)
            .input(Textarea::new(&self.input).min_h_0());
        let input = self.input.clone();
        let field = SmoothScroll::new("message-editor-smooth", &self.scroll, field)
            .on_scroll(move |_, cx| input.update(cx, |_, cx| cx.notify()));
        // Fluxer's hint, whose verbs do the same as their keys.
        let action = |id: &'static str, label: &'static str, event: fn() -> EditorEvent| {
            div()
                .id(id)
                .text_color(link)
                .cursor_pointer()
                .hover(|this| this.underline())
                .child(label)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(event())))
        };
        let hint = h_flex()
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(muted)
            .map(|hint| match self.saving {
                true => hint.child("Saving…"),
                false => hint
                    .child("Escape to")
                    .child(action("edit-cancel", "cancel", || EditorEvent::Cancel))
                    .child("•")
                    .child("Enter to")
                    .child(action("edit-save", "save", || EditorEvent::Save)),
            });
        v_flex()
            .w_full()
            .gap(px(4.))
            .py(px(2.))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(EditorEvent::Cancel);
            }))
            .child(field)
            .child(hint)
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(format!("Couldn't save. {error}")),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::component::input::InputContent;
    use gpui_kit::{
        AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
        Pixels, Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement as _,
        Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
    };

    use super::MessageEditor;
    use crate::components::smooth_scroll::SmoothScroll;
    use crate::settings::AppSettings;

    /// An editor in a scroll area taller than the window, as in the messages.
    struct List {
        scroll: ScrollHandle,
        editor: Entity<MessageEditor>,
    }

    impl Render for List {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = div()
                .id("rows")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(self.editor.clone())
                .child(div().h(px(5000.)));
            SmoothScroll::new("list", &self.scroll, rows)
        }
    }

    /// How far the list and the field scrolled for a wheel turned over the
    /// field, editing `lines` lines, with the cursor at their end.
    fn wheel_over_field(lines: usize, dy: f32, cx: &mut TestAppContext) -> (Pixels, Pixels) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let mut list = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let draft = InputContent::new(vec!["line"; lines].join("\n"));
            let editor = cx.new(|cx| MessageEditor::new(draft, window, cx));
            let scroll = ScrollHandle::new();
            let view = cx.new(|_| List { scroll, editor });
            list = Some(view.clone());
            Root::new(view, window, cx)
        });
        let list = list.unwrap();
        let offsets = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.draw(cx).clear(cx);
                let list = list.read(cx);
                let field = list.editor.read(cx).input.read(cx).scroll_offset();
                (list.scroll.offset().y, field.y)
            })
        };
        let before = offsets(cx);
        cx.simulate_event(ScrollEvent {
            position: point(px(60.), px(30.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        let after = offsets(cx);
        (after.0 - before.0, after.1 - before.1)
    }

    #[gpui_kit::test]
    fn the_wheel_scrolls_a_long_edit_and_not_the_messages(cx: &mut TestAppContext) {
        assert_eq!(wheel_over_field(40, 50., cx), (px(0.), px(50.)));
    }

    #[gpui_kit::test]
    fn the_wheel_at_the_end_of_a_long_edit_stays_there(cx: &mut TestAppContext) {
        assert_eq!(wheel_over_field(40, -50., cx), (px(0.), px(0.)));
    }

    #[gpui_kit::test]
    fn the_wheel_over_a_short_edit_scrolls_the_messages(cx: &mut TestAppContext) {
        assert_eq!(wheel_over_field(2, -50., cx), (px(-50.), px(0.)));
    }
}
