//! The friends pane's tabs, and which people each one lists.

use crate::api::RelationshipKind;
use crate::components::presence::Presence;

use super::store::Person;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Online,
    All,
    Pending,
    /// The add-friend form, which lists no one.
    Add,
}

impl Tab {
    /// The tabs that list people, in the order the header shows them.
    pub const LISTS: [(Tab, &'static str); 3] = [
        (Tab::Online, "Online"),
        (Tab::All, "All"),
        (Tab::Pending, "Pending"),
    ];

    /// What an empty tab says, unless a search emptied it.
    pub fn empty(self) -> &'static str {
        match self {
            Tab::Online => "No friends are online.",
            Tab::Pending => "No requests waiting.",
            Tab::All | Tab::Add => "No friends yet.",
        }
    }

    /// The people this tab shows that match `query`, by name.
    pub fn list<'a>(
        self,
        people: impl Iterator<Item = Person<'a>>,
        query: &str,
    ) -> Vec<Person<'a>> {
        let query = query.trim().to_lowercase();
        let mut listed: Vec<_> = people
            .filter(|person| self.shows(person.kind, person.presence))
            .filter(|person| {
                [
                    person.name,
                    person.user.display_name(),
                    &person.user.username,
                ]
                .iter()
                .any(|name| name.to_lowercase().contains(&query))
            })
            .collect();
        listed.sort_by_cached_key(|person| {
            (
                person.name.to_lowercase(),
                person.user.id.as_str().to_owned(),
            )
        });
        listed
    }

    fn shows(self, kind: RelationshipKind, presence: Presence) -> bool {
        match self {
            Tab::Online => kind == RelationshipKind::Friend && presence != Presence::Offline,
            Tab::All => kind == RelationshipKind::Friend,
            Tab::Pending => matches!(
                kind,
                RelationshipKind::Incoming | RelationshipKind::Outgoing
            ),
            Tab::Add => false,
        }
    }
}
