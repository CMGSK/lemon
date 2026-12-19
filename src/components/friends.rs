use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{Relationship, RelationshipKind, Session, User, UserId, UserPresence};
use crate::components::chat::Author;
use crate::components::emoji_text::EmojiText;
use crate::components::loadable::Loadable;
use crate::components::presence::Presence;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::profile_trigger::ProfileRequested;
use crate::runtime::spawn_request;

pub(super) struct FriendsView {
    session: Session,
    relationships: HashMap<UserId, Relationship>,
    presences: HashMap<UserId, Presence>,
    tab: Tab,
    search: Entity<InputState>,
    tag: Entity<InputState>,
    status: Loadable<()>,
    load: Option<Task<()>>,
    action: Option<Task<()>>,
    // A REST response can arrive after a newer gateway event for the same user.
    changed_while_loading: HashSet<UserId>,
    changed_during_action: HashSet<UserId>,
    notice: Option<(bool, SharedString)>,
    _input: [Subscription; 2],
}

impl EventEmitter<ProfileRequested> for FriendsView {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Online,
    All,
    Pending,
    Add,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::All => "All",
            Self::Pending => "Pending requests",
            Self::Add => "Add friend",
        }
    }

    fn matches(self, kind: RelationshipKind, presence: Presence) -> bool {
        match self {
            Self::Online => {
                kind == RelationshipKind::Friend && !matches!(presence, Presence::Offline)
            }
            Self::All => kind == RelationshipKind::Friend,
            Self::Pending => matches!(
                kind,
                RelationshipKind::Incoming | RelationshipKind::Outgoing
            ),
            Self::Add => false,
        }
    }
}

enum Action {
    Add(String, Option<String>),
    Request(UserId),
    Accept(UserId),
    Remove(UserId),
}

#[derive(Clone, Copy)]
enum Feedback {
    Inline,
    Toast,
}

enum ActionResult {
    Changed(Relationship),
    Removed(UserId),
}

impl FriendsView {
    pub fn new(session: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search friends"));
        let tag = cx.new(|cx| InputState::new(window, cx).placeholder("username#1234"));
        let input = [
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &tag,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } if this.tab == Tab::Add => this.add(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        Self {
            session,
            relationships: HashMap::new(),
            presences: HashMap::new(),
            tab: Tab::Online,
            search,
            tag,
            status: Loadable::Loading,
            load: None,
            action: None,
            changed_while_loading: HashSet::new(),
            changed_during_action: HashSet::new(),
            notice: None,
            _input: input,
        }
    }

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

    fn record_change(&mut self, user: &UserId) {
        if self.load.is_some() {
            self.changed_while_loading.insert(user.clone());
        }
        if self.action.is_some() {
            self.changed_during_action.insert(user.clone());
        }
    }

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

    pub fn replace_presences(&mut self, presences: Vec<UserPresence>, cx: &mut Context<Self>) {
        self.presences.clear();
        for presence in presences {
            self.update_presence(presence);
        }
        cx.notify();
    }

    pub fn presence_changed(&mut self, presence: UserPresence, cx: &mut Context<Self>) {
        self.update_presence(presence);
        cx.notify();
    }

    fn update_presence(&mut self, presence: UserPresence) {
        if presence.guild_id.is_some() {
            return;
        }
        let status = Presence::from_status(presence.status.as_deref());
        match status {
            Presence::Offline => self.presences.remove(&presence.user.id),
            _ => self.presences.insert(presence.user.id, status),
        };
    }

    pub fn presence(&self, user: &UserId) -> Presence {
        self.presences
            .get(user)
            .copied()
            .unwrap_or(Presence::Offline)
    }

    pub fn relationship_kind(&self, user: &UserId) -> Option<RelationshipKind> {
        self.relationships
            .get(user)
            .map(|relationship| relationship.kind)
    }

    pub fn action_pending(&self) -> bool {
        self.action.is_some()
    }

    pub fn request_friend(&mut self, user: &UserId, window: &Window, cx: &mut Context<Self>) {
        let action = match self.relationship_kind(user) {
            None => Action::Request(user.clone()),
            Some(RelationshipKind::Incoming) => Action::Accept(user.clone()),
            _ => return,
        };
        self.run(action, Feedback::Toast, window, cx);
    }

    fn add(&mut self, window: &Window, cx: &mut Context<Self>) {
        let tag = self.tag.read(cx).value();
        let name = tag.trim();
        if name.is_empty() {
            return;
        }
        let (username, discriminator) = match name.split_once('#') {
            Some((username, discriminator))
                if !username.is_empty()
                    && (1..=4).contains(&discriminator.len())
                    && discriminator.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                (username, Some(discriminator.to_owned()))
            }
            Some(_) => {
                self.notice = Some((true, "Enter a username or a tag like username#1234.".into()));
                cx.notify();
                return;
            }
            None => (name, None),
        };
        self.run(
            Action::Add(username.to_owned(), discriminator),
            Feedback::Inline,
            window,
            cx,
        );
    }

