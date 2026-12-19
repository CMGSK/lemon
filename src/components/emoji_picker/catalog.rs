//! What the picker lists: its sections, the rows of tiles they lay out into,
//! and what a search finds.

use emojis::{Emoji, Group, SkinTone};
use gpui_kit::assets::IconName;

/// Tiles in a row.
pub const COLUMNS: usize = 9;

pub struct Section {
    pub title: &'static str,
    pub icon: IconName,
    pub emojis: Vec<&'static Emoji>,
}

pub enum Row {
    /// The title of the section at this index.
    Header(usize),
    Tiles(Vec<&'static Emoji>),
}

/// The sections cut into rows of [`COLUMNS`], each under its title.
pub struct Layout {
    pub rows: Vec<Row>,
    /// The row each section's title is on.
    pub starts: Vec<usize>,
}

/// The newest emoji version the CDN and the system font both draw. Newer
/// emoji would show as blank tiles.
const NEWEST: (u32, u32) = (15, 1);

fn drawable(emoji: &&'static Emoji) -> bool {
    let version = emoji.emoji_version();
    (version.major(), version.minor()) <= NEWEST
}

/// The skin tones the picker cycles through, in order.
pub const TONES: [SkinTone; 6] = [
    SkinTone::Default,
    SkinTone::Light,
    SkinTone::MediumLight,
    SkinTone::Medium,
    SkinTone::MediumDark,
    SkinTone::Dark,
];

pub fn tone(index: u8) -> SkinTone {
    TONES
        .get(usize::from(index))
        .copied()
        .unwrap_or(SkinTone::Default)
}

/// Every group, after the recent picks when there are any. Emoji that come
/// in skin tones come in `tone`.
pub fn sections(recent: &[String], tone: SkinTone) -> Vec<Section> {
    let recent: Vec<_> = recent
        .iter()
        .filter_map(|emoji| emojis::get(emoji))
        .collect();
    let recent = (!recent.is_empty()).then_some(Section {
        title: "Frequently used",
        icon: IconName::Clock,
        emojis: recent,
    });
    recent
        .into_iter()
        .chain(Group::iter().map(|group| {
            let (title, icon) = describe(group);
            Section {
                title,
                icon,
                emojis: group
                    .emojis()
                    .filter(drawable)
                    .map(|emoji| toned(emoji, tone))
                    .collect(),
            }
        }))
        .collect()
}

/// The emoji whose name or shortcode holds every word of `query`, those
/// whose shortcode starts with it first.
pub fn search(query: &str, tone: SkinTone) -> Section {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(bool, &'static Emoji)> = emojis::iter()
        .filter(drawable)
        .filter(|emoji| {
            words.iter().all(|word| {
                emoji.name().contains(word) || emoji.shortcodes().any(|code| code.contains(word))
            })
        })
        .map(|emoji| {
            let leads = emoji.shortcodes().any(|code| code.starts_with(&query));
            (!leads, toned(emoji, tone))
        })
        .collect();
    found.sort_by_key(|(trails, _)| *trails);
    Section {
        title: "Results",
        icon: IconName::Search,
        emojis: found.into_iter().map(|(_, emoji)| emoji).collect(),
    }
}

pub fn layout(sections: &[Section]) -> Layout {
    let mut rows = Vec::new();
    let mut starts = Vec::with_capacity(sections.len());
    for (index, section) in sections.iter().enumerate() {
        starts.push(rows.len());
        rows.push(Row::Header(index));
        rows.extend(
            section
                .emojis
                .chunks(COLUMNS)
                .map(|chunk| Row::Tiles(chunk.to_vec())),
        );
    }
    Layout { rows, starts }
}

/// `emoji` in `tone`, when it comes in skin tones.
fn toned(emoji: &'static Emoji, tone: SkinTone) -> &'static Emoji {
    match tone {
        SkinTone::Default => emoji,
        tone => emoji.with_skin_tone(tone).unwrap_or(emoji),
    }
}

fn describe(group: Group) -> (&'static str, IconName) {
    match group {
        Group::SmileysAndEmotion => ("Smileys", IconName::FaceSlightlySmiling),
        Group::PeopleAndBody => ("People", IconName::Hand),
        Group::AnimalsAndNature => ("Nature", IconName::Leaf),
        Group::FoodAndDrink => ("Food & drink", IconName::Pizza),
        Group::TravelAndPlaces => ("Travel & places", IconName::Plane),
        Group::Activities => ("Activities", IconName::Trophy),
        Group::Objects => ("Objects", IconName::Lightbulb),
        Group::Symbols => ("Symbols", IconName::Heart),
        Group::Flags => ("Flags", IconName::Flag),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_picks_come_first_when_there_are_any() {
        let none = sections(&[], SkinTone::Default);
        assert_eq!(none[0].title, "Smileys");
        let some = sections(&["🍋".to_owned()], SkinTone::Default);
        assert_eq!(some[0].title, "Frequently used");
        assert_eq!(some[0].emojis[0].as_str(), "🍋");
    }

    #[test]
    fn emoji_too_new_to_draw_are_left_out() {
        let listed = |emoji: &str| {
            sections(&[], SkinTone::Default)
                .iter()
                .any(|section| section.emojis.iter().any(|it| it.as_str() == emoji))
        };
        assert!(listed("🫠"));
        assert!(!listed("🫫"));
        assert!(search("cracking", SkinTone::Default).emojis.is_empty());
    }

    #[test]
    fn sections_lay_out_under_their_titles() {
        let sections = sections(&[], SkinTone::Default);
        let layout = layout(&sections);
        assert_eq!(layout.starts.len(), sections.len());
        assert!(matches!(layout.rows[layout.starts[1]], Row::Header(1)));
        let Row::Tiles(first) = &layout.rows[1] else {
            panic!("tiles follow a title");
        };
        assert_eq!(first.len(), COLUMNS);
    }

    #[test]
    fn search_finds_by_name_and_shortcode() {
        let found = search("lemon", SkinTone::Default);
        assert_eq!(found.emojis[0].as_str(), "🍋");
        let thumbs = search("thumbs up", SkinTone::Default);
        assert!(thumbs.emojis.iter().any(|emoji| emoji.as_str() == "👍"));
        assert!(search("zzzznothing", SkinTone::Default).emojis.is_empty());
    }

    #[test]
    fn skin_tones_apply_where_they_exist() {
        let toned = sections(&[], SkinTone::Dark);
        let people = toned
            .iter()
            .find(|section| section.title == "People")
            .unwrap();
        assert!(
            people
                .emojis
                .iter()
                .any(|emoji| emoji.skin_tone() == Some(SkinTone::Dark))
        );
    }
}
