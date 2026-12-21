use gpui_kit::*;

use super::example::Example;
use super::group::Group;
use crate::widgets::presence_avatar::PresenceAvatar;
use lemon_components::avatar::UserAvatar;
use lemon_state::Presence;
use lemon_theme::tokens::Tokens;

pub(super) const GROUP: Group = Group {
    title: "Avatars",
    terms: &["presence", "status", "picture"],
    examples,
};

const PEOPLE: [(&str, Presence); 5] = [
    ("Ada", Presence::Online),
    ("Radia", Presence::Mobile),
    ("Grace", Presence::Idle),
    ("Linus", Presence::Busy),
    ("Margaret", Presence::Offline),
];

fn examples(_: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let sheet = Tokens::get(cx).sheet;
    vec![
        Example::new("Sizes")
            .note("The shape comes from Appearance.")
            .children(
                [20., 28., 36., 48., 64.]
                    .map(|size| UserAvatar::new("Lemon".into(), None).size(px(size))),
            )
            .into_any_element(),
        Example::new("Presence")
            .note("Online, on mobile, idle, do not disturb and offline.")
            .children(PEOPLE.map(|(name, presence)| {
                PresenceAvatar::new(name.into(), None, presence, px(40.), sheet)
            }))
            .into_any_element(),
    ]
}