    fn run(&mut self, action: Action, feedback: Feedback, window: &Window, cx: &mut Context<Self>) {
        if self.action_pending() {
            return;
        }
        let from_tag = matches!(action, Action::Add(..));
        self.notice = None;
        let session = self.session.clone();
        self.action = Some(spawn_request(
            window,
            cx,
            async move {
                match action {
                    Action::Add(username, discriminator) => session
                        .add_friend(&username, discriminator.as_deref())
                        .await
                        .map(ActionResult::Changed),
                    Action::Request(user) => session
                        .send_friend_request(&user)
                        .await
                        .map(ActionResult::Changed),
                    Action::Accept(user) => session
                        .accept_friend(&user)
                        .await
                        .map(ActionResult::Changed),
                    Action::Remove(user) => session
                        .remove_relationship(&user)
                        .await
                        .map(|()| ActionResult::Removed(user)),
                }
            },
            move |this, result, window, cx| {
                this.action = None;
                let changed = std::mem::take(&mut this.changed_during_action);
                let notice = match result {
                    Ok(ActionResult::Changed(relationship)) => {
                        let friends = relationship.kind == RelationshipKind::Friend;
                        if !changed.contains(&relationship.id) {
                            this.relationship_changed(relationship, cx);
                        }
                        if from_tag {
                            this.tag
                                .update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        if from_tag || matches!(feedback, Feedback::Toast) {
                            let message = if friends {
                                "Friend added."
                            } else {
                                "Friend request sent."
                            };
                            Some((false, message.into()))
                        } else {
                            None
                        }
                    }
                    Ok(ActionResult::Removed(user)) => {
                        if !changed.contains(&user) {
                            this.relationship_removed(user, cx);
                        }
                        None
                    }
                    Err(error) => Some((true, error.to_string().into())),
                };
                match (feedback, notice) {
                    (Feedback::Toast, Some((true, message))) => {
                        window.push_notification(Notification::error(message), cx);
                    }
                    (Feedback::Toast, Some((false, message))) => {
                        window.push_notification(Notification::success(message), cx);
                    }
                    (Feedback::Inline, notice) => this.notice = notice,
                    (Feedback::Toast, None) => {}
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.notice = None;
        if tab == Tab::Add {
            self.tag.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn add_form(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(div().font_semibold().child("Add a friend"))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Enter their Fluxer username or full tag."),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.tag)))
                    .child(
                        Button::new("send-request")
                            .primary()
                            .label("Send friend request")
                            .disabled(
                                self.action.is_some()
                                    || self.tag.read(cx).value().trim().is_empty(),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
    }

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        match &self.status {
            Loadable::Loading => return div().py_2().child(Spinner::new()).into_any_element(),
            Loadable::Failed(error) => {
                return v_flex()
                    .gap_2()
                    .items_start()
                    .child(div().text_color(theme.danger).child(error.clone()))
                    .child(
                        Button::new("retry-friends")
                            .outline()
                            .small()
                            .label("Retry")
                            .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                    )
                    .into_any_element();
            }
            Loadable::Loaded(()) => {}
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<_> = self
            .relationships
            .values()
            .filter_map(|relationship| {
                let user = relationship.user.as_ref()?;
                let presence = self.presence(&user.id);
                let name = relationship
                    .nickname
                    .as_deref()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| user.display_name());
                (self.tab.matches(relationship.kind, presence)
                    && (name.to_lowercase().contains(&query)
                        || user.username.to_lowercase().contains(&query)
                        || user.display_name().to_lowercase().contains(&query)))
                .then(|| (name.to_lowercase(), name, relationship.kind, user, presence))
            })
            .collect();
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.3.id.as_str().cmp(b.3.id.as_str()))
        });
        if rows.is_empty() {
            let text = if !query.is_empty() {
                "No matches"
            } else {
                match self.tab {
                    Tab::Online => "No friends online",
                    Tab::Pending => "No pending requests",
                    _ => "No friends yet",
                }
            };
            return div()
                .py_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element();
        }
        v_flex()
            .w_full()
            .children(
                rows.into_iter().map(|(_, name, kind, user, presence)| {
                    self.row(name, kind, user, presence, cx)
                }),
            )
            .into_any_element()
    }

    fn row(
        &self,
        name: &str,
        kind: RelationshipKind,
        user: &User,
        presence: Presence,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let author = Author::new(user, self.session.media());
        let busy = self.action.is_some();
        let status = match kind {
            RelationshipKind::Incoming => "Incoming friend request",
            RelationshipKind::Outgoing => "Outgoing friend request",
            _ => presence.label(),
        };
        let profile = Button::new("view-profile")
            .ghost()
            .small()
            .icon(IconName::UserRound)
            .tooltip("View profile")
            .accessibility_label("View profile")
            .on_click(cx.listener({
                let author = author.clone();
                move |_, click: &ClickEvent, _, cx| {
                    cx.emit(ProfileRequested {
                        user: author.clone(),
                        beside: Bounds::new(click.position(), size(px(0.), px(0.))),
                    })
                }
            }));
        let first = match kind {
            RelationshipKind::Friend => Some(
                Button::new("send-message")
                    .ghost()
                    .small()
                    .icon(IconName::MessageCircle)
                    .tooltip("Direct messaging is not available yet")
                    .accessibility_label("Send message")
                    .disabled(true),
            ),
            RelationshipKind::Incoming => Some(
                Button::new("accept-request")
                    .ghost()
                    .small()
                    .icon(IconName::Check)
                    .tooltip("Accept request")
                    .accessibility_label("Accept request")
                    .disabled(busy)
                    .on_click(cx.listener({
                        let user = user.id.clone();
                        move |this, _, window, cx| {
                            this.run(Action::Accept(user.clone()), Feedback::Inline, window, cx)
                        }
                    })),
            ),
            _ => None,
        };
        let (remove_icon, remove_label) = match kind {
            RelationshipKind::Incoming => (IconName::X, "Decline request"),
            RelationshipKind::Outgoing => (IconName::X, "Cancel request"),
            _ => (IconName::UserMinus, "Remove friend"),
        };
        let id = user.id.clone();
        h_flex()
            .id(SharedString::from(id.as_str().to_owned()))
            .w_full()
            .gap_3()
            .px_2()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .child(PresenceAvatar::new(
                author.name,
                author.avatar,
                presence,
                px(36.),
                theme.background,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_semibold()
                            .child(EmojiText::new(SharedString::from(name.to_owned()))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_none()
                    .children(first)
                    .child(
                        Button::new("remove-relationship")
                            .ghost()
                            .small()
                            .icon(remove_icon)
                            .tooltip(remove_label)
                            .accessibility_label(remove_label)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run(Action::Remove(id.clone()), Feedback::Inline, window, cx);
                            })),
                    )
                    .child(profile),
            )
    }
}

impl Render for FriendsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tabs = [Tab::Online, Tab::All, Tab::Pending, Tab::Add].map(|tab| {
            let button = Button::new(tab.label()).small().label(tab.label());
            let button = if tab == Tab::Add {
                button.primary()
            } else if self.tab == tab {
                button.secondary()
            } else {
                button.ghost()
            };
            button
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(tab, window, cx)))
        });
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .flex_wrap()
                    .min_h_12()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .children(tabs),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .child(if self.tab == Tab::Add {
                        self.add_form(cx).into_any_element()
                    } else {
                        Input::new(&self.search).into_any_element()
                    })
                    .children(self.notice.as_ref().map(|(failed, text)| {
                        div()
                            .text_sm()
                            .text_color(if *failed { theme.danger } else { theme.success })
                            .child(text.clone())
                    }))
                    .when(self.tab != Tab::Add, |pane| {
                        pane.child(
                            div()
                                .id("friend-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(self.list(cx)),
                        )
                    }),
            )
    }
}
