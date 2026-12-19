//! Built-in and imported themes grouped by family for the Appearance picker.

use gpui_kit::{Hsla, SharedString};

use crate::design::tokens::{CustomTheme, DarkTheme, LightTheme, Mode};
use crate::settings::Settings;

/// One theme, for the mode it was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ThemeRef {
    Dark(DarkTheme),
    Light(LightTheme),
    Custom { id: String, mode: Mode },
}

impl ThemeRef {
    /// The theme `settings` shows in `mode`.
    pub(super) fn active(settings: &Settings, mode: Mode) -> Self {
        let custom = match mode {
            Mode::Dark => settings.active_dark_custom.as_deref(),
            Mode::Light => settings.active_light_custom.as_deref(),
        }
        .filter(|id| {
            settings
                .custom_themes
                .iter()
                .any(|t| t.id == *id && t.appearance == mode)
        });
        match (custom, mode) {
            (Some(id), _) => Self::Custom {
                id: id.to_owned(),
                mode,
            },
            (None, Mode::Dark) => Self::Dark(settings.dark_theme),
            (None, Mode::Light) => Self::Light(settings.light_theme),
        }
    }

    pub(super) fn apply(&self, settings: &mut Settings) {
        match self {
            Self::Dark(theme) => {
                settings.dark_theme = *theme;
                settings.active_dark_custom = None;
            }
            Self::Light(theme) => {
                settings.light_theme = *theme;
                settings.active_light_custom = None;
            }
            Self::Custom { id, mode } => match mode {
                Mode::Dark => settings.active_dark_custom = Some(id.clone()),
                Mode::Light => settings.active_light_custom = Some(id.clone()),
            },
        }
        settings.lemon = false;
    }
}

pub(super) struct Variant {
    /// What tells it from its siblings in one mode: "Hard", "Mocha".
    pub(super) label: SharedString,
    pub(super) theme: ThemeRef,
    /// Window, sheet, ink and accent.
    pub(super) swatches: [Hsla; 4],
}

pub(super) struct Family {
    pub(super) name: SharedString,
    dark: Vec<Variant>,
    light: Vec<Variant>,
}

impl Family {
    pub(super) fn variants(&self, mode: Mode) -> &[Variant] {
        match mode {
            Mode::Dark => &self.dark,
            Mode::Light => &self.light,
        }
    }

    pub(super) fn title(&self, variant: &Variant) -> SharedString {
        if variant.label.is_empty() || variant.label == "Default" {
            self.name.clone()
        } else {
            format!("{} {}", self.name, variant.label).into()
        }
    }

    pub(super) fn matches(&self, query: &str) -> bool {
        let hit = |text: &str| text.to_lowercase().contains(query);
        hit(&self.name) || self.dark.iter().chain(&self.light).any(|v| hit(&v.label))
    }
}

/// The built-in families, then the imported themes grouped by the extension
/// or file they came from, in the order they were added.
pub(super) fn families(settings: &Settings) -> Vec<Family> {
    let builtin =
        |name: &str, labels: &[(&str, &str)], dark: &[DarkTheme], light: &[LightTheme]| {
            let variant = |label: &str, theme, swatches| Variant {
                label: label.to_owned().into(),
                theme,
                swatches,
            };
            Family {
                name: name.to_owned().into(),
                dark: labels
                    .iter()
                    .zip(dark)
                    .map(|((l, _), t)| variant(l, ThemeRef::Dark(*t), t.swatches()))
                    .collect(),
                light: labels
                    .iter()
                    .zip(light)
                    .map(|((_, l), t)| variant(l, ThemeRef::Light(*t), t.swatches()))
                    .collect(),
            }
        };
    let mut out = vec![
        builtin(
            "Lemon",
            &[("Default", "Paper")],
            &[DarkTheme::Default],
            &[LightTheme::Default],
        ),
        builtin(
            "Gruvbox",
            &[("Hard", "Hard"), ("Medium", "Medium"), ("Soft", "Soft")],
            &[
                DarkTheme::GruvboxHard,
                DarkTheme::GruvboxMedium,
                DarkTheme::GruvboxSoft,
            ],
            &[
                LightTheme::GruvboxHard,
                LightTheme::GruvboxMedium,
                LightTheme::GruvboxSoft,
            ],
        ),
    ];

    let mut groups: Vec<(&str, Vec<&CustomTheme>)> = Vec::new();
    for theme in &settings.custom_themes {
        let key = theme.source.as_deref().unwrap_or(&theme.id);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(theme),
            None => groups.push((key, vec![theme])),
        }
    }
    out.extend(groups.into_iter().map(|(key, group)| imported(key, &group)));
    out
}

fn imported(key: &str, group: &[&CustomTheme]) -> Family {
    let names: Vec<&str> = group.iter().map(|t| t.name.as_str()).collect();
    let (name, labels) = split_names(&names, key);
    let mut family = Family {
        name: name.into(),
        dark: Vec::new(),
        light: Vec::new(),
    };
    for (theme, label) in group.iter().zip(labels) {
        let variant = Variant {
            label: label.into(),
            theme: ThemeRef::Custom {
                id: theme.id.clone(),
                mode: theme.appearance,
            },
            swatches: theme.swatches(),
        };
        match theme.appearance {
            Mode::Dark => family.dark.push(variant),
            Mode::Light => family.light.push(variant),
        }
    }
    family
}

