//! The emoji this account reacts with most lately, kept in the settings.

use gpui_kit::App;

use crate::settings::AppSettings;

/// What the quick reactions offer before anything was picked.
const STARTERS: [&str; 4] = ["👍", "❤️", "😂", "🔥"];
const KEPT: usize = 27;

/// The latest picks, topped up with the starters to `count`.
pub fn quick(count: usize, cx: &App) -> Vec<String> {
    let recent = AppSettings::try_get(cx).map_or(&[][..], |settings| &settings.recent_emoji[..]);
    topped_up(recent, count)
}

/// The latest picks alone, for the picker's first section.
pub fn recent(cx: &App) -> Vec<String> {
    AppSettings::try_get(cx).map_or_else(Vec::new, |settings| settings.recent_emoji.clone())
}

/// Moves `emoji` to the front of the recent ones.
pub fn remember(emoji: &str, cx: &mut App) {
    let Some(settings) = AppSettings::try_get(cx) else {
        return;
    };
    if settings
        .recent_emoji
        .first()
        .is_some_and(|first| first == emoji)
    {
        return;
    }
    AppSettings::update(cx, |settings| {
        promote(&mut settings.recent_emoji, emoji);
    });
}

fn topped_up(recent: &[String], count: usize) -> Vec<String> {
    let mut quick: Vec<String> = recent.iter().take(count).cloned().collect();
    for starter in STARTERS {
        if quick.len() >= count {
            break;
        }
        if !quick.iter().any(|emoji| emoji == starter) {
            quick.push(starter.to_owned());
        }
    }
    quick
}

fn promote(recent: &mut Vec<String>, emoji: &str) {
    recent.retain(|kept| kept != emoji);
    recent.insert(0, emoji.to_owned());
    recent.truncate(KEPT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_reactions_lead_with_recent_picks() {
        let recent = vec!["🍋".to_owned(), "👍".to_owned()];
        assert_eq!(topped_up(&recent, 4), ["🍋", "👍", "❤️", "😂"]);
        assert_eq!(topped_up(&[], 3), ["👍", "❤️", "😂"]);
    }

    #[test]
    fn a_pick_moves_to_the_front_once() {
        let mut recent = vec!["👍".to_owned(), "🍋".to_owned()];
        promote(&mut recent, "🍋");
        assert_eq!(recent, ["🍋", "👍"]);
    }
}
