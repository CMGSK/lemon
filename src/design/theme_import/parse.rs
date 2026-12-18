use std::collections::HashMap;

use anyhow::{Context as _, bail};
use serde_json::{Map, Value};

use crate::design::tokens::{
    CustomPalette, CustomTheme, Mode, blend_rgb, contrast_ratio, relative_luminance,
};

/// Parses one or more themes from a JSON / JSONC string. Supports:
/// - VS Code theme JSON (`colors` + optional `tokenColors`, `type`)
/// - Flat theme JSON (`version`, `name`, `appearance`, `colors`)
/// - Lemon exported theme JSON (`name`, `appearance`, `palette`)
/// - A JSON array of any of the above.
pub fn parse_json_themes(
    raw: &str,
    fallback_name: Option<&str>,
    source: Option<&str>,
) -> anyhow::Result<Vec<CustomTheme>> {
    let cleaned = strip_jsonc(raw);
    let value: Value = serde_json::from_str(&cleaned).context("Couldn't parse theme JSON")?;
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                bail!("Theme JSON array is empty.");
            }
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.into_iter().enumerate() {
                let fallback = fallback_name.map(|n| format!("{n} {}", i + 1));
                out.push(parse_theme_value(&item, fallback.as_deref(), None, source)?);
            }
            Ok(out)
        }
        other => Ok(vec![parse_theme_value(
            &other,
            fallback_name,
            None,
            source,
        )?]),
    }
}

