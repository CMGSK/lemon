use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::*;

/// The message box. Enter sends, Shift+Enter starts a new line.
pub struct Composer {
    input: Entity<TextareaState>,
    _enter: Subscription,
}

/// Text the user sent, trimmed and never empty.
pub struct Submit(pub SharedString);

impl EventEmitter<Submit> for Composer {}

const MAX_ROWS: usize = 10;

impl Composer {
    pub fn new(
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.submit(window, cx);
            }
        });
        Self {
            input,
            _enter: enter,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value();
        let text = value.trim();
        if text.is_empty() {
            return;
        }
        cx.emit(Submit(text.to_owned().into()));
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .px_4()
            .pb_4()
            .child(Textarea::new(&self.input))
    }
}
