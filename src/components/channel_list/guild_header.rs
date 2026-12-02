use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::*;

/// The guild's name, over its banner when it has one.
#[derive(IntoElement)]
pub struct GuildHeader {
    name: SharedString,
    banner: Option<SharedString>,
}

impl GuildHeader {
    pub fn new(name: SharedString, banner: Option<SharedString>) -> Self {
        Self { name, banner }
    }
}

impl RenderOnce for GuildHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let title = div()
            .h_12()
            .px_4()
            .flex()
            .items_center()
            .font_semibold()
            .truncate()
            .child(self.name);
        let Some(banner) = self.banner else {
            return title
                .flex_none()
                .border_b_1()
                .border_color(cx.theme().sidebar_border)
                .into_any_element();
        };
        div()
            .relative()
            .flex_none()
            .h(px(136.))
            .overflow_hidden()
            .child(img(banner).size_full().object_fit(ObjectFit::Cover))
            .child(
                // Darken the top so the name reads on any banner.
                title
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .text_color(white())
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(black().opacity(0.6), 0.),
                        linear_color_stop(black().opacity(0.), 1.),
                    )),
            )
            .into_any_element()
    }
}