pub(super) fn parse_theme_value(
    value: &Value,
    fallback_name: Option<&str>,
    ui_theme_hint: Option<&str>,
    source: Option<&str>,
) -> anyhow::Result<CustomTheme> {
    let obj = value
        .as_object()
        .context("Theme JSON must be a JSON object")?;

    // 1. Direct Lemon `CustomTheme` JSON (`palette` object with 13 hex/u32 fields).
    if obj.get("palette").is_some_and(Value::is_object)
        && let Ok(mut theme) = serde_json::from_value::<CustomTheme>(value.clone())
    {
        if theme.name.trim().is_empty() {
            theme.name = fallback_name.unwrap_or("Custom theme").to_owned();
        }
        if theme.id.trim().is_empty() {
            theme.id = make_id(source, &theme.name);
        }
        if theme.source.is_none() {
            theme.source = source.map(str::to_owned);
        }
        return Ok(theme);
    }

    let name = obj
        .get("name")
        .or_else(|| obj.get("label"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(fallback_name)
        .unwrap_or("Imported theme")
        .to_owned();

    // Collect color entries from `colors`, `palette`, or top-level string values.
    let color_map = extract_color_map(obj);
    let token_colors = extract_token_colors(obj);
    if color_map.is_empty() && token_colors.is_empty() {
        bail!("Theme JSON has no recognizable `colors` entries.");
    }

    let explicit_mode = obj
        .get("appearance")
        .or_else(|| obj.get("type"))
        .or_else(|| obj.get("uiTheme"))
        .and_then(Value::as_str)
        .and_then(parse_mode)
        .or_else(|| ui_theme_hint.and_then(parse_mode));

    // Resolve sheet (primary surface) first so we can infer dark/light and
    // composite translucent colors cleanly.
    let tentative_sheet = pick_color(
        &color_map,
        &[
            "sheet",
            "editor.background",
            "background",
            "surface",
            "panel.background",
            "sidebar.background",
            "card",
        ],
        if explicit_mode == Some(Mode::Light) {
            0xf6f6f8
        } else {
            0x1a1b22
        },
    );

    let mode = explicit_mode.unwrap_or_else(|| {
        if relative_luminance(tentative_sheet.unwrap_or(0x1a1b22)) > 0.42 {
            Mode::Light
        } else {
            Mode::Dark
        }
    });

    let defaults = default_palette(mode);
    let sheet = tentative_sheet.unwrap_or(defaults.sheet);

    let mut window = pick_color(
        &color_map,
        &[
            "window",
            "activitybar.background",
            "titlebar.activebackground",
            "sidebar.background",
            "sidebar",
            "statusbar.background",
            "background",
        ],
        sheet,
    )
    .unwrap_or_else(|| default_window_from_sheet(sheet, mode));
    if color_distance(window, sheet) < 2 {
        window = default_window_from_sheet(sheet, mode);
    }

    let mut raised = pick_color(
        &color_map,
        &[
            "raised",
            "editorwidget.background",
            "menu.background",
            "dropdown.background",
            "notifications.background",
            "popover",
            "card",
            "sidebar.background",
        ],
        sheet,
    )
    .unwrap_or_else(|| default_raised_from_sheet(sheet, mode));
    if color_distance(raised, sheet) < 2 {
        raised = default_raised_from_sheet(sheet, mode);
    }

    let mut well = pick_color(
        &color_map,
        &[
            "well",
            "input.background",
            "input",
            "terminal.background",
            "sidebarsectionheader.background",
            "muted",
            "secondary",
        ],
        sheet,
    )
    .unwrap_or_else(|| default_well_from_sheet(sheet, mode));
    if color_distance(well, sheet) < 2 {
        well = default_well_from_sheet(sheet, mode);
    }

    let raw_ink = pick_color(
        &color_map,
        &[
            "ink",
            "editor.foreground",
            "foreground",
            "sidebar.foreground",
            "text",
        ],
        sheet,
    )
    .unwrap_or(defaults.ink);
    let ink = ensure_ink_contrast(raw_ink, sheet, mode);

    let mut capsule = pick_color(
        &color_map,
        &[
            "capsule",
            "list.activeselectionbackground",
            "list.inactiveselectionbackground",
            "tab.activebackground",
            "secondary",
            "accent.background",
        ],
        sheet,
    )
    .unwrap_or_else(|| default_capsule_from_sheet(sheet, ink, mode));
    if color_distance(capsule, sheet) < 10 {
        capsule = default_capsule_from_sheet(sheet, ink, mode);
    }

    let ink_muted = pick_color(
        &color_map,
        &[
            "ink_muted",
            "inkmuted",
            "mutedforeground",
            "muted.foreground",
            "descriptionforeground",
            "tab.inactiveforeground",
            "sidebar.foreground",
        ],
        sheet,
    )
    .filter(|&c| contrast_ratio(c, sheet) >= 2.6 && color_distance(c, ink) > 8)
    .unwrap_or_else(|| blend_rgb(ink, sheet, 0.34));

    let ink_faint = pick_color(
        &color_map,
        &[
            "ink_faint",
            "inkfaint",
            "editorlinenumber.foreground",
            "disabledforeground",
            "input.placeholderforeground",
            "subtleforeground",
        ],
        sheet,
    )
    .filter(|&c| contrast_ratio(c, sheet) >= 1.8 && color_distance(c, sheet) > 20)
    .unwrap_or_else(|| blend_rgb(ink, sheet, 0.56));

    let accent = pick_chromatic_color(
        &color_map,
        &[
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
        ],
        sheet,
    )
    .or_else(|| pick_chromatic_from_tokens(&token_colors, sheet))
    .unwrap_or(defaults.accent);

    let online = pick_color(
        &color_map,
        &[
            "online",
            "success",
            "terminal.ansigreen",
            "terminal.ansibrightgreen",
            "gitdecoration.addedresourceforeground",
            "charts.green",
            "editorgutter.addedbackground",
        ],
        sheet,
    )
    .unwrap_or(defaults.online);

    let idle = pick_color(
        &color_map,
        &[
            "idle",
            "warning",
            "terminal.ansiyellow",
            "terminal.ansibrightyellow",
            "editorwarning.foreground",
            "charts.yellow",
            "gitdecoration.modifiedresourceforeground",
        ],
        sheet,
    )
    .unwrap_or(defaults.idle);

    let danger = pick_color(
        &color_map,
        &[
            "danger",
            "destructive",
            "error",
            "terminal.ansired",
            "terminal.ansibrightred",
            "editorerror.foreground",
            "errorforeground",
            "charts.red",
        ],
        sheet,
    )
    .unwrap_or(defaults.danger);

    let link = pick_color(
        &color_map,
        &[
            "link",
            "info",
            "textlink.foreground",
            "textlink.activeforeground",
            "terminal.ansiblue",
            "terminal.ansibrightblue",
            "terminal.ansicyan",
            "charts.blue",
        ],
        sheet,
    )
    .filter(|&c| contrast_ratio(c, sheet) >= 2.4)
    .unwrap_or(accent);

    let id = make_id(source, &name);
    Ok(CustomTheme {
        id,
        name,
        appearance: mode,
        source: source.map(str::to_owned),
        palette: CustomPalette {
            window,
            sheet,
            raised,
            well,
            capsule,
            ink,
            ink_muted,
            ink_faint,
            accent,
            online,
            idle,
            danger,
            link,
        },
    })
}

fn extract_color_map(obj: &Map<String, Value>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let source_obj = obj
        .get("colors")
        .and_then(Value::as_object)
        .or_else(|| obj.get("palette").and_then(Value::as_object))
        .unwrap_or(obj);
    for (k, v) in source_obj {
        if let Some(s) = v.as_str() {
            let norm = normalize_key(k);
            map.insert(norm, s.trim().to_owned());
        }
    }
    map
}

fn extract_token_colors(obj: &Map<String, Value>) -> Vec<String> {
    let Some(list) = obj.get("tokenColors").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut preferred = Vec::new();
    let mut others = Vec::new();
    for entry in list {
        let Some(fg) = entry
            .get("settings")
            .and_then(|s| s.get("foreground"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let scope_text = match entry.get("scope") {
            Some(Value::String(s)) => s.to_ascii_lowercase(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase(),
            _ => String::new(),
        };
        if scope_text.contains("keyword")
            || scope_text.contains("function")
            || scope_text.contains("entity.name")
            || scope_text.contains("constant")
        {
            preferred.push(fg.trim().to_owned());
        } else {
            others.push(fg.trim().to_owned());
        }
    }
    preferred.extend(others);
    preferred
}

fn normalize_key(key: &str) -> String {
    key.trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], ".")
        .trim_start_matches('.')
        .to_owned()
}

fn pick_color(map: &HashMap<String, String>, keys: &[&str], backdrop: u32) -> Option<u32> {
    for &key in keys {
        let norm = normalize_key(key);
        if let Some(raw) = map.get(&norm)
            && let Some(rgb) = parse_color(raw, backdrop)
        {
            return Some(rgb);
        }
        // Also try dot-stripped camelCase matches (e.g. `mutedForeground` -> `mutedforeground`).
        let flat = norm.replace('.', "");
        if flat != norm
            && let Some(raw) = map.get(&flat)
            && let Some(rgb) = parse_color(raw, backdrop)
        {
            return Some(rgb);
        }
    }
    None
}

fn pick_chromatic_color(
    map: &HashMap<String, String>,
    keys: &[&str],
    backdrop: u32,
) -> Option<u32> {
    let mut fallback = None;
    for &key in keys {
        let norm = normalize_key(key);
        let candidate = map
            .get(&norm)
            .or_else(|| map.get(&norm.replace('.', "")))
            .and_then(|raw| parse_color(raw, backdrop));
        if let Some(rgb) = candidate {
            if is_chromatic(rgb) && color_distance(rgb, backdrop) >= 35 {
                return Some(rgb);
            }
            if fallback.is_none() && color_distance(rgb, backdrop) >= 25 {
                fallback = Some(rgb);
            }
        }
    }
    fallback
}

fn pick_chromatic_from_tokens(tokens: &[String], backdrop: u32) -> Option<u32> {
    tokens
        .iter()
        .filter_map(|raw| parse_color(raw, backdrop))
        .find(|&rgb| is_chromatic(rgb) && contrast_ratio(rgb, backdrop) >= 2.5)
}

fn is_chromatic(rgb: u32) -> bool {
    let r = ((rgb >> 16) & 0xff) as i32;
    let g = ((rgb >> 8) & 0xff) as i32;
    let b = (rgb & 0xff) as i32;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    (max - min) >= 36
}

fn color_distance(a: u32, b: u32) -> i32 {
    let dr = (((a >> 16) & 0xff) as i32 - ((b >> 16) & 0xff) as i32).abs();
    let dg = (((a >> 8) & 0xff) as i32 - ((b >> 8) & 0xff) as i32).abs();
    let db = ((a & 0xff) as i32 - (b & 0xff) as i32).abs();
    dr.max(dg).max(db)
}

fn default_window_from_sheet(sheet: u32, mode: Mode) -> u32 {
    match mode {
        Mode::Dark => blend_rgb(sheet, 0x000000, 0.24),
        Mode::Light => blend_rgb(sheet, 0x000000, 0.06),
    }
}

fn default_raised_from_sheet(sheet: u32, mode: Mode) -> u32 {
    match mode {
        Mode::Dark => blend_rgb(sheet, 0xffffff, 0.06),
        Mode::Light => blend_rgb(sheet, 0xffffff, 0.50),
    }
}

fn default_well_from_sheet(sheet: u32, mode: Mode) -> u32 {
    match mode {
        Mode::Dark => blend_rgb(sheet, 0x000000, 0.28),
        Mode::Light => blend_rgb(sheet, 0x000000, 0.08),
    }
}

fn default_capsule_from_sheet(sheet: u32, ink: u32, mode: Mode) -> u32 {
    match mode {
        Mode::Dark => blend_rgb(sheet, ink, 0.14),
        Mode::Light => blend_rgb(sheet, 0xffffff, 0.72),
    }
}

fn ensure_ink_contrast(ink: u32, sheet: u32, mode: Mode) -> u32 {
    if contrast_ratio(ink, sheet) >= 4.5 {
        return ink;
    }
    match mode {
        Mode::Dark => blend_rgb(ink, 0xf2f4f8, 0.7),
        Mode::Light => blend_rgb(ink, 0x16181f, 0.7),
    }
}

fn parse_mode(raw: &str) -> Option<Mode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dark" | "vs-dark" | "hc-black" | "hcdark" => Some(Mode::Dark),
        "light" | "vs" | "hc-light" | "hclight" => Some(Mode::Light),
        _ => None,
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

pub(crate) fn parse_color(raw: &str, backdrop: u32) -> Option<u32> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let (r, g, b, a) = match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                (r, g, b, 255u8)
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()? * 17;
                (r, g, b, a)
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                (r, g, b, 255u8)
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                (r, g, b, a)
            }
            _ => return None,
        };
        if a == 0 {
            return None;
        }
        let rgb = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        return Some(if a == 255 {
            rgb
        } else {
            blend_rgb(backdrop, rgb, a as f32 / 255.0)
        });
    }

    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split([',', '/', ' '])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 3 {
            return None;
        }
        let r = parts[0].parse::<f32>().ok()?.round().clamp(0., 255.) as u32;
        let g = parts[1].parse::<f32>().ok()?.round().clamp(0., 255.) as u32;
        let b = parts[2].parse::<f32>().ok()?.round().clamp(0., 255.) as u32;
        let a = parts
            .get(3)
            .and_then(|raw_a| {
                if let Some(pct) = raw_a.strip_suffix('%') {
                    pct.parse::<f32>().ok().map(|p| (p / 100.0).clamp(0., 1.))
                } else {
                    raw_a.parse::<f32>().ok().map(|v| v.clamp(0., 1.))
                }
            })
            .unwrap_or(1.0);
        if a <= 0.001 {
            return None;
        }
        let rgb = (r << 16) | (g << 8) | b;
        return Some(if a >= 0.999 {
            rgb
        } else {
            blend_rgb(backdrop, rgb, a)
        });
    }
    None
}

