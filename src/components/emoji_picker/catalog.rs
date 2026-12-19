//! What the picker lists: its sections, the rows of tiles they lay out into,
//! and what a search finds.

use emojis::{Emoji, Group, SkinTone};
use gpui_kit::SharedString;
use gpui_kit::assets::IconName;

use crate::api::ReactionEmoji;

/// Tiles in a row.
pub const COLUMNS: usize = 9;

/// One emoji in the grid: a unicode one, or one of the community's own.
#[derive(Clone)]
pub enum Tile {
    Unicode(&'static Emoji),
    Custom(ReactionEmoji),
}

impl Tile {
    pub fn same(&self, other: &Tile) -> bool {
        match (self, other) {
            (Self::Unicode(a), Self::Unicode(b)) => std::ptr::eq(*a, *b),
            (Self::Custom(a), Self::Custom(b)) => a.id == b.id,
            _ => false,
        }
    }

    pub fn reaction(&self) -> ReactionEmoji {
        match self {
            Self::Unicode(emoji) => ReactionEmoji::unicode(emoji.as_str()),
            Self::Custom(emoji) => emoji.clone(),
        }
    }
}

/// What stands for a section on the rail.
#[derive(Clone, Copy)]
pub enum Mark {
    Icon(IconName),
    /// The community's own picture.
    Community,
}

pub struct Section {
    pub title: SharedString,
    pub mark: Mark,
    pub tiles: Vec<Tile>,
}

pub enum Row {
    /// The title of the section at this index.
    Header(usize),
    Tiles(Vec<Tile>),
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

/// The community's emoji, as the picker shows them: under its name.
pub struct Community {
    pub name: SharedString,
    pub emojis: Vec<ReactionEmoji>,
}

/// The recent picks when there are any, the community's emoji, then every
/// group. Emoji that come in skin tones come in `tone`.
pub fn sections(recent: &[String], community: Option<Community>, tone: SkinTone) -> Vec<Section> {
    let recent: Vec<_> = recent
        .iter()
        .filter_map(|emoji| emojis::get(emoji))
        .map(Tile::Unicode)
        .collect();
    let recent = (!recent.is_empty()).then(|| Section {
        title: "Frequently used".into(),
        mark: Mark::Icon(IconName::Clock),
        tiles: recent,
    });
    let community = community
        .filter(|community| !community.emojis.is_empty())
        .map(|community| Section {
            title: community.name,
            mark: Mark::Community,
            tiles: community.emojis.into_iter().map(Tile::Custom).collect(),
        });
    let groups = Group::iter().map(|group| {
        let (title, icon) = describe(group);
        Section {
            title: title.into(),
            mark: Mark::Icon(icon),
            tiles: group
                .emojis()
                .filter(drawable)
                .map(|emoji| Tile::Unicode(toned(emoji, tone)))
                .collect(),
        }
    });
    recent.into_iter().chain(community).chain(groups).collect()
}

/// The community's emoji whose name holds `query`, then the emoji whose name
/// or shortcode holds every word of it, those whose shortcode starts with it
/// first.
pub fn search(query: &str, custom: &[ReactionEmoji], tone: SkinTone) -> Section {
    let query = query.trim().trim_matches(':').to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let custom = custom
        .iter()
        .filter(|emoji| emoji.name.to_lowercase().contains(&query))
        .cloned()
        .map(Tile::Custom);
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
        title: "Results".into(),
        mark: Mark::Icon(IconName::Search),
        tiles: custom
            .chain(found.into_iter().map(|(_, emoji)| Tile::Unicode(emoji)))
            .collect(),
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
                .tiles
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

    impl Tile {
        fn emoji(&self) -> &'static Emoji {
            match self {
                Self::Unicode(emoji) => emoji,
                Self::Custom(_) => panic!("a custom emoji"),
            }
        }
    }

    #[test]
    fn recent_picks_come_first_when_there_are_any() {
        let none = sections(&[], None, SkinTone::Default);
        assert_eq!(none[0].title, "Smileys");
        let some = sections(&["🍋".to_owned()], None, SkinTone::Default);
        assert_eq!(some[0].title, "Frequently used");
        assert_eq!(some[0].tiles[0].emoji().as_str(), "🍋");
    }

    #[test]
    fn emoji_too_new_to_draw_are_left_out() {
        let listed = |emoji: &str| {
            sections(&[], None, SkinTone::Default)
                .iter()
                .any(|section| {
                    section
                        .tiles
                        .iter()
                        .map(Tile::emoji)
                        .any(|it| it.as_str() == emoji)
                })
        };
        assert!(listed("🫠"));
        assert!(!listed("🫫"));
        assert!(search("cracking", &[], SkinTone::Default).tiles.is_empty());
    }

    #[test]
    fn sections_lay_out_under_their_titles() {
        let sections = sections(&[], None, SkinTone::Default);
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
        let found = search("lemon", &[], SkinTone::Default);
        assert_eq!(found.tiles[0].emoji().as_str(), "🍋");
        let thumbs = search("thumbs up", &[], SkinTone::Default);
        assert!(
            thumbs
                .tiles
                .iter()
                .map(Tile::emoji)
                .any(|emoji| emoji.as_str() == "👍")
        );
        assert!(
            search("zzzznothing", &[], SkinTone::Default)
                .tiles
                .is_empty()
        );
    }

    #[test]
    fn skin_tones_apply_where_they_exist() {
        let toned = sections(&[], None, SkinTone::Dark);
        let people = toned
            .iter()
            .find(|section| section.title == "People")
            .unwrap();
        assert!(
            people
                .tiles
                .iter()
                .map(Tile::emoji)
                .any(|emoji| emoji.skin_tone() == Some(SkinTone::Dark))
        );
    }
}
