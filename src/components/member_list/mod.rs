#[allow(clippy::module_inception)]
mod member_list;

use std::ops::Range;
use std::time::Duration;

use gpui_kit::component::{h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::member_list::{MemberList, MemberRow, Row, viewport_ranges};
use crate::api::{ChannelId, GuildId, MemberListUpdate, MemberRange, Session, UserId};
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::presence::Presence;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::profile_trigger::{
    ProfileHandler, ProfileRequested, emit_from, opens_profile,
};
use crate::components::smooth_scroll::SmoothScroll;
use crate::components::user_avatar::corner;
use crate::design::button;
use crate::design::tokens::{CONTROL_RADIUS, Tokens};
use crate::guild_roles::GuildRoles;
use crate::remembered::Remembered;

/// Every row in the uniform list, section labels included.
const ROW_HEIGHT: f32 = 44.;
const AVATAR: f32 = 32.;
/// The hover card inside a row, which leaves a hairline of air between rows.
const CARD_HEIGHT: f32 = 40.;
/// Channels whose last list is kept, so going back shows it at once while
/// the server resyncs it.
const REMEMBERED: usize = 8;

pub struct MemberListView {
    session: Session,
    guild: GuildId,
    roles: Entity<GuildRoles>,
    user_menu: UserMenu,
    channel: Option<ChannelMemberList>,
    subscribed: bool,
    remembered: Remembered<ChannelId, ChannelMemberList>,
    _roles_loaded: Subscription,
}

struct ChannelMemberList {
    id: ChannelId,
    scroll: UniformListScrollHandle,
    list: MemberList,
    timed_out: bool,
    sync_timeout: Option<Task<()>>,
}

pub struct MemberRangesChanged(pub ChannelId, pub Vec<MemberRange>);

impl EventEmitter<MemberRangesChanged> for MemberListView {}

impl EventEmitter<ProfileRequested> for MemberListView {}

impl MemberListView {
    pub fn new(
        session: Session,
        guild: GuildId,
        roles: Entity<GuildRoles>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            session,
            guild,
            _roles_loaded: cx.observe(&roles, |this, roles, cx| {
                let roles = roles.read(cx).roles();
                if let Some(channel) = &mut this.channel {
                    channel.list.recolor(roles);
                }
                cx.notify();
            }),
            roles,
            user_menu,
            channel: None,
            subscribed: false,
            remembered: Remembered::new(REMEMBERED),
        }
    }

    pub fn show_channel(&mut self, id: ChannelId, cx: &mut Context<Self>) {
        if self
            .channel
            .as_ref()
            .is_some_and(|channel| channel.id == id)
        {
            if !self.subscribed {
                self.request_ranges(false, cx);
            }
            return;
        }
        self.hide();
        let mut channel = self
            .remembered
            .take(&id)
            .unwrap_or_else(|| ChannelMemberList {
                id,
                scroll: UniformListScrollHandle::new(),
                list: MemberList::default(),
                timed_out: false,
                sync_timeout: None,
            });
        channel.list.recolor(self.roles.read(cx).roles());
        self.channel = Some(channel);
        self.roles.update(cx, |roles, cx| roles.load(cx));
        self.request_ranges(true, cx);
    }

    /// Marks the gateway subscription paused while keeping the current rows
    /// mounted (e.g. while the drawer slides shut), so reopening re-subscribes.
    pub fn pause(&mut self) {
        self.subscribed = false;
        if let Some(channel) = &mut self.channel {
            channel.sync_timeout = None;
        }
    }

    /// Keeps the list for when its channel is shown again. Only the shown
    /// channel gets live updates, so it is resynced then.
    pub fn hide(&mut self) {
        self.subscribed = false;
        let Some(mut channel) = self.channel.take() else {
            return;
        };
        channel.sync_timeout = None;
        channel.timed_out = false;
        // One never synced would only bring the spinner back.
        if channel.list.member_count.is_some() {
            self.remembered.keep(channel.id.clone(), channel);
        }
    }

    /// Known only for the members around those on screen.
    pub fn presence(&self, user: &UserId) -> Option<Presence> {
        let channel = self.channel.as_ref()?;
        channel.list.rows.values().find_map(|row| match row {
            Row::Member(member) if member.user.id == *user => Some(member.presence),
            Row::Member(_) | Row::Group(_) => None,
        })
    }

    pub fn apply_live(&mut self, update: MemberListUpdate, cx: &mut Context<Self>) {
        let Some(channel) = &mut self.channel else {
            return;
        };
        if !update.is_member_list_update(&self.guild, &channel.id) {
            return;
        }
        let roles = self.roles.read(cx).roles().clone();
        channel.list.apply(update, self.session.media(), &roles);
        if channel.list.is_complete() {
            channel.sync_timeout = None;
            channel.timed_out = false;
        }
        cx.notify();
    }

    fn request_ranges(&mut self, notify: bool, cx: &mut Context<Self>) {
        let Some(channel) = &mut self.channel else {
            return;
        };
        self.subscribed = true;
        let cleared_timeout = std::mem::replace(&mut channel.timed_out, false);
        channel.sync_timeout = None;
        cx.emit(MemberRangesChanged(
            channel.id.clone(),
            channel.list.ranges.clone(),
        ));
        if !channel.list.is_complete() {
            channel.sync_timeout = Some(cx.spawn(async |view, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                // A range change can receive only the newly added rows. Resending
                // the same range asks for a full sync if some slots are still missing.
                view.update(cx, |this, cx| {
                    if let Some(channel) = &this.channel {
                        cx.emit(MemberRangesChanged(
                            channel.id.clone(),
                            channel.list.ranges.clone(),
                        ));
                    }
                })
                .ok();
                cx.background_executor().timer(Duration::from_secs(6)).await;
                view.update(cx, |this, cx| {
                    if let Some(channel) = &mut this.channel {
                        channel.timed_out = true;
                        channel.sync_timeout = None;
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
        if notify || cleared_timeout {
            cx.notify();
        }
    }

    fn render_rows(&self, channel: &ChannelMemberList, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let on_profile = emit_from(cx.weak_entity());
        let rows = uniform_list(
            "member-rows",
            channel.list.row_count,
            move |range, _, cx| {
                let this = view.read(cx);
                range
                    .map(|index| this.render_row(index, &on_profile, cx))
                    .collect()
            },
        )
        .track_scroll(&channel.scroll)
        .with_decoration(Viewport {
            view: cx.weak_entity(),
            channel: channel.id.clone(),
        })
        .flex_1()
        .min_h_0()
        .w_full();
        SmoothScroll::new(
            SharedString::from(format!("members-smooth-{}", channel.id.as_str())),
            &channel.scroll,
            rows,
        )
    }

    fn render_row(&self, index: usize, on_profile: &ProfileHandler, cx: &App) -> AnyElement {
        let t = Tokens::get(cx);
        let Some(item) = self
            .channel
            .as_ref()
            .and_then(|channel| channel.list.rows.get(&index))
        else {
            return h_flex()
                .h(px(ROW_HEIGHT))
                .w_full()
                .px(px(16.))
                .gap(px(10.))
                .child(
                    div()
                        .size(px(AVATAR))
                        .flex_none()
                        .rounded(corner(px(AVATAR), cx))
                        .bg(t.hover),
                )
                .child(div().h(px(10.)).w_24().rounded(px(999.)).bg(t.hover))
                .into_any_element();
        };
        match item {
            Row::Group(group) => {
                let name = match group.id.as_str() {
                    "online" => "Online",
                    "offline" => "Offline",
                    id => self
                        .roles
                        .read(cx)
                        .roles()
                        .get(id)
                        .map_or("Role", |role| role.name.as_str()),
                };
                // Sits at the foot of its row, against the members it heads.
                h_flex()
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .min_w_0()
                    .items_end()
                    .px(px(16.))
                    .pb(px(6.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink_faint)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(format!("{name} · {}", group.count)),
                    )
                    .into_any_element()
            }
            Row::Member(member) => self.render_member(member, on_profile.clone(), cx),
        }
    }

    fn render_member(
        &self,
        member: &MemberRow,
        on_profile: ProfileHandler,
        cx: &App,
    ) -> AnyElement {
        let t = Tokens::get(cx);
        let offline = matches!(member.presence, Presence::Offline);
        let name_color = match member.presence {
            Presence::Offline => t.ink_muted,
            _ => member.color.map_or(t.ink, |color| rgb(color).into()),
        };

        let hover = t.hover;
        let row = h_flex()
            .id(member.element_id.clone())
            .mx(px(8.))
            .px(px(8.))
            .h(px(CARD_HEIGHT))
            .gap(px(10.))
            .rounded(px(CONTROL_RADIUS + 2.))
            .cursor_pointer()
            // Offline members recede, and come back while pointed at.
            .when(offline, |row| row.opacity(0.5))
            .hover(move |row| row.bg(hover).opacity(1.))
            .child(PresenceAvatar::new(
                member.user.name.clone(),
                member.user.avatar.clone(),
                member.presence,
                px(AVATAR),
                t.sheet.opacity(1.),
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(name_color)
                    .child(EmojiText::new(member.user.name.clone())),
            );
        let row = opens_profile(row, member.user.clone(), on_profile);
        v_flex()
            .h(px(ROW_HEIGHT))
            .w_full()
            .justify_center()
            .child(UserMenu::attach(row, &member.user))
            .into_any_element()
    }
}

impl Render for MemberListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = Tokens::get(cx).ink_muted;
        let body = match &self.channel {
            Some(channel) if channel.list.row_count > 0 => {
                self.render_rows(channel, cx).into_any_element()
            }
            Some(channel) if channel.list.member_count.is_none() && !channel.timed_out => div()
                .flex()
                .justify_center()
                .py_4()
                .child(Spinner::new())
                .into_any_element(),
            Some(channel) if channel.list.member_count.is_some() => div()
                .px(px(16.))
                .py_2()
                .text_sm()
                .text_color(muted)
                .child("No members to display")
                .into_any_element(),
            _ => div().into_any_element(),
        };
        let timed_out = self
            .channel
            .as_ref()
            .is_some_and(|channel| channel.timed_out);
        v_flex()
            .size_full()
            .children(timed_out.then(|| {
                h_flex()
                    .flex_none()
                    .px(px(16.))
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child("Member list unavailable")
                    .child(
                        button::raised("retry-members", "Retry", cx)
                            .h(px(24.))
                            .px(px(9.))
                            .text_size(px(11.5))
                            .on_click(cx.listener(|this, _, _, cx| this.request_ranges(true, cx))),
                    )
            }))
            .child(body)
    }
}

struct Viewport {
    view: WeakEntity<MemberListView>,
    channel: ChannelId,
}

impl UniformListDecoration for Viewport {
    fn compute(
        &self,
        visible: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if !visible.is_empty() {
            let ranges = viewport_ranges(visible, count);
            let unchanged = self
                .view
                .read_with(cx, |this, _| {
                    this.channel.as_ref().is_none_or(|channel| {
                        channel.id != self.channel || channel.list.ranges == ranges
                    })
                })
                .unwrap_or(true);
            if !unchanged {
                let (view, id) = (self.view.clone(), self.channel.clone());
                // Prepaint can read the view; publish the subscription after the frame.
                window.defer(cx, move |_, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(channel) = &mut this.channel
                            && channel.id == id
                            && channel.list.ranges != ranges
                        {
                            channel.list.set_ranges(ranges);
                            this.request_ranges(false, cx);
                        }
                    })
                    .ok();
                });
            }
        }
        div().into_any_element()
    }
}
