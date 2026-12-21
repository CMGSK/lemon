mod avatars;
mod badges;
mod buttons;
mod choices;
mod example;
mod fields;
mod group;
mod icon_buttons;
mod levels;
mod messages;
mod surfaces;
#[cfg(test)]
mod tests;
mod tokens;

use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::layout::matches_query;
use group::{Group, group};

const GROUPS: [Group; 10] = [
    buttons::GROUP,
    icon_buttons::GROUP,
    choices::GROUP,
    fields::GROUP,
    levels::GROUP,
    messages::GROUP,
    badges::GROUP,
    surfaces::GROUP,
    avatars::GROUP,
    tokens::GROUP,
];

pub(super) fn sections(query: &str, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let shown: Vec<_> = GROUPS
        .iter()
        .filter(|group| {
            matches_query(query, &["design system", "components", group.title])
                || matches_query(query, group.terms)
        })
        .collect();
    if shown.is_empty() {
        return Vec::new();
    }
    let searching = !query.is_empty();
    let groups: Vec<_> = shown
        .into_iter()
        .map(|shown| group(shown, searching, window, cx))
        .collect();
    vec![v_flex().w_full().children(groups).into_any_element()]
}
