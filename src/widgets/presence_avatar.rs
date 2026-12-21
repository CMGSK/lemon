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
                presence_dot(self.presence, self.size * 0.46, self.ring, cx)
                    .bottom(px(-3.))
                    .right(px(-3.)),
            )
    }
}

fn presence_dot(presence: Presence, size: Pixels, ring: Hsla, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let ring = Hsla { a: 1., ..ring };
    let gap = (size * 0.16).round();
    let color = match presence {
        Presence::Mobile => {
            return div()
                .absolute()
                .p(gap)
                .rounded(size * 0.35)
                .bg(ring)
                .child(phone(size, t.online, ring));
        }
        Presence::Online => t.online,
        Presence::Idle => t.idle,
        Presence::Busy => t.danger,
        Presence::Offline => t.offline(),
    };
    div()
        .absolute()
        .size(size.round())
        .p(gap)
        .rounded_full()
        .bg(ring)
        .child(div().size_full().rounded_full().bg(color))
}

fn phone(size: Pixels, body: Hsla, cutout: Hsla) -> Div {
    let part = |share: f32| (size * share).round().max(px(1.));
    div()
        .w(part(0.65))
        .h(part(0.95))
        .flex()
        .flex_col()
        .items_center()
        .gap(part(0.08))
        .pt(part(0.12))
        .pb(part(0.08))
        .px(part(0.1))
        .rounded(size * 0.16)
        .bg(body)
        .child(div().w_full().flex_1().rounded(px(1.)).bg(cutout))
        .child(div().flex_none().size(part(0.14)).rounded_full().bg(cutout))
}

pub fn profile_presence_dot(presence: Presence, avatar_ring: f32, ring: Hsla, cx: &App) -> Div {
    presence_dot(presence, px(30.), ring, cx)
        .bottom(px(avatar_ring - 4.))
        .right(px(avatar_ring - 4.))
}
