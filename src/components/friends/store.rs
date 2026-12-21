//! Who you are friends with, who has asked, and who is online. Filled from
//! the gateway and the relationships endpoint, and changed through the API.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use crate::api::{
    GuildMember, Media, Relationship, RelationshipKind, Session, User, UserId, UserPresence,
};
use crate::components::loadable::Loadable;
use crate::components::presence::Presence;
use crate::runtime::spawn_request;

pub(in crate::components) struct Friends {
    session: Session,
    relationships: HashMap<UserId, Relationship>,
    presences: HashMap<UserId, Presence>,
    status: Loadable<()>,
    load: Option<Task<()>>,
    action: Option<Task<()>>,
    /// People a gateway event changed while a request was out. The request's
    /// answer is older than the event, so it must not undo it.
    changed_while_loading: HashSet<UserId>,
    changed_during_action: HashSet<UserId>,
    notice: Option<Notice>,
}

/// How the last request made from the friends pane went.
pub(in crate::components) struct Notice {
    pub failed: bool,
    pub text: SharedString,
}

/// A request sent by name went through, so the form that sent it can clear.
pub(in crate::components) struct SentByName;

impl EventEmitter<SentByName> for Friends {}

/// One person on the list, as the pane shows them.
pub(in crate::components) struct Person<'a> {
    pub user: &'a User,
    pub name: &'a str,
    pub kind: RelationshipKind,
    pub presence: Presence,
}

/// Lets every user menu reach the list without each being handed it.
struct Shared(WeakEntity<Friends>);

impl Global for Shared {}

enum Action {
    ByName(String, Option<String>),
    Request(UserId),
    Accept(UserId),
    Remove(UserId),
}

/// Where an action's outcome is told: under the pane's form, or in a toast
/// when it came from a menu that has already closed.
#[derive(Clone, Copy, PartialEq)]
enum Told {
    InPane,
    Toast,
}

enum Outcome {
    Changed(Relationship),
    Removed(UserId),
}

impl Friends {
    pub fn new(session: Session) -> Self {
        Self {
            session,
            relationships: HashMap::new(),
            presences: HashMap::new(),
            status: Loadable::Loading,
            load: None,
            action: None,
            changed_while_loading: HashSet::new(),
            changed_during_action: HashSet::new(),
            notice: None,
        }
    }

    /// Makes `friends` the list user menus read.
    pub fn share(friends: &Entity<Self>, cx: &mut App) {
        cx.set_global(Shared(friends.downgrade()));
    }

    pub fn shared(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Shared>()?.0.upgrade()
    }

    /// Fetches the list unless it is in or on its way.
    pub fn load(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.load.is_some() || matches!(self.status, Loadable::Loaded(_)) {
            return;
        }
        self.status = Loadable::Loading;
        let session = self.session.clone();
        self.load = Some(spawn_request(
            window,
            cx,
            async move { session.relationships().await },
            |this, result, _, cx| {
                this.load = None;
                let changed = std::mem::take(&mut this.changed_while_loading);
                this.status = result
                    .map(|relationships| {
                        this.relationships.retain(|id, _| changed.contains(id));
                        for relationship in relationships {
                            if !changed.contains(&relationship.id) {
                                this.upsert(relationship);
                            }
                        }
                    })
                    .into();
                cx.notify();
            },
        ));
        cx.notify();
    }

    /// Takes the whole list from the gateway's ready payload.
    pub fn replace(
        &mut self,
        relationships: Vec<Relationship>,
        users: Vec<User>,
        cx: &mut Context<Self>,
    ) {
        self.load = None;
        self.changed_while_loading.clear();
        let mut users: HashMap<_, _> = users
            .into_iter()
            .map(|user| (user.id.clone(), user))
            .collect();
        let mut old = std::mem::take(&mut self.relationships);
        for mut relationship in relationships {
            if relationship.user.is_none() {
                relationship.user = users
                    .remove(&relationship.id)
                    .or_else(|| old.remove(&relationship.id).and_then(|entry| entry.user));
            }
            self.upsert(relationship);
        }
        self.status = Loadable::Loaded(());
        cx.notify();
    }

    pub fn relationship_changed(&mut self, relationship: Relationship, cx: &mut Context<Self>) {
        self.record_change(&relationship.id);
        self.upsert(relationship);
        cx.notify();
    }

    pub fn relationship_removed(&mut self, user: UserId, cx: &mut Context<Self>) {
        self.record_change(&user);
        self.relationships.remove(&user);
        cx.notify();
    }

    pub fn replace_presences(&mut self, presences: Vec<UserPresence>, cx: &mut Context<Self>) {
        self.presences.clear();
        self.update_presences(
            presences.iter().filter_map(UserPresence::reported_status),
            cx,
        );
        cx.notify();
    }

    pub fn presences_changed(&mut self, presences: &[UserPresence], cx: &mut Context<Self>) {
        self.update_presences(
            presences.iter().filter_map(UserPresence::reported_status),
            cx,
        );
    }

