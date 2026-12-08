//! Which host each site's links are sent through, so they embed.

use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::*;

use crate::link_rewrite::{Replacement, Site};
use crate::settings::AppSettings;

const TITLE: &str = "Links";

/// Dropdown keys besides the preset hosts, which always hold a dot.
const OFF: &str = "off";
const RANDOM: &str = "random";
const CUSTOM: &str = "custom";

pub(super) fn page(cx: &App) -> SettingPage {
    let groups = Site::ALL.map(|site| group(site, cx));
    SettingPage::new(TITLE).groups(groups)
}

fn group(site: Site, cx: &App) -> SettingGroup {
    let item = |label: &'static str, field| {
        SettingItem::new(label, field).keywords([TITLE, site.name(), "Embed"])
    };
    let group = SettingGroup::new()
        .title(site.name())
        .item(item("Replace links with", choice_field(site)));
    match replacement(site, cx) {
        Replacement::Custom(_) => group.item(
            item("Custom domain", custom_field(site))
                .description("The host that takes the place of the site's own."),
        ),
        _ => group,
    }
}

fn choice_field(site: Site) -> SettingField<SharedString> {
    let presets = site
        .presets()
        .iter()
        .map(|&host| (host.into(), host.into()));
    let options = std::iter::once((OFF.into(), "Don't replace".into()))
        .chain(presets)
        .chain([
            (RANDOM.into(), "Random".into()),
            (CUSTOM.into(), "Custom domain".into()),
        ])
        .collect();
    SettingField::dropdown(
        options,
        move |cx| match replacement(site, cx) {
            Replacement::Off => OFF.into(),
            Replacement::Preset(host) => host.clone().into(),
            Replacement::Random => RANDOM.into(),
            Replacement::Custom(_) => CUSTOM.into(),
        },
        move |key, cx| {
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
    )
    .on_reset(
        move |cx| *replacement(site, cx) != Replacement::Off,
        move |_, cx| set(site, Replacement::Off, cx),
    )
}

fn custom_field(site: Site) -> SettingField<SharedString> {
    SettingField::input(
        move |cx| match replacement(site, cx) {
            Replacement::Custom(host) => host.clone().into(),
            _ => SharedString::default(),
        },
        move |host, cx| set(site, Replacement::Custom(host.to_string()), cx),
    )
}

fn replacement(site: Site, cx: &App) -> &Replacement {
    AppSettings::get(cx).links.get(site)
}

fn set(site: Site, replacement: Replacement, cx: &mut App) {
    AppSettings::update(cx, |settings| *settings.links.get_mut(site) = replacement);
}
