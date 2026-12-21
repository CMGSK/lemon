use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use lemon_components::control::clickable;
use lemon_components::glyph::IconSwap;
use lemon_theme::motion;
use lemon_theme::tokens::{Radius, Tokens};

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

#[derive(Default)]
struct Copied {
    copies: usize,
    showing: bool,
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| Copied::default());
        let showing = copied.read(cx).showing;
        let swapped = motion::fade(self.id.clone(), showing, motion::STANDARD, window, cx);
        let t = Tokens::get(cx);
        let (ink, hover) = (t.ink, t.ink.opacity(0.08));
        let text = self.text;
        let label = |text: &'static str, shown: bool| {
            div().when(!shown, |label| label.invisible()).child(text)
        };
        let button = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_1()
            .px_1p5()
            .py_0p5()
            .rounded(t.radius(Radius::Chip))
            .text_color(t.ink_muted)
            .hover(move |this| this.text_color(ink).bg(hover))
            .debug_selector(|| "code-copy".to_owned())
            .child(IconSwap::new(
                IconName::Copy,
                IconName::Check,
                swapped,
                px(13.),
            ))
            .child(
                div()
                    .relative()
                    .child(label("Copied", showing))
                    .child(label("Copy", !showing).absolute().inset_0()),
            );
        clickable(button, "Copy code", cx, move |_, _, cx| {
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
    fn clicking_it_copies_the_code_and_it_keeps_its_size(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(cx.new(|_| Header), window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let before = cx.debug_bounds("code-copy").unwrap();
        cx.simulate_click(before.center(), Modifiers::default());
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("fn main() {}".to_owned()),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(cx.debug_bounds("code-copy").unwrap(), before);
    }
}
