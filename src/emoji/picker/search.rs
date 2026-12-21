use emojis::SkinTone;
use gpui_kit::assets::IconName;

use super::catalog::{Mark, Section, Tile, drawable, letters, toned};
use fluxer_model::ReactionEmoji;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    Exact,
    Part,
    Starts,
    Holds,
}

pub fn search(query: &str, custom: &[ReactionEmoji], recent: &[String], tone: SkinTone) -> Section {
    let query = query
        .trim()
        .trim_matches(':')
        .replace(' ', "_")
        .to_lowercase();
    let unicode = emojis::iter()
        .filter(drawable)
        .map(|emoji| Tile::Unicode(toned(emoji, tone)));
    let mut found: Vec<_> = custom
        .iter()
        .cloned()
        .map(Tile::Custom)
        .chain(unicode)
        .chain(letters())
        .filter_map(|tile| {
            let names = tile.names();
            let tier = tier(&names, &tile.keywords(), &query)?;
            let picked = tile.reaction().name;
            let recency = recent.iter().position(|it| *it == picked);
            let primary = names.into_iter().next().unwrap_or_default().to_lowercase();
            Some(((tier, recency.unwrap_or(usize::MAX), primary), tile))
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    Section {
        title: "Results".into(),
        mark: Mark::Icon(IconName::Search),
        tiles: found.into_iter().map(|(_, tile)| tile).collect(),
    }
}

fn tier(names: &[String], keywords: &[String], query: &str) -> Option<Tier> {
    if query.is_empty() {
        return None;
    }
    let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    if lower.iter().any(|name| name == query) {
        return Some(Tier::Exact);
    }
    if names.iter().any(|name| is_part(name, query)) {
        return Some(Tier::Part);
    }
    if lower.iter().any(|name| name.starts_with(query)) {
        return Some(Tier::Starts);
    }
    let holds = |it: &String| it.replace(' ', "_").to_lowercase().contains(query);
    (lower.iter().any(holds) || keywords.iter().any(holds)).then_some(Tier::Holds)
}

fn is_part(name: &str, query: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let query: Vec<char> = query.chars().collect();
    let starts = |at: usize| at == 0 || chars[at - 1] == '_' || chars[at].is_uppercase();
    let ends = |at: usize| at == chars.len() || chars[at] == '_' || chars[at].is_uppercase();
    if query.len() > chars.len() {
        return false;
    }
    (0..=chars.len() - query.len()).any(|start| {
        let end = start + query.len();
        let held = chars[start..end]
            .iter()
            .zip(&query)
            .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
        held && starts(start) && (ends(end) || (chars.get(end) == Some(&'s') && ends(end + 1)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(query: &str) -> Vec<String> {
        search(query, &[], &[], SkinTone::Default)
            .tiles
            .iter()
            .filter_map(Tile::text)
            .collect()
    }

    fn at(found: &[String], emoji: &str) -> usize {
        found.iter().position(|it| it == emoji).unwrap()
    }

    #[test]
    fn finds_by_shortcode_and_description() {
        assert_eq!(texts("lemon")[0], "🍋");
        assert!(texts("thumbs up").iter().any(|it| it == "👍"));
        assert!(texts("zzzznothing").is_empty());
        assert!(texts("cracking").is_empty());
    }

    #[test]
    fn ranks_by_tier_then_name() {
        let found = texts("g");
        assert_eq!(found[..5], ["🇬🇸", "🇬", "🎲", "🧄", "⚙️"]);
        assert!(at(&found, "😁") < at(&found, "🩹"));
        assert!(at(&found, "🩹") < at(&found, "🥯"));
        assert!(at(&found, "🧞") < at(&found, "🧞‍♂️"));
        assert!(at(&found, "🦮") < at(&found, "🧞‍♂️"));
    }

    #[test]
    fn whole_parts_are_found() {
        assert!(is_part("green_heart", "heart"));
        assert!(is_part("PepeHearts", "heart"));
        assert!(!is_part("sweetheart", "heart"));
    }

    #[test]
    fn recent_picks_lead_their_tier() {
        let recent = ["🧄".to_owned()];
        let found = search("g", &[], &recent, SkinTone::Default);
        assert_eq!(found.tiles[2].text().as_deref(), Some("🧄"));
    }
}
