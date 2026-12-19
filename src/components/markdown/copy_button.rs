//! The button in a code box's header that copies its code, saying so for a
//! moment after.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::design::tokens::{Radius, Tokens};

/// How long "Copied" shows after a copy.
const COPIED_FOR: Duration = Duration::from_millis(1500);

#[derive(IntoElement)]
pub struct CopyButton {
    id: ElementId,
    text: SharedString,
}

impl CopyButton {
    pub fn new(id: ElementId, text: SharedString) -> Self {
        Self { id, text }
    }
}

/// Whether the code was just copied; each copy outdates the ones before.
#[derive(Default)]
struct Copied {
    copies: usize,
    showing: bool,
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| Copied::default());
        let showing = copied.read(cx).showing;
        let t = Tokens::get(cx);
        let (ink, hover) = (t.ink, t.ink.opacity(0.08));
        let text = self.text;
        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_1()
            .px_1p5()
            .py_0p5()
            .rounded(t.radius(Radius::Chip))
            .text_color(t.ink_muted)
            .hover(move |this| this.text_color(ink).bg(hover))
            .cursor_pointer()
            .debug_selector(|| "code-copy".to_owned())
            .child(
                Icon::new(if showing {
                    IconName::Check
                } else {
                    IconName::Copy
                })
                .size(px(13.)),
            )
            .child(if showing { "Copied" } else { "Copy" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                let copy = copied.update(cx, |copied, cx| {
                    copied.copies += 1;
                    copied.showing = true;
                    cx.notify();
                    copied.copies
                });
                let copied = copied.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    copied
                        .update(cx, |copied, cx| {
                            if copied.copies == copy {
                                copied.showing = false;
                                cx.notify();
                            }
                        })
                        .ok();
                })
                .detach();
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, ElementId, IntoElement, Modifiers, ParentElement as _, Render,
        Styled as _, TestAppContext, Window, div, px,
    };

    use super::CopyButton;
    use crate::settings::AppSettings;

    struct Header;

    impl Render for Header {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.)).h(px(30.)).child(CopyButton::new(
                ElementId::Name("copy".into()),
                "fn main() {}".into(),
            ))
        }
    }

    #[gpui_kit::test]
    fn clicking_it_copies_the_code(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(cx.new(|_| Header), window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let button = cx.debug_bounds("code-copy").unwrap().center();
        cx.simulate_click(button, Modifiers::default());
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("fn main() {}".to_owned()),
        );
    }
}
