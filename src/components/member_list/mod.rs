#[allow(clippy::module_inception)]
mod member_list;

use std::ops::Range;
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    v_flex,
};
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
use crate::guild_roles::GuildRoles;
use crate::image_lru::ImageLru;

const ROW_HEIGHT: f32 = 40.;

pub struct MemberListView {
    session: Session,
    guild: GuildId,
    images: Entity<ImageLru>,
    roles: Entity<GuildRoles>,
    user_menu: UserMenu,
    channel: Option<ChannelMemberList>,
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
        images: Entity<ImageLru>,
        user_menu: UserMenu,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            session,
            guild,
            images,
            user_menu,
            _roles_loaded: cx.observe(&roles, |_, _, cx| cx.notify()),
            roles,
            channel: None,
        }
    }

    pub fn show_channel(&mut self, id: ChannelId, cx: &mut Context<Self>) {
        self.channel = Some(ChannelMemberList {
            id,
            scroll: UniformListScrollHandle::new(),
            list: MemberList::default(),
            timed_out: false,
            sync_timeout: None,
        });
        self.roles.update(cx, |roles, cx| roles.load(cx));
        self.request_ranges(cx);
    }

    pub fn hide(&mut self) {
        self.channel = None;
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
        channel.list.apply(update, self.session.media());
        if channel.list.is_complete() {
            channel.sync_timeout = None;
            channel.timed_out = false;
        }
        cx.notify();
    }

    fn request_ranges(&mut self, cx: &mut Context<Self>) {
        let Some(channel) = &mut self.channel else {
            return;
        };
        channel.timed_out = false;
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
        cx.notify();
    }

    fn render_rows(&self, channel: &ChannelMemberList, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let on_profile = emit_from(cx.weak_entity());
        uniform_list(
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
            ranges: channel.list.ranges.clone(),
        })
        .flex_1()
        .min_h_0()
        .w_full()
    }

    fn render_row(&self, index: usize, on_profile: &ProfileHandler, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let row = h_flex().h(px(ROW_HEIGHT)).w_full().min_w_0().gap_2().px_3();
        let Some(item) = self
            .channel
            .as_ref()
            .and_then(|channel| channel.list.rows.get(&index))
        else {
            return row
                .child(div().size_7().flex_none().rounded_full().bg(theme.muted))
                .child(div().h_2().w_24().rounded_full().bg(theme.muted))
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
                row.text_xs()
                    .text_color(theme.muted_foreground)
                    .font_semibold()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(format!("{name} — {}", group.count)),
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
        let theme = cx.theme();
        let name_color = match member.presence {
            Presence::Offline => theme.muted_foreground,
            _ => {
                let roles = self.roles.read(cx).roles();
                member
                    .roles
                    .iter()
                    .filter_map(|id| roles.get(id))
                    .filter(|role| role.color != 0)
                    .max_by(|a, b| {
                        a.position
                            .cmp(&b.position)
                            .then_with(|| b.id.len().cmp(&a.id.len()))
                            .then_with(|| b.id.cmp(&a.id))
                    })
                    .map_or(theme.sidebar_foreground, |role| rgb(role.color).into())
            }
        };

        // UniformList lays out rows in prepaint, outside the outer image cache.
        let row = h_flex()
            .id(SharedString::from(member.user.id.as_str().to_owned()))
            .mx_2()
            .px_2()
            .h_8()
            .gap_1p5()
            .rounded_md()
            .text_color(name_color)
            .hover(|row| {
                row.bg(theme.sidebar_accent.opacity(0.5))
                    .text_color(name_color)
            })
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .text_center()
                    .child(PresenceAvatar::new(
                        member.user.name.clone(),
                        member.user.avatar.clone(),
                        member.presence,
                        px(28.),
                        theme.sidebar,
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(EmojiText::new(member.user.name.clone())),
            );
        let row = opens_profile(row, member.user.clone(), on_profile);
        image_cache(self.images.clone())
            .w_full()
            .child(
                v_flex()
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .justify_center()
                    .child(self.user_menu.attach(row, &member.user)),
            )
            .into_any_element()
    }
}

impl Render for MemberListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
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
                .px_3()
                .py_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No members to display")
                .into_any_element(),
            _ => div().into_any_element(),
        };
        let timed_out = self
            .channel
            .as_ref()
            .is_some_and(|channel| channel.timed_out);
        v_flex()
            .w(px(224.))
            .h_full()
            .flex_none()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.sidebar_border)
            .children(timed_out.then(|| {
                h_flex()
                    .flex_none()
                    .px_3()
                    .gap_2()
                    .text_xs()
                    .child("Member list unavailable")
                    .child(
                        Button::new("retry-members")
                            .ghost()
                            .xsmall()
                            .label("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.request_ranges(cx))),
                    )
            }))
            .child(body)
    }
}

struct Viewport {
    view: WeakEntity<MemberListView>,
    channel: ChannelId,
    ranges: Vec<MemberRange>,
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
            if ranges != self.ranges {
                let (view, id) = (self.view.clone(), self.channel.clone());
                // Prepaint can read the view; publish the subscription after the frame.
                window.defer(cx, move |_, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(channel) = &mut this.channel
                            && channel.id == id
                            && channel.list.ranges != ranges
                        {
                            channel.list.set_ranges(ranges);
                            this.request_ranges(cx);
                        }
                    })
                    .ok();
                });
            }
        }
        div().into_any_element()
    }
}
