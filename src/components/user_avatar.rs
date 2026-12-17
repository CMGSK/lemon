use gpui_kit::*;

use crate::api::AvatarUrls;
use crate::design::{hue, tokens::Tokens};

/// How round an avatar's corners are, as a share of its size.
const ROUNDING: f32 = 0.3;

/// The corner radius of an avatar `size` across. Rings drawn around one use
/// it too, at their own size, so they follow the same curve.
pub fn corner(size: Pixels, cx: &App) -> Pixels {
    if Tokens::get(cx).look.rounded_edges {
        size * ROUNDING
    } else {
        px(0.)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct AvatarSource {
    pub still: SharedString,
    pub animated: Option<SharedString>,
}

impl From<AvatarUrls> for AvatarSource {
    fn from(urls: AvatarUrls) -> Self {
        Self {
            still: urls.still.into(),
            animated: urls.animated.map(Into::into),
        }
    }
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size;
        let radius = corner(size, cx);
        let t = Tokens::get(cx);
        let (fill, ink) = t.tint(hue::of(&self.name));
        let (lift, rim) = (t.capsule_shadow(), vec![t.bevel(), t.edge()]);
        let initial: SharedString = self
            .name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
            .into();
        let initials = move || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(size)
                .rounded(radius)
                .bg(fill)
                .text_size(size * 0.42)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink)
                .child(initial.clone())
                .into_any_element()
        };
        // A raised tile, like the guild rail's: lifted off the pane, with the
        // bevel drawn over the face so it catches pictures too.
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
        let picture = move |url: SharedString| img(url).size(size).flex_none().rounded(radius);

        // The animation plays over the still rather than in its place: `img`
        // draws nothing for its first moments of loading, and the still
        // showing through keeps the first hover from blinking.
        let playing = self
            .playing
            .then_some(source.animated)
            .flatten()
            .map(|animated| {
                picture(animated)
                    // `img` keeps its current frame in element state, which needs an id.
                    .id("avatar-playing")
                    .absolute()
                    .inset_0()
                    .into_any_element()
            });
        tile(
            picture(source.still)
                .id("avatar")
                .with_fallback(initials)
                .into_any_element(),
            playing,
        )
    }
}
