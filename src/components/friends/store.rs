//! Who you are friends with, who has asked, and who is online. Filled from
//! the gateway and the relationships endpoint, and changed through the API.

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use crate::components::loadable::Loadable;
use crate::runtime::{spawn_mutation, spawn_request};
use fluxer_client::{Media, Session};
use fluxer_model::{GuildMember, Relationship, RelationshipKind, User, UserId, UserPresence};
use lemon_state::{Outcome, Person, Presence};

pub(in crate::components) struct Friends {
    session: Session,
    list: lemon_state::Friends,
    status: Loadable<()>,
    load: Option<Task<()>>,
    action: Option<Task<()>>,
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

impl Friends {
    pub fn new(session: Session) -> Self {
        Self {
            session,
            list: lemon_state::Friends::default(),
            status: Loadable::Loading,
            load: None,
            action: None,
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
        self.list.start_load();
        let session = self.session.clone();
        self.load = Some(spawn_request(
            window,
            cx,
            async move { session.relationships().await },
            |this, result, _, cx| {
                this.load = None;
                this.status = match result {
                    Ok(relationships) => {
                        this.list.finish_load(Some(relationships));
                        Loadable::Loaded(())
                    }
                    Err(error) => {
                        this.list.finish_load(None);
                        Loadable::Failed(error.to_string().into())
                    }
                };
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
        self.list.replace(relationships, users);
        self.status = Loadable::Loaded(());
        cx.notify();
    }

    pub fn relationship_changed(&mut self, relationship: Relationship, cx: &mut Context<Self>) {
        self.list.changed(relationship);
        cx.notify();
    }

    pub fn relationship_removed(&mut self, user: UserId, cx: &mut Context<Self>) {
        self.list.removed(user);
        cx.notify();
    }

    pub fn replace_presences(&mut self, presences: Vec<UserPresence>, cx: &mut Context<Self>) {
        self.list
            .replace_presences(presences.iter().filter_map(UserPresence::reported_status));
        cx.notify();
    }

    pub fn presences_changed(&mut self, presences: &[UserPresence], cx: &mut Context<Self>) {
        if self
            .list
            .update_presences(presences.iter().filter_map(UserPresence::reported_status))
        {
            cx.notify();
        }
    }

    pub fn member_presences<'a>(
        &mut self,
        members: impl IntoIterator<Item = &'a GuildMember>,
        cx: &mut Context<Self>,
    ) {
        if self
            .list
            .update_presences(members.into_iter().filter_map(|member| {
                Some((member.user.id, member.presence.as_ref()?.status.as_deref()?))
            }))
        {
            cx.notify();
        }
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
        self.list.presence(user)
    }

    pub fn kind(&self, user: &UserId) -> Option<RelationshipKind> {
        self.list.kind(user)
    }

    /// Whether a request is out, during which no other may start.
    pub fn busy(&self) -> bool {
        self.action.is_some()
    }

    /// Everyone on the list whose user is known.
    pub fn people(&self) -> impl Iterator<Item = Person<'_>> {
        self.list.people()
    }

    /// Asks `user` to be friends, or accepts if they asked first. Told in a
    /// toast, since it comes from a menu.
    pub fn befriend(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        let action = match self.kind(user) {
            None => Action::Request(*user),
            Some(RelationshipKind::Incoming) => Action::Accept(*user),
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
        self.run(Action::Accept(*user), Told::InPane, window, cx);
    }

    /// Unfriends, or declines or cancels a request.
    pub fn remove(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        self.run(Action::Remove(*user), Told::InPane, window, cx);
    }

    /// Shows why the pane refused a request before sending it.
    pub fn refuse(&mut self, reason: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            failed: true,
            text: reason.into(),
        });
        cx.notify();
    }

    fn run(&mut self, action: Action, told: Told, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let by_name = matches!(action, Action::ByName(..));
        self.notice = None;
        self.list.start_action();
        let session = self.session.clone();
        self.action = Some(spawn_mutation(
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
                let notice = match &result {
                    Ok(Outcome::Changed(relationship)) => {
                        let friends = relationship.kind == RelationshipKind::Friend;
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
                    Ok(Outcome::Removed(_)) => None,
                    Err(error) => Some(Notice {
                        failed: true,
                        text: error.to_string().into(),
                    }),
                };
                this.list.finish_action(result.ok());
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
