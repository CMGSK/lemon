use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::components::presence::Presence;
use crate::components::user_avatar::{AvatarSource, UserAvatar};

/// An avatar with a dot at its bottom right for the person's presence.
#[derive(IntoElement)]
pub struct PresenceAvatar {
    name: SharedString,
    source: Option<AvatarSource>,
    presence: Presence,
    size: Pixels,
    /// The background behind the avatar, which rings the dot.
    ring: Hsla,
}

impl PresenceAvatar {
    pub fn new(
        name: SharedString,
        source: Option<AvatarSource>,
        presence: Presence,
        size: Pixels,
        ring: Hsla,
    ) -> Self {
        Self {
            name,
            source,
            presence,
            size,
            ring,
        }
    }
}

impl RenderOnce for PresenceAvatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .relative()
            .flex_none()
            .child(UserAvatar::new(self.name, self.source).size(self.size))
            .child(presence_dot(self.presence, px(10.), self.ring, cx))
    }
}

/// The dot itself, at the bottom right of what it is in.
pub fn presence_dot(presence: Presence, size: Pixels, ring: Hsla, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match presence {
        Presence::Online => theme.success,
        Presence::Idle => theme.warning,
        Presence::Busy => theme.danger,
        Presence::Offline => theme.muted_foreground,
    };
    div()
        .absolute()
        .bottom_0()
        .right_0()
        .size(size)
        .rounded_full()
        .border(size * 0.2)
        .border_color(ring)
        .bg(color)
}
