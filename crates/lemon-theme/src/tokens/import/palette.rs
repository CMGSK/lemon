use std::collections::HashMap;

use serde_json::{Map, Value};

use super::color::{distance, is_chromatic, parse_color};
use crate::tokens::{CustomPalette, Mode, blend_rgb, contrast_ratio, relative_luminance};

const SHEET: &[&str] = &[
    "sheet",
    "editor.background",
    "background",
    "surface",
    "panel.background",
    "sidebar.background",
    "card",
];
const WINDOW: &[&str] = &[
    "window",
    "activitybar.background",
    "titlebar.activebackground",
    "sidebar.background",
    "sidebar",
    "statusbar.background",
    "background",
];
const RAISED: &[&str] = &[
    "raised",
    "editorwidget.background",
    "menu.background",
    "dropdown.background",
    "notifications.background",
    "popover",
    "card",
    "sidebar.background",
];
const WELL: &[&str] = &[
    "well",
    "input.background",
    "input",
    "terminal.background",
    "sidebarsectionheader.background",
    "muted",
    "secondary",
];
const CAPSULE: &[&str] = &[
    "capsule",
    "list.activeselectionbackground",
    "list.inactiveselectionbackground",
    "tab.activebackground",
    "secondary",
    "accent.background",
];
const INK: &[&str] = &[
    "ink",
    "editor.foreground",
    "foreground",
    "sidebar.foreground",
    "text",
];
const INK_MUTED: &[&str] = &[
    "ink_muted",
    "inkmuted",
    "mutedforeground",
    "muted.foreground",
    "descriptionforeground",
    "tab.inactiveforeground",
    "sidebar.foreground",
];
const INK_FAINT: &[&str] = &[
    "ink_faint",
    "inkfaint",
    "editorlinenumber.foreground",
    "disabledforeground",
    "input.placeholderforeground",
    "subtleforeground",
];
const ACCENT: &[&str] = &[
    "accent",
    "primary",
    "button.background",
    "focusborder",
    "activitybarbadge.background",
    "badge.background",
    "textlink.foreground",
    "editorcursor.foreground",
    "statusbar.background",
    "list.highlightforeground",
];
const ONLINE: &[&str] = &[
    "online",
    "success",
    "terminal.ansigreen",
    "terminal.ansibrightgreen",
    "gitdecoration.addedresourceforeground",
    "charts.green",
    "editorgutter.addedbackground",
];
const IDLE: &[&str] = &[
    "idle",
    "warning",
    "terminal.ansiyellow",
    "terminal.ansibrightyellow",
    "editorwarning.foreground",
    "charts.yellow",
    "gitdecoration.modifiedresourceforeground",
];
const DANGER: &[&str] = &[
    "danger",
    "destructive",
    "error",
    "terminal.ansired",
    "terminal.ansibrightred",
    "editorerror.foreground",
    "errorforeground",
    "charts.red",
];
const LINK: &[&str] = &[
    "link",
    "info",
    "textlink.foreground",
    "textlink.activeforeground",
    "terminal.ansiblue",
    "terminal.ansibrightblue",
    "terminal.ansicyan",
    "charts.blue",
];

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xffffff;

pub(super) struct ThemeColors {
    named: HashMap<String, String>,
    syntax: Vec<String>,
}

