use std::collections::{HashMap, HashSet};

use fluxer_model::{GuildMember, Relationship, RelationshipKind, User, UserId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Mobile,
    Idle,
    Busy,
    Offline,
}

impl Presence {
    pub fn of(member: &GuildMember) -> Self {
        let presence = member.presence.as_ref();
        Self::from_status(
            presence.and_then(|presence| presence.status.as_deref()),
            presence.is_some_and(|presence| presence.mobile),
        )
    }

    pub fn from_status(status: Option<&str>, mobile: bool) -> Self {
        match status {
            Some("online") if mobile => Self::Mobile,
            Some("online") => Self::Online,
            Some("idle") => Self::Idle,
            Some("dnd") => Self::Busy,
            _ => Self::Offline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Mobile => "Online on Mobile",
            Self::Idle => "Idle",
            Self::Busy => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}

pub enum Outcome {
    Changed(Relationship),
    Removed(UserId),
}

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
    loading: Option<HashSet<UserId>>,
    acting: Option<HashSet<UserId>>,
}

impl Friends {
    pub fn replace(&mut self, relationships: Vec<Relationship>, users: Vec<User>) {
        self.loading = None;
        let users = users.into_iter().map(|user| (user.id, user)).collect();
        self.reset(relationships, users, &HashSet::new());
    }

    pub fn start_load(&mut self) {
        self.loading = Some(HashSet::new());
    }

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

    pub fn start_action(&mut self) {
        self.acting = Some(HashSet::new());
    }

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

    pub fn replace_presences<'a>(
        &mut self,
        statuses: impl IntoIterator<Item = (UserId, &'a str, bool)>,
    ) {
        self.presences.clear();
        self.update_presences(statuses);
    }

    pub fn update_presences<'a>(
        &mut self,
        statuses: impl IntoIterator<Item = (UserId, &'a str, bool)>,
    ) -> bool {
        let mut changed = false;
        for (user, status, mobile) in statuses {
            let presence = Presence::from_status(Some(status), mobile);
            changed |= if presence == Presence::Offline {
                self.presences.remove(&user).is_some()
            } else {
                self.presences.insert(user, presence) != Some(presence)
            };
        }
        changed
    }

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
