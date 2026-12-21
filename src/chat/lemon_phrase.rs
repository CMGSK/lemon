const POUR_IN: [&[&str]; 2] = [
    &["when", "life", "gives", "you", "lemons"],
    &["if", "life", "gives", "you", "lemons"],
];
const POUR_OUT: &[&str] = &["make", "lemonade"];
const MAX_BYTES: usize = 128;

pub(super) fn wish(draft: &str, lemon: bool) -> Option<bool> {
    if draft.is_empty() || draft.len() > MAX_BYTES {
        return None;
    }
    match lemon {
        false if POUR_IN.iter().any(|phrase| matches_phrase(draft, phrase)) => Some(true),
        true if matches_phrase(draft, POUR_OUT) => Some(false),
        _ => None,
    }
}

fn matches_phrase(draft: &str, expected: &[&str]) -> bool {
    let mut words = draft
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric));
    for &target in expected {
        let Some(word) = words.next() else {
            return false;
        };
        let mut chars = word
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase);
        if !chars.by_ref().eq(target.chars()) {
            return false;
        }
    }
    words.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phrase_pours_lemon_mode_in() {
        for draft in [
            "when life gives you lemons",
            "When life gives you lemons...",
            "  WHEN life  gives you lemons! ",
            "when life gives you, lemons",
            "if life gives you lemons",
            "If life gives you lemons!",
        ] {
            assert_eq!(wish(draft, false), Some(true), "{draft}");
        }
    }

    #[test]
    fn lemonade_pours_it_out() {
        assert_eq!(wish("Make lemonade!", true), Some(false));
        assert_eq!(wish("make lemonade", false), None);
        assert_eq!(wish("when life gives you lemons", true), None);
        assert_eq!(wish("if life gives you lemons", true), None);
    }

    #[test]
    fn other_messages_are_just_messages() {
        for draft in [
            "",
            "lemons",
            "when life gives you lemons, make lemonade",
            "when life gives you limes",
            "so when life gives you lemons",
        ] {
            assert_eq!(wish(draft, false), None, "{draft}");
        }
    }
}
