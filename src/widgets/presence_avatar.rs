use gpui_kit::*;

use lemon_components::avatar::{AvatarSource, UserAvatar};
use lemon_state::Presence;
use lemon_theme::tokens::Tokens;

#[derive(IntoElement)]
pub struct PresenceAvatar {
    name: SharedString,
    source: Option<AvatarSource>,
    presence: Presence,
    size: Pixels,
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
            .child(
                presence_dot(self.presence, (self.size * 0.4).max(px(8.)), self.ring, cx)
                    .bottom(px(-2.))
                    .right(px(-2.)),
            )
    }
}

pub fn presence_dot(presence: Presence, size: Pixels, ring: Hsla, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let color = match presence {
        Presence::Online => t.online,
        Presence::Idle => t.idle,
        Presence::Busy => t.danger,
        Presence::Offline => t.offline(),
    };
    let size = size.round();
    div()
        .absolute()
        .bottom_0()
        .right_0()
        .size(size)
        .p((size * 0.2).round())
        .rounded_full()
        .bg(Hsla { a: 1., ..ring })
        .child(div().size_full().rounded_full().bg(color))
}
