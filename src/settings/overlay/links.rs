use gpui_kit::component::input::{InputEvent, InputState};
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
    let mut card = Card::new().title(site.name()).row(
        SettingRow::new(
            "Replace links with",
            field_slot(site_select(site, &current)),
        )
        .description("Send matching links through an embed-friendly host.")
        .reset(
            SharedString::from(format!("links-{}-reset", site.name())),
            current != Replacement::Off,
            move |_, cx| set(site, Replacement::Off, cx),
        ),
    );
    if let Replacement::Custom(host) = &current {
        card = card.row(
            SettingRow::new(
                "Custom domain",
                field_slot(custom_field(site, host, window, cx)),
            )
            .description("The host that takes the place of the site's own."),
        );
    }
    Some(card.into_any_element())
}

fn site_select(site: Site, current: &Replacement) -> Select<SharedString> {
    let selected: SharedString = match current {
        Replacement::Off => OFF.into(),
        Replacement::Preset(host) => host.clone().into(),
        Replacement::Random => RANDOM.into(),
        Replacement::Custom(_) => CUSTOM.into(),
    };
    let presets = site.presets().iter().map(|&host| (host, host));
    let options = std::iter::once((OFF, "Don't replace"))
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
    TextField::new(&input).label("Custom domain")
}

fn replacement(site: Site, cx: &App) -> &Replacement {
    AppSettings::get(cx).links.get(site)
}

fn set(site: Site, replacement: Replacement, cx: &mut App) {
    AppSettings::update(cx, |settings| *settings.links.get_mut(site) = replacement);
}