pub(crate) fn make_id(source: Option<&str>, name: &str) -> String {
    let slug = |s: &str| -> String {
        let mut out = String::new();
        let mut prev_dash = false;
        for ch in s.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
                prev_dash = false;
            } else if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        }
        out.trim_end_matches('-').to_owned()
    };
    let name_slug = slug(name);
    let name_part = if name_slug.is_empty() {
        "theme".to_owned()
    } else {
        name_slug
    };
    match source.map(slug).filter(|s| !s.is_empty()) {
        Some(src) => format!("{src}:{name_part}"),
        None => format!("custom:{name_part}"),
    }
}

/// Strips UTF-8 BOM, `//` and `/* */` comments, and trailing commas so VS Code
/// JSONC theme files parse cleanly with `serde_json`.
pub(crate) fn strip_jsonc(input: &str) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let bytes = input.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            no_comments.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            no_comments.push(b);
            i += 1;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            no_comments.push(b);
            i += 1;
        }
    }

    // Second pass: drop trailing commas before `}` or `]`.
    let mut out = Vec::with_capacity(no_comments.len());
    let mut j = 0;
    in_string = false;
    escaped = false;
    while j < no_comments.len() {
        let b = no_comments[j];
        if in_string {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
            j += 1;
        } else if b == b',' {
            let mut look = j + 1;
            while look < no_comments.len() && no_comments[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < no_comments.len() && matches!(no_comments[look], b'}' | b']') {
                j += 1;
            } else {
                out.push(b);
                j += 1;
            }
        } else {
            out.push(b);
            j += 1;
        }
    }

    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vscode_jsonc_theme_with_comments_and_trailing_commas() {
        let raw = r##"
        // Dracula-like theme with JSONC syntax
        {
            "name": "Dracula",
            "type": "dark",
            "colors": {
                /* core surfaces */
                "editor.background": "#282a36",
                "activityBar.background": "#21222c",
                "editorWidget.background": "#343746",
                "input.background": "#191a21",
                "editor.foreground": "#f8f8f2",
                "button.background": "#bd93f9",
                "terminal.ansiGreen": "#50fa7b",
                "terminal.ansiRed": "#ff5555",
                "textLink.foreground": "#8be9fd",
            },
        }
        "##;
        let themes = parse_json_themes(raw, None, Some("dracula.theme")).expect("parse");
        assert_eq!(themes.len(), 1);
        let t = &themes[0];
        assert_eq!(t.name, "Dracula");
        assert_eq!(t.appearance, Mode::Dark);
        assert_eq!(t.palette.sheet, 0x282a36);
        assert_eq!(t.palette.window, 0x21222c);
        assert_eq!(t.palette.raised, 0x343746);
        assert_eq!(t.palette.accent, 0xbd93f9);
        assert_eq!(t.palette.online, 0x50fa7b);
        assert_eq!(t.palette.danger, 0xff5555);
        assert_eq!(t.palette.link, 0x8be9fd);
    }

    #[test]
    fn parses_flat_light_theme_json() {
        let raw = r##"{
            "version": 1,
            "name": "Rosewood",
            "appearance": "light",
            "colors": {
                "background": "#faf4ed",
                "sidebar": "#f2e9e1",
                "card": "#fffaf3",
                "foreground": "#575279",
                "mutedForeground": "#797593",
                "accent": "#b4637a"
            }
        }"##;
        let themes = parse_json_themes(raw, None, None).expect("parse");
        assert_eq!(themes.len(), 1);
        let t = &themes[0];
        assert_eq!(t.name, "Rosewood");
        assert_eq!(t.appearance, Mode::Light);
        assert_eq!(t.palette.sheet, 0xfaf4ed);
        assert_eq!(t.palette.window, 0xf2e9e1);
        assert_eq!(t.palette.raised, 0xfffaf3);
        assert_eq!(t.palette.accent, 0xb4637a);
        assert_eq!(t.id, "custom:rosewood");
    }

    #[test]
    fn composites_alpha_colors_and_preserves_urls_in_strings() {
        assert_eq!(parse_color("#ffffff80", 0x000000), Some(0x808080));
        assert_eq!(parse_color("#00000000", 0xffffff), None);
        assert_eq!(parse_color("rgb(255, 0, 128)", 0x000000), Some(0xff0080));
        let cleaned = strip_jsonc(r#"{"url": "https://example.com//path", /* c */ "a": 1,}"#);
        let parsed: Value = serde_json::from_str(&cleaned).expect("valid json");
        assert_eq!(parsed["url"], "https://example.com//path");
    }
}
