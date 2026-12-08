use std::ops::Range;

use super::mention_target::{MentionSection, MentionTarget};
use crate::api::GuildRole;

const MAX_MEMBERS: usize = 10;
const MAX_ROLES: usize = 10;

/// The `@name` being typed, as byte offsets into the composer's text.
#[derive(Debug, PartialEq, Eq)]
pub struct Query {
    pub range: Range<usize>,
    pub text: String,
}

/// The query from an `@` that starts a word up to the cursor, unless it holds
/// whitespace or touches a pill, whose text holds `@` too.
pub fn active_query(text: &str, cursor: usize, pills: &[Range<usize>]) -> Option<Query> {
    let before = text.get(..cursor)?;
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    let starts_word = before[..at]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace)
        || pills.iter().any(|pill| pill.end == at);
    let in_pill = pills
        .iter()
        .any(|pill| pill.start < cursor && at < pill.end);
    (starts_word && !in_pill).then(|| Query {
        range: at..cursor,
        text: query.to_owned(),
    })
}

/// Members the server found, which already match, then @everyone and @here,
/// then roles: the order Fluxer lists them in.
pub fn suggestions(
    query: &str,
    roles: &[GuildRole],
    members: &[MentionTarget],
) -> Vec<MentionTarget> {
    let query = query.to_lowercase();
    let matches = |name: &str| name.to_lowercase().starts_with(&query);
    members
        .iter()
        .take(MAX_MEMBERS)
        .cloned()
        .chain(
            [MentionTarget::Everyone, MentionTarget::Here]
                .into_iter()
                .filter(|target| matches(target.name())),
        )
        .chain(
            roles
                .iter()
                .filter(|role| matches(&role.name))
                .take(MAX_ROLES)
                .map(MentionTarget::role),
        )
        .collect()
}

/// The title over the suggestions, as Fluxer picks it: members win, then
/// roles.
pub fn heading(suggestions: &[MentionTarget]) -> &'static str {
    let has = |section| suggestions.iter().any(|target| target.section() == section);
    if has(MentionSection::Members) {
        "Members"
    } else if has(MentionSection::Roles) {
        "Roles"
    } else {
        "Mentions"
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::components::presence::Presence;

    fn query(text: &str) -> Option<String> {
        active_query(text, text.len(), &[]).map(|query| query.text)
    }

    #[test]
    fn starts_at_an_at_that_begins_a_word() {
        assert_eq!(query("@"), Some(String::new()));
        assert_eq!(query("hi @am"), Some("am".to_owned()));
        assert_eq!(query("hi\n@Am"), Some("Am".to_owned()));
        assert_eq!(
            active_query("hi @am there", 6, &[]),
            Some(Query {
                range: 3..6,
                text: "am".to_owned()
            })
        );
    }

    const PILL: Range<usize> = 0..4;

    #[test]
    fn ignores_addresses_spaces_and_pills() {
        assert_eq!(query("mail@host"), None);
        assert_eq!(query("@ame chan"), None);
        assert_eq!(query("no at here"), None);
        assert_eq!(active_query("<@7>", 4, std::slice::from_ref(&PILL)), None);
        assert_eq!(active_query("<@7>", 2, std::slice::from_ref(&PILL)), None);
        assert_eq!(
            active_query("<@7>@k", 6, std::slice::from_ref(&PILL)).map(|query| query.text),
            Some("k".to_owned())
        );
    }

    fn role(id: &str, name: &str) -> GuildRole {
        serde_json::from_value(json!({"id": id, "name": name, "color": 0, "position": 1}))
            .expect("role")
    }

    fn user(name: &str) -> MentionTarget {
        MentionTarget::User {
            id: serde_json::from_value(json!("7")).expect("id"),
            name: name.to_owned().into(),
            username: name.to_lowercase().into(),
            avatar: None,
            presence: Presence::Offline,
        }
    }

    fn names(targets: &[MentionTarget]) -> Vec<&str> {
        targets.iter().map(MentionTarget::name).collect()
    }

    #[test]
    fn ranks_members_then_everyone_then_roles() {
        let roles = [role("2", "Helpers"), role("3", "mods")];
        let members = [user("Hana")];
        assert_eq!(
            names(&suggestions("he", &roles, &members)),
            ["Hana", "here", "Helpers"]
        );
        assert_eq!(names(&suggestions("MO", &roles, &[])), ["mods"]);
    }

    #[test]
    fn shows_at_most_ten_members_and_ten_roles() {
        let members: Vec<_> = (0..20).map(|n| user(&format!("m{n}"))).collect();
        let roles: Vec<_> = (0..20).map(|n| role("2", &format!("r{n}"))).collect();
        let shown = suggestions("", &roles, &members);
        assert_eq!(shown.len(), 22);
        assert_eq!(names(&shown[9..13]), ["m9", "everyone", "here", "r0"]);
        assert_eq!(names(&shown[21..]), ["r9"]);
    }

    #[test]
    fn heads_the_list_with_its_first_group_fluxer_names() {
        let roles = [role("2", "Helpers")];
        assert_eq!(
            heading(&suggestions("", &roles, &[user("Hana")])),
            "Members"
        );
        assert_eq!(heading(&suggestions("", &roles, &[])), "Roles");
        assert_eq!(heading(&suggestions("ever", &roles, &[])), "Mentions");
    }
}