    pub fn member_presences<'a>(
        &mut self,
        members: impl IntoIterator<Item = &'a GuildMember>,
        cx: &mut Context<Self>,
    ) {
        self.update_presences(
            members.into_iter().filter_map(|member| {
                let presence = member.presence.as_ref()?;
                Some((
                    &member.user.id,
                    presence.status.as_deref()?,
                    presence.mobile,
                ))
            }),
            cx,
        );
    }

    pub fn media(&self) -> &Media {
        self.session.media()
    }

    pub fn status(&self) -> &Loadable<()> {
        &self.status
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn clear_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice.take().is_some() {
            cx.notify();
        }
    }

    /// The presence Fluxer has made visible to this session.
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

    /// Whether a request is out, during which no other may start.
    pub fn busy(&self) -> bool {
        self.action.is_some()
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

    /// Asks `user` to be friends, or accepts if they asked first. Told in a
    /// toast, since it comes from a menu.
    pub fn befriend(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        let action = match self.kind(user) {
            None => Action::Request(user.clone()),
            Some(RelationshipKind::Incoming) => Action::Accept(user.clone()),
            _ => return,
        };
        self.run(action, Told::Toast, window, cx);
    }

    pub fn send_by_name(
        &mut self,
        username: String,
        discriminator: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.run(
            Action::ByName(username, discriminator),
            Told::InPane,
            window,
            cx,
        );
    }

    pub fn accept(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        self.run(Action::Accept(user.clone()), Told::InPane, window, cx);
    }

    /// Unfriends, or declines or cancels a request.
    pub fn remove(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        self.run(Action::Remove(user.clone()), Told::InPane, window, cx);
    }

    /// Shows why the pane refused a request before sending it.
    pub fn refuse(&mut self, reason: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            failed: true,
            text: reason.into(),
        });
        cx.notify();
    }

    fn record_change(&mut self, user: &UserId) {
        if self.load.is_some() {
            self.changed_while_loading.insert(user.clone());
        }
        if self.action.is_some() {
            self.changed_during_action.insert(user.clone());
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
        self.relationships
            .insert(relationship.id.clone(), relationship);
    }

    fn update_presences<'a>(
        &mut self,
        statuses: impl IntoIterator<Item = (&'a UserId, &'a str, bool)>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (user, status, mobile) in statuses {
            let presence = Presence::from_status(Some(status), mobile);
            changed |= if presence == Presence::Offline {
                self.presences.remove(user).is_some()
            } else if self.presences.get(user) != Some(&presence) {
                self.presences.insert(user.clone(), presence);
                true
            } else {
                false
            };
        }
        if changed {
            cx.notify();
        }
    }

    fn run(&mut self, action: Action, told: Told, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let by_name = matches!(action, Action::ByName(..));
        self.notice = None;
        let session = self.session.clone();
        self.action = Some(spawn_request(
            window,
            cx,
            async move {
                match action {
                    Action::ByName(username, discriminator) => session
                        .add_friend(&username, discriminator.as_deref())
                        .await
                        .map(Outcome::Changed),
                    Action::Request(user) => session
                        .send_friend_request(&user)
                        .await
                        .map(Outcome::Changed),
                    Action::Accept(user) => {
                        session.accept_friend(&user).await.map(Outcome::Changed)
                    }
                    Action::Remove(user) => session
                        .remove_relationship(&user)
                        .await
                        .map(|()| Outcome::Removed(user)),
                }
            },
            move |this, result, window, cx| {
                this.action = None;
                let changed = std::mem::take(&mut this.changed_during_action);
                let notice = match result {
                    Ok(Outcome::Changed(relationship)) => {
                        let friends = relationship.kind == RelationshipKind::Friend;
                        if !changed.contains(&relationship.id) {
                            this.relationship_changed(relationship, cx);
                        }
                        if by_name {
                            cx.emit(SentByName);
                        }
                        (by_name || told == Told::Toast).then(|| Notice {
                            failed: false,
                            text: if friends {
                                "You're friends now.".into()
                            } else {
                                "Friend request sent.".into()
                            },
                        })
                    }
                    Ok(Outcome::Removed(user)) => {
                        if !changed.contains(&user) {
                            this.relationship_removed(user, cx);
                        }
                        None
                    }
                    Err(error) => Some(Notice {
                        failed: true,
                        text: error.to_string().into(),
                    }),
                };
                match (told, notice) {
                    (Told::Toast, Some(notice)) => {
                        let note = if notice.failed {
                            Notification::error(notice.text)
                        } else {
                            Notification::success(notice.text)
                        };
                        window.push_notification(note, cx);
                    }
                    (Told::Toast, None) => {}
                    (Told::InPane, notice) => this.notice = notice,
                }
                cx.notify();
            },
        ));
        cx.notify();
    }
}
