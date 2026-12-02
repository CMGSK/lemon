use gpui_kit::component::{Sizable as _, avatar::Avatar};
use gpui_kit::*;

use crate::api::AvatarUrls;

#[derive(Clone)]
pub struct AvatarSource {
    pub still: SharedString,
    /// Set only for animated uploads.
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

/// A user's picture, or their initials when they have none. Animated
/// pictures hold still until `playing` is set.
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
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (name, size) = (self.name, self.size);
        let initials = move || {
            Avatar::new()
                .name(name.clone())
                .with_size(size)
                .into_any_element()
        };
        let Some(source) = self.source else {
            return initials();
        };
        let picture = move |url: SharedString| img(url).size(size).flex_none().rounded_full();

        let url = match (self.playing, &source.animated) {
            (true, Some(animated)) => animated.clone(),
            _ => source.still.clone(),
        };
        let still = source.still;
        picture(url)
            // `img` keeps its current frame in element state, which needs an id.
            .id("avatar")
            .with_loading(move || picture(still.clone()).into_any_element())
            .with_fallback(initials)
            .into_any_element()
    }
}
