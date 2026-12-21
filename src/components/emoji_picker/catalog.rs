//! What the picker lists: its tiles, the sections and the rows of tiles they
//! lay out into.

use emojis::{Emoji, Group, SkinTone};
use gpui_kit::SharedString;
use gpui_kit::assets::IconName;

use fluxer_client::ReactionEmoji;

/// Tiles in a row.
pub const COLUMNS: usize = 9;

/// One emoji in the grid: a unicode one, a regional indicator letter, or one
/// of the community's own.
#[derive(Clone)]
pub enum Tile {
    Unicode(&'static Emoji),
    /// The regional indicator for this lowercase ASCII letter, which the
    /// emoji list leaves out because it only pairs them into flags.
    Letter(char),
    Custom(ReactionEmoji),
}

impl Tile {
    pub fn same(&self, other: &Tile) -> bool {
        match (self, other) {
            (Self::Unicode(a), Self::Unicode(b)) => std::ptr::eq(*a, *b),
            (Self::Letter(a), Self::Letter(b)) => a == b,
            (Self::Custom(a), Self::Custom(b)) => a.id == b.id,
            _ => false,
        }
    }

    pub fn reaction(&self) -> ReactionEmoji {
        match self {
            Self::Custom(emoji) => emoji.clone(),
            unicode => ReactionEmoji::unicode(unicode.text().unwrap_or_default()),
        }
    }

    /// The characters a unicode tile draws.
    pub fn text(&self) -> Option<String> {
        match self {
            Self::Unicode(emoji) => Some(emoji.as_str().to_owned()),
            Self::Letter(letter) => {
                let offset = u32::from(*letter) - u32::from('a');
                char::from_u32(0x1F1E6 + offset).map(String::from)
            }
            Self::Custom(_) => None,
        }
    }

    /// The names a search matches and the footer shows, the primary first:
    /// the shortcodes, with a gender ahead as in `man_genie`, and a country's
    /// flag as `flag_` and its letters.
    pub fn names(&self) -> Vec<String> {
        match self {
            Self::Unicode(emoji) => {
                if let Some(code) = country(emoji) {
                    return vec![format!("flag_{code}")];
                }
                let codes: Vec<String> = emoji.shortcodes().map(gendered_first).collect();
                if codes.is_empty() {
                    vec![emoji.name().replace([' ', ':'], "_")]
                } else {
                    codes
                }
            }
            Self::Letter(letter) => vec![format!("regional_indicator_{letter}")],
            Self::Custom(emoji) => vec![emoji.name.to_string()],
        }
    }

    /// What it is, in words.
    pub fn description(&self) -> String {
        match self {
            Self::Unicode(emoji) => emoji.name().to_owned(),
            Self::Letter(letter) => format!("regional indicator {letter}"),
            Self::Custom(emoji) => emoji.name.to_string(),
        }
    }

    /// The weaker words a search also matches: the description, and the
    /// shortcodes as the emoji list spells them.
    pub fn keywords(&self) -> Vec<String> {
        let mut keywords = vec![self.description()];
        if let Self::Unicode(emoji) = self {
            keywords.extend(emoji.shortcodes().map(str::to_owned));
        }
        keywords
    }
}

/// A shortcode with its gender ahead, as chat apps spell them: `genie_man`
/// as `man_genie`, so the men and women don't crowd out searches for what
/// they are.
fn gendered_first(code: &str) -> String {
    ["man", "woman"]
        .iter()
        .find_map(|gender| {
            let base = code.strip_suffix(gender)?.strip_suffix('_')?;
            Some(format!("{gender}_{base}"))
        })
        .unwrap_or_else(|| code.to_owned())
}

/// A country flag's two letters, from the regional indicators it is made of.
fn country(emoji: &Emoji) -> Option<String> {
    let letters: Option<String> = emoji
        .as_str()
        .chars()
        .map(|it| {
            let offset = u32::from(it).checked_sub(0x1F1E6).filter(|it| *it < 26)?;
            char::from_u32(u32::from('a') + offset)
        })
        .collect();
    letters.filter(|it| it.len() == 2)
}

/// The regional indicator letters, A to Z.
pub(super) fn letters() -> impl Iterator<Item = Tile> {
    ('a'..='z').map(Tile::Letter)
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

pub(super) fn drawable(emoji: &&'static Emoji) -> bool {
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
        let emojis = group
            .emojis()
            .filter(drawable)
            .map(|emoji| Tile::Unicode(toned(emoji, tone)));
        let letters = (group == Group::Symbols)
            .then(letters)
            .into_iter()
            .flatten();
        Section {
            title: title.into(),
            mark: Mark::Icon(icon),
            tiles: emojis.chain(letters).collect(),
        }
    });
    recent.into_iter().chain(community).chain(groups).collect()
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
pub(super) fn toned(emoji: &'static Emoji, tone: SkinTone) -> &'static Emoji {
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
                _ => panic!("not an emoji from the list"),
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
                        .filter_map(Tile::text)
                        .any(|it| it == emoji)
                })
        };
        assert!(listed("🫠"));
        assert!(!listed("🫫"));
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
    fn symbols_end_with_the_letters() {
        let sections = sections(&[], None, SkinTone::Default);
        let symbols = sections.iter().find(|it| it.title == "Symbols").unwrap();
        let last = symbols.tiles.last().unwrap();
        assert_eq!(last.text().as_deref(), Some("🇿"));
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
