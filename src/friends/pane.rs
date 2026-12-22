use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::name;
use super::row::FriendRow;
use super::store::{self, Friends, SentByName};
use super::tab::Tab;
use crate::chat::Author;
use crate::members::profile_trigger::{ProfileRequested, emit_from};
use crate::widgets::loadable::Loadable;
use lemon_components::button::Button;
use lemon_components::card::section_label;
use lemon_components::choice::Segmented;
use lemon_components::control::Tone;
use lemon_components::feedback::{EmptyState, Loading, Note, Notice};
use lemon_components::field::TextField;
use lemon_components::pane::PaneHeader;
use lemon_theme::tokens::{TextSize, Tokens};

const BODY_PADDING: f32 = 16.;

pub(crate) struct FriendsPane {
    friends: Entity<Friends>,
    tab: Tab,
    search: Entity<InputState>,
    name: Entity<InputState>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<ProfileRequested> for FriendsPane {}

impl FriendsPane {
    pub fn new(friends: Entity<Friends>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search friends"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("username or lemon#1234"));
        let subscriptions = [
            cx.observe(&friends, |_, _, cx| cx.notify()),
            cx.subscribe_in(&friends, window, |this, _, _: &SentByName, window, cx| {
                this.name
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &name,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.send(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        Self {
            friends,
            tab: Tab::Online,
            search,
            name,
            _subscriptions: subscriptions,
        }
    }

    fn select(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.friends
            .update(cx, |friends, cx| friends.clear_notice(cx));
        if tab == Tab::Add {
            self.name.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.name.read(cx).value().to_string();
        self.friends
            .update(cx, |friends, cx| match name::parse(&typed) {
                Ok(Some((username, number))) => friends.send_by_name(username, number, window, cx),
                Ok(None) => {}
                Err(reason) => friends.refuse(reason, cx),
            });
    }

    fn header(&self, cx: &mut Context<Self>) -> PaneHeader {
        let tabs = Segmented::new("friends-tab", Tab::LISTS, self.tab).on_select({
            let view = cx.weak_entity();
            move |tab, window, cx| {
                view.update(cx, |this, cx| this.select(tab, window, cx))
                    .ok();
            }
        });
        let add = Button::new("add-friend", "Add friend").icon(IconName::UserPlus);
        let add = match self.tab {
            Tab::Add => add.primary(),
            _ => add,
        }
        .on_click(cx.listener(|this, _, window, cx| this.select(Tab::Add, window, cx)));
        PaneHeader::new(IconName::Users, "Friends".into())
            .tool(tabs)
            .tool(add)
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let friends = self.friends.read(cx);
        let notice = friends.notice().map(notice_line);
        if self.tab == Tab::Add {
            return self.add_form(notice, cx).into_any_element();
        }
        let list = match friends.status() {
            Loadable::Loading => Loading::new().into_any_element(),
            Loadable::Failed(error) => Notice::error(error.clone())
                .action(
                    Button::new("retry-friends", "Retry")
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.friends
                                .update(cx, |friends, cx| friends.load(window, cx));
                        })),
                )
                .into_any_element(),
            Loadable::Loaded(()) => self.list(cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .p(px(BODY_PADDING))
            .gap(px(12.))
            .child(TextField::search(&self.search).label("Search friends"))
            .children(notice)
            .child(
                div()
                    .id("friend-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .into_any_element()
    }

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let friends = self.friends.read(cx);
        let query = self.search.read(cx).value();
        let people = self.tab.list(friends.people(), &query);
        if people.is_empty() {
            let text = if query.trim().is_empty() {
                self.tab.empty()
            } else {
                "No one matches that."
            };
            return EmptyState::new(text).into_any_element();
        }
        let label = section_label(format!("{} — {}", self.tab_label(), people.len()), cx)
            .px(px(10.))
            .pb(px(6.));
        let busy = friends.busy();
        let media = friends.media().clone();
        let on_profile = emit_from(cx.weak_entity());
        let rows: Vec<_> = people
            .into_iter()
            .map(|person| {
                let user = person.user.id;
                let (accept, remove) = (self.friends.clone(), self.friends.clone());
                let accepted = user;
                FriendRow::new(
                    Author::new(person.user, &media),
                    person.kind,
                    person.presence,
                    on_profile.clone(),
                )
                .busy(busy)
                .on_accept(move |_, window, cx| {
                    accept.update(cx, |friends, cx| friends.accept(&accepted, window, cx));
                })
                .on_remove(move |_, window, cx| {
                    remove.update(cx, |friends, cx| friends.remove(&user, window, cx));
                })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(label)
            .children(rows)
            .into_any_element()
    }

    fn tab_label(&self) -> &'static str {
        Tab::LISTS
            .iter()
            .find(|(tab, _)| *tab == self.tab)
            .map_or("", |(_, label)| label)
    }

    fn add_form(&self, notice: Option<Note>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let busy = self.friends.read(cx).busy();
        let empty = self.name.read(cx).value().trim().is_empty();
        let send = Button::new("send-request", "Send request")
            .primary()
            .busy(busy)
            .disabled(empty)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        div()
            .flex()
            .flex_col()
            .max_w(px(560.))
            .p(px(BODY_PADDING))
            .gap(px(10.))
            .child(
                div()
                    .text_size(TextSize::Title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink)
                    .child("Add a friend"),
            )
            .child(
                div()
                    .text_size(TextSize::Body)
                    .text_color(t.ink_muted)
                    .child("Type their username, or their full tag."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(TextField::new(&self.name).label("Username").disabled(busy)),
                    )
                    .child(send),
            )
            .children(notice)
    }
}

impl Render for FriendsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(self.body(cx)))
    }
}

fn notice_line(notice: &store::Notice) -> Note {
    Note::new(notice.text.clone()).tone(match notice.failed {
        true => Tone::Danger,
        false => Tone::Online,
    })
}
