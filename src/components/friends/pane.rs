//! The Home page: your friends, the requests waiting on you, and a form to
//! ask someone new.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::name;
use super::row::FriendRow;
use super::store::{Friends, Notice, SentByName};
use super::tab::Tab;
use crate::components::chat::Author;
use crate::components::loadable::Loadable;
use crate::components::pane_header::PaneHeader;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::design::button;
use crate::design::segmented::segmented;
use crate::design::tokens::{Radius, Tokens};

const BODY_PADDING: f32 = 16.;

pub(in crate::components) struct FriendsPane {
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
        let tabs = segmented("friends-tab", Tab::LISTS, self.tab).build(cx, {
            let view = cx.weak_entity();
            move |tab, window, cx| {
                view.update(cx, |this, cx| this.select(tab, window, cx))
                    .ok();
            }
        });
        let add = if self.tab == Tab::Add {
            button::primary_with_icon("add-friend", IconName::UserPlus, "Add friend", cx)
        } else {
            button::raised_with_icon("add-friend", IconName::UserPlus, "Add friend", cx)
        }
        .on_click(cx.listener(|this, _, window, cx| this.select(Tab::Add, window, cx)));
        PaneHeader::new(IconName::Users, "Friends".into())
            .tool(tabs)
            .tool(add)
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let friends = self.friends.read(cx);
        let t = Tokens::get(cx);
        let notice = friends.notice().map(|notice| notice_line(notice, t));
        if self.tab == Tab::Add {
            return self.add_form(notice, cx).into_any_element();
        }
        let list = match friends.status() {
            Loadable::Loading => div()
                .flex()
                .justify_center()
                .py_4()
                .child(Spinner::new())
                .into_any_element(),
            Loadable::Failed(error) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.danger)
                        .child(error.clone()),
                )
                .child(
                    button::raised("retry-friends", "Try again", cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.friends
                                .update(cx, |friends, cx| friends.load(window, cx))
                        },
                    )),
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
            .child(search_field(&self.search, cx))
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
        let t = Tokens::get(cx);
        let query = self.search.read(cx).value();
        let people = self.tab.list(friends.people(), &query);
        if people.is_empty() {
            let text = if query.trim().is_empty() {
                self.tab.empty()
            } else {
                "No one matches that."
            };
            return div()
                .px(px(10.))
                .py_2()
                .text_size(px(13.))
                .text_color(t.ink_muted)
                .child(text)
                .into_any_element();
        }
        let label = div()
            .px(px(10.))
            .pb(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.ink_faint)
            .child(format!("{} — {}", self.tab_label(), people.len()));
        let busy = friends.busy();
        let media = friends.media().clone();
        let on_profile = emit_from(cx.weak_entity());
        let rows: Vec<_> = people
            .into_iter()
            .map(|person| {
                let user = person.user.id.clone();
                let (accept, remove) = (self.friends.clone(), self.friends.clone());
                let accepted = user.clone();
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

    fn add_form(&self, notice: Option<Div>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let busy = self.friends.read(cx).busy();
        let empty = self.name.read(cx).value().trim().is_empty();
        let send = if busy {
            button::primary_busy("send-request", "Sending", cx)
        } else {
            button::primary("send-request", "Send request", cx)
                .when(empty, |button| button.opacity(0.5).cursor_default())
                .when(!empty, |button| {
                    button.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                })
        };
        div()
            .flex()
            .flex_col()
            .max_w(px(560.))
            .p(px(BODY_PADDING))
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink)
                    .child("Add a friend"),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(t.ink_muted)
                    .child("Type their username, or their full tag."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(well(
                        Input::new(&self.name).appearance(false).disabled(busy),
                        None,
                        cx,
                    )))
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

fn search_field(search: &Entity<InputState>, cx: &App) -> Div {
    well(
        Input::new(search).appearance(false).small(),
        Some(IconName::Search),
        cx,
    )
}

/// A recessed field, as the settings search draws one.
fn well(input: Input, icon: Option<IconName>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .items_center()
        .h(px(34.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .children(icon.map(|icon| {
            Icon::new(icon)
                .size(px(13.))
                .flex_none()
                .text_color(t.ink_faint)
        }))
        .child(div().flex_1().min_w_0().child(input))
}

fn notice_line(notice: &Notice, t: &Tokens) -> Div {
    div()
        .px(px(2.))
        .text_size(px(13.))
        .text_color(if notice.failed { t.danger } else { t.online })
        .child(notice.text.clone())
}
