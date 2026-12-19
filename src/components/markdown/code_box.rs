//! A code block drawn like an editor: a header with its language and a copy
//! button, line numbers down the side, and long lines that scroll sideways
//! instead of wrapping.

use gpui_kit::component::{h_flex, scroll::ScrollableElement as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::copy_button::CopyButton;
use crate::design::tokens::{Radius, Tokens};

/// Line height of the code, so the numbers beside it line up.
const LINE_HEIGHT: f32 = 1.5;

pub struct CodeBox {
    pub id: ElementId,
    pub language: Option<SharedString>,
    /// The code as written, for copying and counting its lines.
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
        let id = |part: &'static str| {
            ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), part.into())
        };
        let lines = self.source.lines().count().max(1);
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
            .child(CopyButton::new(id("copy"), self.source));
        let gutter = (lines > 1).then(|| {
            v_flex()
                .flex_none()
                .py_2()
                .pl_3()
                .items_end()
                .text_color(t.ink_faint.opacity(0.7))
                .children((1..=lines).map(|line| div().child(line.to_string())))
        });
        // The scrollbar floats over the bottom padding, clear of the last line.
        let code = div().flex_1().min_w_0().child(
            div()
                .pt_2()
                .pb_3()
                .px_3()
                .whitespace_nowrap()
                .child(self.code)
                .overflow_x_scrollbar()
                .id(id("scroll")),
        );
        v_flex()
            .debug_selector(|| "code-box".to_owned())
            .my(px(2.))
            .rounded(t.radius(Radius::Control))
            .border_1()
            .border_color(t.hairline)
            .bg(t.well)
            .overflow_hidden()
            .child(header)
            .child(
                h_flex()
                    .items_start()
                    .font_family(self.font)
                    .text_size(self.size * 0.9)
                    .line_height(relative(LINE_HEIGHT))
                    .when_some(gutter, |this, gutter| this.child(gutter))
                    .child(code),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, ElementId, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div, px,
    };

    use super::CodeBox;
    use crate::settings::AppSettings;

    struct Message;

    impl Render for Message {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let long = format!("let line = \"{}\";\nok();", "x".repeat(400));
            div().w(px(300.)).child(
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

    #[gpui_kit::test]
    fn a_long_line_scrolls_inside_the_box_instead_of_widening_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(cx.new(|_| Message), window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let code = cx.debug_bounds("code-box").unwrap();
        assert_eq!(code.size.width, px(300.));
        // A header and two unwrapped lines, not a wall of wrapped ones.
        assert!(code.size.height < px(100.), "{:?}", code.size);
    }
}