/// Splits the names of one extension's themes into the family name they
/// share and what is left of each: "Catppuccin Mocha" and "Catppuccin Latte"
/// are Catppuccin's "Mocha" and "Latte". A trailing "Dark" or "Light" stays
/// with the variant, so "Gruvbox Dark Hard" and "Gruvbox Light Hard" are both
/// Gruvbox's "Hard".
fn split_names(names: &[&str], key: &str) -> (String, Vec<String>) {
    if let [name] = names {
        return ((*name).to_owned(), vec![String::new()]);
    }
    let words: Vec<Vec<&str>> = names
        .iter()
        .map(|n| n.split_whitespace().collect())
        .collect();
    let mut shared = words.iter().map(Vec::len).min().unwrap_or(0);
    for (i, word) in words[0].iter().enumerate().take(shared) {
        if words.iter().any(|w| !w[i].eq_ignore_ascii_case(word)) {
            shared = i;
            break;
        }
    }
    while shared > 0 && is_mode_word(words[0][shared - 1]) {
        shared -= 1;
    }
    let family = match shared {
        0 => key
            .rsplit('.')
            .next()
            .unwrap_or(key)
            .replace(['-', '_'], " "),
        n => words[0][..n].join(" "),
    };
    let labels = words
        .iter()
        .map(|w| {
            let rest = &w[shared..];
            let kept: Vec<&str> = rest.iter().copied().filter(|w| !is_mode_word(w)).collect();
            match (kept.is_empty(), rest.is_empty()) {
                (false, _) => kept.join(" "),
                (true, false) => rest.join(" "),
                (true, true) => "Default".to_owned(),
            }
        })
        .collect();
    (family, labels)
}

fn is_mode_word(word: &str) -> bool {
    word.eq_ignore_ascii_case("dark") || word.eq_ignore_ascii_case("light")
}

#[cfg(test)]
mod tests {
    use crate::design::tokens::{CustomPalette, CustomTheme, DarkTheme, LightTheme, Mode};
    use crate::settings::{Settings, ThemeChoice};

    use super::{families, split_names};

    fn imported(id: &str, name: &str, mode: Mode) -> CustomTheme {
        CustomTheme {
            id: id.into(),
            name: name.into(),
            appearance: mode,
            source: Some("Catppuccin.catppuccin-vsc".into()),
            palette: CustomPalette {
                window: 0,
                sheet: 0,
                raised: 0,
                well: 0,
                capsule: 0,
                ink: 0,
                ink_muted: 0,
                ink_faint: 0,
                accent: 0,
                online: 0,
                idle: 0,
                danger: 0,
                link: 0,
            },
        }
    }

    fn dark_settings() -> Settings {
        Settings {
            theme: ThemeChoice::Dark,
            ..Settings::default()
        }
    }

    #[test]
    fn names_split_into_the_family_and_its_variants() {
        let (family, labels) = split_names(&["Catppuccin Mocha", "Catppuccin Latte"], "x.y");
        assert_eq!(family, "Catppuccin");
        assert_eq!(labels, ["Mocha", "Latte"]);

        let (family, labels) =
            split_names(&["Gruvbox Material Dark", "Gruvbox Material Light"], "x.y");
        assert_eq!(family, "Gruvbox Material");
        assert_eq!(labels, ["Dark", "Light"]);

        let (family, labels) = split_names(&["Dark Hard", "Light Soft"], "jdinhlife.gruvbox");
        assert_eq!(family, "gruvbox");
        assert_eq!(labels, ["Hard", "Soft"]);
    }

    #[test]
    fn a_variant_sets_its_mode_alone() {
        let mut settings = dark_settings();
        let all = families(&settings);
        let gruvbox = &all[1];
        gruvbox.variants(Mode::Dark)[0].theme.apply(&mut settings);
        assert_eq!(settings.dark_theme, DarkTheme::GruvboxHard);
        assert_eq!(settings.light_theme, LightTheme::Default);

        // Dark hard with light soft, from the one family.
        gruvbox.variants(Mode::Light)[2].theme.apply(&mut settings);
        assert_eq!(settings.dark_theme, DarkTheme::GruvboxHard);
        assert_eq!(settings.light_theme, LightTheme::GruvboxSoft);
        assert_eq!(settings.mode(), Mode::Dark);
    }

    #[test]
    fn imported_themes_group_by_extension() {
        let mut settings = dark_settings();
        settings.custom_themes = vec![
            imported("mocha", "Catppuccin Mocha", Mode::Dark),
            imported("frappe", "Catppuccin Frappé", Mode::Dark),
            imported("latte", "Catppuccin Latte", Mode::Light),
        ];
        let all = families(&settings);
        let catppuccin = &all[2];
        assert_eq!(&*catppuccin.name, "Catppuccin");
        assert_eq!(catppuccin.variants(Mode::Dark).len(), 2);
        assert_eq!(catppuccin.variants(Mode::Light).len(), 1);

        catppuccin.variants(Mode::Dark)[0]
            .theme
            .apply(&mut settings);
        catppuccin.variants(Mode::Light)[0]
            .theme
            .apply(&mut settings);
        assert_eq!(settings.active_dark_custom.as_deref(), Some("mocha"));
        assert_eq!(settings.active_light_custom.as_deref(), Some("latte"));
    }

    #[test]
    fn a_light_only_family_sets_light_and_keeps_the_mode() {
        let mut settings = dark_settings();
        settings.custom_themes = vec![imported("latte", "Catppuccin Latte", Mode::Light)];
        let all = families(&settings);
        assert!(all[2].variants(Mode::Dark).is_empty());
        all[2].variants(Mode::Light)[0].theme.apply(&mut settings);
        assert_eq!(settings.mode(), Mode::Dark);
        assert_eq!(settings.active_light_custom.as_deref(), Some("latte"));
        assert_eq!(settings.dark_theme, DarkTheme::Default);
    }
}
