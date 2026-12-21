use gpui_kit::component::{
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::*;

use super::layout::{field_slot, matches_query};
use crate::chat::link_rewrite::{Replacement, Site};
use crate::settings::AppSettings;
use lemon_components::card::{Card, SettingRow};
use lemon_components::field::{Select, TextField};

const OFF: &str = "off";
const RANDOM: &str = "random";
const CUSTOM: &str = "custom";

pub(super) fn sections(query: &str, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let rows: Vec<_> = Site::ALL
        .into_iter()
        .filter(|site| {
            matches_query(
                query,
                &[
                    "links",
                    "embed",
                    "preview",
                    "replace",
                    "domain",
                    site.name(),
                ],
            )
        })
        .map(|site| site_row(site, window, cx).into_any_element())
        .collect();
    match rows.is_empty() {
        true => Vec::new(),
        false => vec![Card::new().rows(rows).into_any_element()],
    }
}

fn site_row(site: Site, window: &mut Window, cx: &mut App) -> SettingRow {
    let current = replacement(site, cx).clone();
    let custom = match &current {
        Replacement::Custom(host) => Some(custom_field(site, host, window, cx)),
        _ => None,
    };
    let control = v_flex()
        .gap(px(6.))
        .child(site_select(site, &current))
        .children(custom);
    SettingRow::new(site.name(), field_slot(control))
}

fn site_select(site: Site, current: &Replacement) -> Select<SharedString> {
    let selected: SharedString = match current {
        Replacement::Off => OFF.into(),
        Replacement::Preset(host) => host.clone().into(),
        Replacement::Random => RANDOM.into(),
        Replacement::Custom(_) => CUSTOM.into(),
    };
    let presets = site.presets().iter().map(|&host| (host, host));
    let options = std::iter::once((OFF, "Off"))
        .chain(presets)
        .chain([(RANDOM, "Random"), (CUSTOM, "Custom domain")])
        .map(|(key, label)| (SharedString::from(key), label));
    Select::new(
        SharedString::from(format!("links-{}", site.name())),
        format!("Replace {} links with", site.name()),
        options,
        selected,
    )
    .on_select(move |key, _, cx| {
        let chosen = match key.as_ref() {
            OFF => Replacement::Off,
            RANDOM => Replacement::Random,
            CUSTOM => match replacement(site, cx) {
                custom @ Replacement::Custom(_) => custom.clone(),
                _ => Replacement::Custom(String::new()),
            },
            host => Replacement::Preset(host.to_owned()),
        };
        set(site, chosen, cx);
    })
}

fn custom_field(site: Site, host: &str, window: &mut Window, cx: &mut App) -> TextField {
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
    TextField::new(&input).label(format!("Custom domain for {} links", site.name()))
}

fn replacement(site: Site, cx: &App) -> &Replacement {
    AppSettings::get(cx).links.get(site)
}

fn set(site: Site, replacement: Replacement, cx: &mut App) {
    AppSettings::update(cx, |settings| *settings.links.get_mut(site) = replacement);
}
