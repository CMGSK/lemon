use gpui_kit::*;

use super::example::{Example, held};
use super::group::Group;
use crate::settings::overlay::layout::field_slot;
use lemon_components::choice::{Blocked, RadioGroup, Segmented, Switch};
use lemon_components::field::Select;

pub(super) const GROUP: Group = Group {
    title: "Choices",
    terms: &[
        "switch",
        "segmented",
        "radio",
        "select",
        "dropdown",
        "toggle",
    ],
    examples,
};

const FRAME_RATES: [(u8, &str); 3] = [(15, "15"), (30, "30"), (60, "60")];
const REASON: &str = "Needs a faster connection";

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (on, set_on) = held("design-switch-on", true, window, cx);
    let (rate, set_rate) = held("design-segment", 30_u8, window, cx);
    let (limited, set_limited) = held("design-segment-limited", 15_u8, window, cx);
    let (detail, set_detail) = held("design-radio", 0_u8, window, cx);
    let (host, set_host) = held("design-select", 0_u8, window, cx);
    vec![
        Example::new("Switch")
            .note("Applies right away.")
            .child(
                Switch::new("design-switch", "Example switch", on)
                    .on_toggle(move |on, _, cx| set_on(on, cx)),
            )
            .child(Switch::new("design-switch-off", "Disabled, off", false).disabled(true))
            .child(Switch::new("design-switch-locked", "Disabled, on", true).disabled(true))
            .into_any_element(),
        Example::new("Segmented")
            .note("Two to four short options. Hover a blocked one for the reason.")
            .child(
                Segmented::new("design-rates", FRAME_RATES, rate)
                    .on_select(move |rate, _, cx| set_rate(rate, cx)),
            )
            .child(
                Segmented::new("design-rates-limited", FRAME_RATES, limited)
                    .blocked(|rate| (rate == 60).then_some(REASON))
                    .on_select(move |rate, _, cx| set_limited(rate, cx)),
            )
            .into_any_element(),
        Example::new("Radio group")
            .note("For options that need more room.")
            .child(
                RadioGroup::new(
                    "design-detail",
                    [
                        (0, "Smooth video"),
                        (1, "Sharp text"),
                        (2, "Original quality"),
                    ],
                    detail,
                )
                .blocked(|option| {
                    (option == 2).then_some(Blocked {
                        tag: "Unavailable",
                        reason: REASON,
                    })
                })
                .on_select(move |option, _, cx| set_detail(option, cx)),
            )
            .into_any_element(),
        Example::new("Select")
            .note("For longer lists.")
            .child(field_slot(
                Select::new(
                    "design-host",
                    "Example select",
                    [(0, "Don't replace"), (1, "Random"), (2, "Custom domain")],
                    host,
                )
                .on_select(move |option, _, cx| set_host(option, cx)),
            ))
            .into_any_element(),
    ]
}
