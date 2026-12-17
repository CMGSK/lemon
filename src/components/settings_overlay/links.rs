//! Which host each site's links are sent through, so they embed.

use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::*;

use super::FIELD_WIDTH;
use super::layout::{matches_query, reset_button, row, section};
use crate::design::tokens::Tokens;
use crate::link_rewrite::{Replacement, Site};
use crate::settings::AppSettings;

/// Dropdown keys besides the preset hosts, which always hold a dot.
const OFF: &str = "off";
const RANDOM: &str = "random";
const CUSTOM: &str = "custom";

pub(super) fn sections(query: &str, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    Site::ALL
        .into_iter()
        .filter_map(|site| site_section(site, query, window, cx))
        .collect()
}

fn site_section(site: Site, query: &str, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !matches_query(query, &["links", "embed", "rewrite", "domain", site.name()]) {
        return None;
    }
    let current = replacement(site, cx).clone();
    let mut rows = vec![
        row(
            "Replace links with",
            Some("Send matching links through an embed-friendly host."),
            choice_control(site, &current, cx),
            cx,
        )
        .into_any_element(),
    ];

    if let Replacement::Custom(host) = &current {
        rows.push(
            row(
                "Custom domain",
                Some("The host that takes the place of the site's own."),
                custom_input(site, host, window, cx),
                cx,
            )
            .into_any_element(),
        );
    }

    Some(section(Some(site.name()), rows, cx))
}

fn choice_control(site: Site, current: &Replacement, cx: &App) -> impl IntoElement + use<> {
    let t = Tokens::get(cx);
    let current_key: SharedString = match current {
        Replacement::Off => OFF.into(),
        Replacement::Preset(host) => host.clone().into(),
        Replacement::Random => RANDOM.into(),
        Replacement::Custom(_) => CUSTOM.into(),
    };
    let options: Vec<(SharedString, SharedString)> =
        std::iter::once((SharedString::from(OFF), SharedString::from("Don't replace")))
            .chain(
                site.presets()
                    .iter()
                    .map(|&host| (SharedString::from(host), SharedString::from(host))),
            )
            .chain([
                (SharedString::from(RANDOM), SharedString::from("Random")),
                (
                    SharedString::from(CUSTOM),
                    SharedString::from("Custom domain"),
                ),
            ])
            .collect();

    let current_label = options
        .iter()
        .find(|(key, _)| *key == current_key)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| "Don't replace".into());

    let reset = reset_button(
        SharedString::from(format!("links-{}-reset", site.name())),
        *current != Replacement::Off,
        cx,
        move |_, cx| set(site, Replacement::Off, cx),
    );

    let dropdown = div()
        .w(FIELD_WIDTH)
        .max_w_full()
        .rounded(t.control_radius())
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(
            Button::new(SharedString::from(format!("links-{}", site.name())))
                .w_full()
                .ghost()
                .small()
                .label(current_label)
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    options.iter().fold(menu, |menu, (key, label)| {
                        let checked = *key == current_key;
                        let key = key.clone();
                        menu.item(PopupMenuItem::new(label.clone()).checked(checked).on_click(
                            move |_, _, cx| {
                                let chosen = match key.as_ref() {
                                    OFF => Replacement::Off,
                                    RANDOM => Replacement::Random,
                                    // Picking it again keeps what was typed.
                                    CUSTOM => match replacement(site, cx) {
                                        custom @ Replacement::Custom(_) => custom.clone(),
                                        _ => Replacement::Custom(String::new()),
                                    },
                                    host => Replacement::Preset(host.to_owned()),
                                };
                                set(site, chosen, cx);
                            },
                        ))
                    })
                }),
        );

    h_flex()
        .items_center()
        .gap(px(8.))
        .children(reset)
        .child(dropdown)
}

fn custom_input(
    site: Site,
    host: &str,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let key = SharedString::from(format!("links-custom-{}", site.name()));
    let initial = host.to_owned();
    let state = window.use_keyed_state(key, cx, |window, cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder("fxtwitter.com")
        });
        let subscription = cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                if *replacement(site, cx) != Replacement::Custom(value.clone()) {
                    set(site, Replacement::Custom(value), cx);
                }
            }
        });
        (input, subscription)
    });
    let input = state.read(cx).0.clone();
    if !input.read(cx).focus_handle(cx).is_focused(window)
        && input.read(cx).value().as_str() != host
    {
        let value = host.to_owned();
        input.update(cx, |input, cx| input.set_value(value, window, cx));
    }
    let t = Tokens::get(cx);
    div()
        .w(FIELD_WIDTH)
        .max_w_full()
        .rounded(t.control_radius())
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(Input::new(&input).appearance(false).small())
}

fn replacement(site: Site, cx: &App) -> &Replacement {
    AppSettings::get(cx).links.get(site)
}

fn set(site: Site, replacement: Replacement, cx: &mut App) {
    AppSettings::update(cx, |settings| *settings.links.get_mut(site) = replacement);
}