impl ThemeColors {
    pub(super) fn read(theme: &Map<String, Value>) -> Self {
        Self {
            named: named_colors(theme),
            syntax: syntax_colors(theme),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.named.is_empty() && self.syntax.is_empty()
    }

    pub(super) fn palette(&self, declared: Option<Mode>) -> (Mode, CustomPalette) {
        let assumed = default_palette(declared.unwrap_or(Mode::Dark)).sheet;
        let own_sheet = self.pick(SHEET, assumed);
        let mode = declared.unwrap_or_else(|| {
            if relative_luminance(own_sheet.unwrap_or(assumed)) > 0.42 {
                Mode::Light
            } else {
                Mode::Dark
            }
        });
        let defaults = default_palette(mode);
        let sheet = own_sheet.unwrap_or(defaults.sheet);
        let ink = readable_ink(self.pick(INK, sheet).unwrap_or(defaults.ink), sheet, mode);
        let by_mode = |dark: (u32, f32), light: (u32, f32)| {
            let (tint, amount) = match mode {
                Mode::Dark => dark,
                Mode::Light => light,
            };
            blend_rgb(sheet, tint, amount)
        };
        let surface = |keys, apart, otherwise| {
            self.pick(keys, sheet)
                .filter(|&color| distance(color, sheet) >= apart)
                .unwrap_or(otherwise)
        };
        let accent = self
            .pick_chromatic(ACCENT, sheet)
            .or_else(|| self.syntax_accent(sheet))
            .unwrap_or(defaults.accent);

        let palette = CustomPalette {
            window: surface(WINDOW, 2, by_mode((BLACK, 0.24), (BLACK, 0.06))),
            sheet,
            raised: surface(RAISED, 2, by_mode((WHITE, 0.06), (WHITE, 0.50))),
            well: surface(WELL, 2, by_mode((BLACK, 0.28), (BLACK, 0.08))),
            capsule: surface(CAPSULE, 10, by_mode((ink, 0.14), (WHITE, 0.72))),
            ink,
            ink_muted: self
                .pick(INK_MUTED, sheet)
                .filter(|&c| contrast_ratio(c, sheet) >= 2.6 && distance(c, ink) > 8)
                .unwrap_or_else(|| blend_rgb(ink, sheet, 0.34)),
            ink_faint: self
                .pick(INK_FAINT, sheet)
                .filter(|&c| contrast_ratio(c, sheet) >= 1.8 && distance(c, sheet) > 20)
                .unwrap_or_else(|| blend_rgb(ink, sheet, 0.56)),
            accent,
            online: self.pick(ONLINE, sheet).unwrap_or(defaults.online),
            idle: self.pick(IDLE, sheet).unwrap_or(defaults.idle),
            danger: self.pick(DANGER, sheet).unwrap_or(defaults.danger),
            link: self
                .pick(LINK, sheet)
                .filter(|&c| contrast_ratio(c, sheet) >= 2.4)
                .unwrap_or(accent),
        };
        (mode, palette)
    }

    fn candidates(&self, keys: &[&str], backdrop: u32) -> impl Iterator<Item = u32> {
        keys.iter().filter_map(move |key| {
            let key = normalize_key(key);
            [key.replace('.', ""), key]
                .iter()
                .rev()
                .filter_map(|key| self.named.get(key))
                .find_map(|raw| parse_color(raw, backdrop))
        })
    }

    fn pick(&self, keys: &[&str], backdrop: u32) -> Option<u32> {
        self.candidates(keys, backdrop).next()
    }

    fn pick_chromatic(&self, keys: &[&str], backdrop: u32) -> Option<u32> {
        self.candidates(keys, backdrop)
            .find(|&rgb| is_chromatic(rgb) && distance(rgb, backdrop) >= 35)
            .or_else(|| {
                self.candidates(keys, backdrop)
                    .find(|&rgb| distance(rgb, backdrop) >= 25)
            })
    }

    fn syntax_accent(&self, backdrop: u32) -> Option<u32> {
        self.syntax
            .iter()
            .filter_map(|raw| parse_color(raw, backdrop))
            .find(|&rgb| is_chromatic(rgb) && contrast_ratio(rgb, backdrop) >= 2.5)
    }
}

fn named_colors(theme: &Map<String, Value>) -> HashMap<String, String> {
    let object = |key| theme.get(key).and_then(Value::as_object);
    object("colors")
        .or_else(|| object("palette"))
        .unwrap_or(theme)
        .iter()
        .filter_map(|(key, value)| Some((normalize_key(key), value.as_str()?.to_owned())))
        .collect()
}

fn syntax_colors(theme: &Map<String, Value>) -> Vec<String> {
    let entries = theme.get("tokenColors").and_then(Value::as_array);
    let (mut preferred, others): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let color = entry.get("settings")?.get("foreground")?.as_str()?;
            Some((is_prominent(entry.get("scope")), color.to_owned()))
        })
        .partition(|(prominent, _)| *prominent);
    preferred.extend(others);
    preferred.into_iter().map(|(_, color)| color).collect()
}

fn is_prominent(scope: Option<&Value>) -> bool {
    let matches = |scope: &str| {
        let scope = scope.to_ascii_lowercase();
        ["keyword", "function", "entity.name", "constant"]
            .iter()
            .any(|part| scope.contains(part))
    };
    match scope {
        Some(Value::String(scope)) => matches(scope),
        Some(Value::Array(scopes)) => scopes.iter().filter_map(Value::as_str).any(matches),
        _ => false,
    }
}

fn normalize_key(key: &str) -> String {
    key.trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], ".")
        .trim_start_matches('.')
        .to_owned()
}

fn readable_ink(ink: u32, sheet: u32, mode: Mode) -> u32 {
    if contrast_ratio(ink, sheet) >= 4.5 {
        return ink;
    }
    match mode {
        Mode::Dark => blend_rgb(ink, 0xf2f4f8, 0.7),
        Mode::Light => blend_rgb(ink, 0x16181f, 0.7),
    }
}

fn default_palette(mode: Mode) -> CustomPalette {
    match mode {
        Mode::Dark => CustomPalette {
            window: 0x111218,
            sheet: 0x1a1c24,
            raised: 0x222530,
            well: 0x0d0e14,
            capsule: 0x2f3342,
            ink: 0xeef1f8,
            ink_muted: 0xa6aec2,
            ink_faint: 0x6f778c,
            accent: 0x7aa2f7,
            online: 0x57d68d,
            idle: 0xf7b955,
            danger: 0xf36c7a,
            link: 0x7dcfff,
        },
        Mode::Light => CustomPalette {
            window: 0xe6e9f0,
            sheet: 0xfafbfd,
            raised: 0xffffff,
            well: 0xe1e4ec,
            capsule: 0xffffff,
            ink: 0x1b1e29,
            ink_muted: 0x565c70,
            ink_faint: 0x80879c,
            accent: 0x2e6be6,
            online: 0x279b5c,
            idle: 0xd4850c,
            danger: 0xd93848,
            link: 0x1c6dd0,
        },
    }
}
