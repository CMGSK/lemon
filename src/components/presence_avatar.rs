use gpui_kit::*;

use crate::components::presence::Presence;
use crate::components::user_avatar::{AvatarSource, UserAvatar};
use crate::design::tokens::Tokens;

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
            // Hangs just off the corner, so it doesn't eat into the face.
            .child(
                presence_dot(self.presence, (self.size * 0.4).max(px(8.)), self.ring, cx)
                    .bottom(px(-2.))
                    .right(px(-2.)),
            )
    }
}

/// The dot itself, at the bottom right of what it is in.
pub fn presence_dot(presence: Presence, size: Pixels, ring: Hsla, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let badge = div().absolute().bottom_0().right_0();
    let color = match presence {
        Presence::Mobile => {
            let cutout = Hsla { a: 1., ..ring };
            return badge
                .w(size * 1.05)
                .h(size * 1.3)
                .p(size * 0.2)
                .rounded(size * 0.35)
                .bg(cutout)
                .child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(size * 0.08)
                        .pt(size * 0.14)
                        .pb(size * 0.10)
                        .px(size * 0.11)
                        .rounded(size * 0.16)
                        .bg(t.online)
                        .child(div().w_full().flex_1().rounded(px(1.)).bg(cutout))
                        .child(
                            div()
                                .flex_none()
                                .size(size * 0.14)
                                .rounded_full()
                                .bg(cutout),
                        ),
                );
        }
        Presence::Online => t.online,
        Presence::Idle => t.idle,
        Presence::Busy => t.danger,
        Presence::Offline => t.offline(),
    };
    badge
        .size(size)
        .rounded_full()
        .border(size * 0.2)
        .border_color(ring)
        .bg(color)
}
