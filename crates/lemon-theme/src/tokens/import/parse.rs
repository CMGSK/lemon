use anyhow::{Context as _, bail};
use serde_json::Value;

use super::jsonc::strip_jsonc;
use super::palette::ThemeColors;
use crate::tokens::{CustomTheme, Mode};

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
    let theme = value
        .as_object()
        .context("Theme JSON must be a JSON object")?;
    if let Some(theme) = parse_own_theme(value, fallback_name, source) {
        return Ok(theme);
    }

    let colors = ThemeColors::read(theme);
    if colors.is_empty() {
        bail!("Theme JSON has no recognizable `colors` entries.");
    }
    let text = |keys: &[&str]| keys.iter().find_map(|&key| theme.get(key))?.as_str();
    let declared = text(&["appearance", "type", "uiTheme"])
        .and_then(parse_mode)
        .or_else(|| ui_theme_hint.and_then(parse_mode));
    let name = text(&["name", "label"])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or(fallback_name)
        .unwrap_or("Imported theme");
    let (appearance, palette) = colors.palette(declared);
    Ok(CustomTheme {
        id: make_id(source, name),
        name: name.to_owned(),
        appearance,
        source: source.map(str::to_owned),
        palette,
    })
}

fn parse_own_theme(
    value: &Value,
    fallback_name: Option<&str>,
    source: Option<&str>,
) -> Option<CustomTheme> {
    value.get("palette").filter(|palette| palette.is_object())?;
    let mut theme: CustomTheme = serde_json::from_value(value.clone()).ok()?;
    if theme.name.trim().is_empty() {
        theme.name = fallback_name.unwrap_or("Custom theme").to_owned();
    }
    if theme.id.trim().is_empty() {
        theme.id = make_id(source, &theme.name);
    }
    if theme.source.is_none() {
        theme.source = source.map(str::to_owned);
    }
    Some(theme)
}

fn parse_mode(raw: &str) -> Option<Mode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dark" | "vs-dark" | "hc-black" | "hcdark" => Some(Mode::Dark),
        "light" | "vs" | "hc-light" | "hclight" => Some(Mode::Light),
        _ => None,
    }
}

pub(super) fn make_id(source: Option<&str>, name: &str) -> String {
    let source = source.map(slug).filter(|slug| !slug.is_empty());
    let name = Some(slug(name)).filter(|slug| !slug.is_empty());
    format!(
        "{}:{}",
        source.as_deref().unwrap_or("custom"),
        name.as_deref().unwrap_or("theme")
    )
}

fn slug(text: &str) -> String {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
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
}
