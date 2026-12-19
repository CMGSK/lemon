//! A code block drawn like an editor: a header with its language and a copy
//! button over the code, which wraps inside a box no wider than a message
//! reads well at.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::copy_button::CopyButton;
use crate::design::tokens::{Radius, Tokens};

/// The widest a code block grows, however wide the chat.
const MAX_WIDTH: Pixels = px(640.);

pub struct CodeBox {
    pub id: ElementId,
    pub language: Option<SharedString>,
    /// The code as written, for copying.
    pub source: SharedString,
    /// The code drawn, highlighted.
    pub code: AnyElement,
    pub font: SharedString,
    /// The text size around it.
    pub size: Pixels,
}

impl CodeBox {
    pub fn render(self, cx: &App) -> AnyElement {
        let t = Tokens::get(cx);
        let copy = ElementId::NamedChild(std::sync::Arc::new(self.id), "copy".into());
        let header = h_flex()
            .justify_between()
            .h(px(30.))
            .pl_3()
            .pr_1()
            .border_b_1()
            .border_color(t.hairline)
            .bg(t.ink.opacity(0.03))
            .text_size(self.size * 0.8)
            .text_color(t.ink_faint)
            .child(div().children(self.language))
            .child(CopyButton::new(copy, self.source));
        v_flex()
            .debug_selector(|| "code-box".to_owned())
            .w_full()
            .max_w(MAX_WIDTH)
            .my(px(2.))
            .rounded(t.radius(Radius::Control))
            .border_1()
            .border_color(t.hairline)
            .bg(t.well)
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .py_2()
                    .px_3()
                    .font_family(self.font)
                    .text_size(self.size * 0.9)
                    .line_height(relative(1.5))
                    .child(self.code),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, ElementId, IntoElement, ParentElement as _, Pixels, Render,
        Styled as _, TestAppContext, Window, div, px,
    };

    use super::{CodeBox, MAX_WIDTH};
    use crate::settings::AppSettings;

    struct Message(Pixels);

    impl Render for Message {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let long = format!("let line = \"{}\";\nok();", "word ".repeat(100));
            div().w(self.0).child(
                CodeBox {
                    id: ElementId::Name("code".into()),
                    language: Some("rust".into()),
                    source: long.clone().into(),
                    code: long.into_any_element(),
                    font: "IBM Plex Mono".into(),
                    size: px(14.),
                }
                .render(cx),
            )
        }
    }

    fn code_box(width: Pixels, cx: &mut TestAppContext) -> gpui_kit::Size<Pixels> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let (_, cx) =
            cx.add_window_view(|window, cx| Root::new(cx.new(|_| Message(width)), window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("code-box").unwrap().size
    }

    #[gpui_kit::test]
    fn a_long_line_wraps_inside_the_box(cx: &mut TestAppContext) {
        let size = code_box(px(300.), cx);
        assert_eq!(size.width, px(300.));
        // Wrapped onto many rows, not left as two.
        assert!(size.height > px(150.), "{size:?}");
    }

    #[gpui_kit::test]
    fn the_box_stops_short_of_a_wide_chat(cx: &mut TestAppContext) {
        assert_eq!(code_box(px(1200.), cx).width, MAX_WIDTH);
    }
}
