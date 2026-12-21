//! Who you are friends with, who has asked, and who is online.
//!
//! The list is filled from the gateway's ready payload or the relationships
//! endpoint and kept current by gateway events. A request's answer was
//! written before any event that arrived while it was out, so an answer
//! never undoes such an event.

use std::collections::{HashMap, HashSet};

use fluxer_model::{GuildMember, Relationship, RelationshipKind, User, UserId};

/// Whether someone is around, from the status Fluxer reports for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Idle,
    Busy,
    Offline,
}

impl Presence {
    /// A member with no presence is offline.
    pub fn of(member: &GuildMember) -> Self {
        let status = member
            .presence
            .as_ref()
            .and_then(|presence| presence.status.as_deref());
        Self::from_status(status)
    }

    pub fn from_status(status: Option<&str>) -> Self {
        match status {
            Some("online") => Self::Online,
            Some("idle") => Self::Idle,
            Some("dnd") => Self::Busy,
            _ => Self::Offline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Idle => "Idle",
            Self::Busy => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}

/// What a friend request, accept or removal did, as the server answered.
pub enum Outcome {
    Changed(Relationship),
    Removed(UserId),
}

/// One person on the list.
pub struct Person<'a> {
    pub user: &'a User,
    pub name: &'a str,
    pub kind: RelationshipKind,
    pub presence: Presence,
}

#[derive(Default)]
pub struct Friends {
    relationships: HashMap<UserId, Relationship>,
    presences: HashMap<UserId, Presence>,
    /// While the list is being fetched, who an event changed meanwhile.
    loading: Option<HashSet<UserId>>,
    /// While a request is out, who an event changed meanwhile.
    acting: Option<HashSet<UserId>>,
}

impl Friends {
    /// Takes the whole list from the gateway's ready payload, which supplies
    /// the users separately. Ends any fetch, whose answer would be older.
    pub fn replace(&mut self, relationships: Vec<Relationship>, users: Vec<User>) {
        self.loading = None;
        let users = users.into_iter().map(|user| (user.id, user)).collect();
        self.reset(relationships, users, &HashSet::new());
    }

    /// The list is being fetched.
    pub fn start_load(&mut self) {
        self.loading = Some(HashSet::new());
    }

    /// The fetch answered, `None` when it failed.
    pub fn finish_load(&mut self, relationships: Option<Vec<Relationship>>) {
        let changed = self.loading.take().unwrap_or_default();
        if let Some(relationships) = relationships {
            self.reset(relationships, HashMap::new(), &changed);
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn changed(&mut self, relationship: Relationship) {
        self.record(relationship.id);
        self.upsert(relationship);
    }

    pub fn removed(&mut self, user: UserId) {
        self.record(user);
        self.relationships.remove(&user);
    }

    /// A request is out. Only one is at a time.
    pub fn start_action(&mut self) {
        self.acting = Some(HashSet::new());
    }

    /// The request answered, `None` when it failed.
    pub fn finish_action(&mut self, outcome: Option<Outcome>) {
        let changed = self.acting.take().unwrap_or_default();
        match outcome {
            Some(Outcome::Changed(relationship)) if !changed.contains(&relationship.id) => {
                self.changed(relationship);
            }
            Some(Outcome::Removed(user)) if !changed.contains(&user) => self.removed(user),
            _ => {}
        }
    }

    pub fn is_acting(&self) -> bool {
        self.acting.is_some()
    }

    /// Takes everyone's presence from the gateway's ready payload.
    pub fn replace_presences<'a>(&mut self, statuses: impl IntoIterator<Item = (UserId, &'a str)>) {
        self.presences.clear();
        self.update_presences(statuses);
    }

    /// Whether any presence changed.
    pub fn update_presences<'a>(
        &mut self,
        statuses: impl IntoIterator<Item = (UserId, &'a str)>,
    ) -> bool {
        let mut changed = false;
        for (user, status) in statuses {
            let presence = Presence::from_status(Some(status));
            changed |= if presence == Presence::Offline {
                self.presences.remove(&user).is_some()
            } else {
                self.presences.insert(user, presence) != Some(presence)
            };
        }
        changed
    }

    /// The presence Fluxer has made visible to this session. Friends it has
    /// said nothing about are offline.
    pub fn presence(&self, user: &UserId) -> Option<Presence> {
        self.presences.get(user).copied().or_else(|| {
            self.relationships
                .contains_key(user)
                .then_some(Presence::Offline)
        })
    }

    pub fn kind(&self, user: &UserId) -> Option<RelationshipKind> {
        self.relationships
            .get(user)
            .map(|relationship| relationship.kind)
    }

    /// Everyone on the list whose user is known.
    pub fn people(&self) -> impl Iterator<Item = Person<'_>> {
        self.relationships.values().filter_map(|relationship| {
            let user = relationship.user.as_ref()?;
            let name = relationship
                .nickname
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| user.display_name());
            Some(Person {
                user,
                name,
                kind: relationship.kind,
                presence: self
                    .presences
                    .get(&user.id)
                    .copied()
                    .unwrap_or(Presence::Offline),
            })
        })
    }

    fn record(&mut self, user: UserId) {
        for changed in [&mut self.loading, &mut self.acting].into_iter().flatten() {
            changed.insert(user);
        }
    }

    /// Makes `relationships` the list, except for the people in `keep`. An
    /// entry without its user takes it from `users`, else from the entry it
    /// replaces.
    fn reset(
        &mut self,
        relationships: Vec<Relationship>,
        mut users: HashMap<UserId, User>,
        keep: &HashSet<UserId>,
    ) {
        let mut old = std::mem::take(&mut self.relationships);
        for id in keep {
            if let Some(relationship) = old.remove(id) {
                self.relationships.insert(*id, relationship);
            }
        }
        for mut relationship in relationships {
            if keep.contains(&relationship.id) {
                continue;
            }
            let previous = old.remove(&relationship.id);
            if relationship.user.is_none() {
                relationship.user = users
                    .remove(&relationship.id)
                    .or_else(|| previous.and_then(|entry| entry.user));
            }
            self.relationships.insert(relationship.id, relationship);
        }
    }

    /// Keeps the user a newer entry lacks from the one it replaces.
    fn upsert(&mut self, mut relationship: Relationship) {
        if relationship.user.is_none() {
            relationship.user = self
                .relationships
                .remove(&relationship.id)
                .and_then(|entry| entry.user);
        }
        self.relationships.insert(relationship.id, relationship);
    }
}
