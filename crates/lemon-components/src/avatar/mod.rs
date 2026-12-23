use gpui_kit::*;

use crate::picture::sized;
use lemon_theme::tokens::{Tokens, hue};

mod tint;

pub use tint::avatar_tint;

pub fn corner(size: Pixels, cx: &App) -> Pixels {
    Tokens::get(cx).look.avatar_shape.corner_radius(size)
}

#[derive(Clone, PartialEq, Eq)]
pub struct AvatarSource {
    pub still: SharedString,
    pub animated: Option<SharedString>,
}

#[derive(IntoElement)]
pub struct UserAvatar {
    name: SharedString,
    source: Option<AvatarSource>,
    playing: bool,
    size: Pixels,
}

impl UserAvatar {
    pub fn new(name: SharedString, source: Option<AvatarSource>) -> Self {
        Self {
            name,
            source,
            playing: false,
            size: px(40.),
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for UserAvatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size;
        let radius = corner(size, cx);
        let t = Tokens::get(cx);
        let (fill, ink) = t.tint(hue::of(&self.name));
        let lift = t.capsule_shadow();
        let rim = match self.source {
            Some(_) => vec![t.photo_edge()],
            None => vec![t.bevel(), t.edge()],
        };
        let name = self.name;
        let initials = move || {
            let font_size = size * 0.42;
            let initial: SharedString = name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map_or_default(|c| c.to_uppercase().collect::<String>())
                .into();
            div()
                .flex_none()
                .size(size)
                .rounded(radius)
                .bg(fill)
                .child(
                    canvas(
                        move |_, window, _| {
                            let mut style = window.text_style();
                            style.font_weight = FontWeight::SEMIBOLD;
                            style.color = ink;
                            let run = style.to_run(initial.len());
                            window
                                .text_system()
                                .shape_line(initial, font_size, &[run], None)
                        },
                        move |bounds, line, window, cx| {
                            let mut origin = bounds.origin;
                            if let Some(cap_height) = line
                                .runs
                                .first()
                                .map(|run| window.text_system().cap_height(run.font_id, font_size))
                                .filter(|height| *height > px(0.))
                            {
                                origin.y += (cap_height - line.ascent + line.descent) / 2.;
                            }
                            line.paint(
                                origin,
                                bounds.size.height,
                                TextAlign::Center,
                                Some(bounds.size.width),
                                window,
                                cx,
                            )
                            .ok();
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        };
        let tile = move |face: AnyElement, playing: Option<AnyElement>| {
            div()
                .relative()
                .flex_none()
                .size(size)
                .rounded(radius)
                .shadow(lift)
                .child(face)
                .children(playing)
                .child(div().absolute().inset_0().rounded(radius).shadow(rim))
                .into_any_element()
        };
        let Some(source) = self.source else {
            return tile(initials(), None);
        };
        let picture = move |source: ImageSource| img(source).size(size).flex_none().rounded(radius);

        let playing = self
            .playing
            .then_some(source.animated)
            .flatten()
            .and_then(|url| {
                let url = sized(&url, size, window);
                crate::picture::frame("avatar".into(), &url, window, cx)?.ok()
            })
            .map(|frame| {
                picture(frame.into())
                    .id("avatar-playing")
                    .absolute()
                    .inset_0()
                    .into_any_element()
            });
        tile(
            picture(sized(&source.still, size, window).into())
                .id("avatar")
                .with_fallback(initials)
                .into_any_element(),
            playing,
        )
    }
}
