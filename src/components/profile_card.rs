use std::cmp::Reverse;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::base::{Align, Placement, Positioner};
use gpui_kit::component::{h_flex, skeleton::Skeleton, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::components::chat::Author;
use crate::components::loadable::Loadable;
use crate::components::main_view::MainView;
use crate::components::presence_avatar::presence_dot;
use crate::components::profile_trigger::ProfileRequested;
use crate::guild_roles::GuildRoles;
use crate::prefetch;
use fluxer_client::Media;
use fluxer_model::{GuildId, GuildRole, Profile, ProfileMember};
use lemon_components::emoji_text::EmojiText;
use lemon_components::markup::inline;
use lemon_components::modal_overlay::{OverlayCloseRequested, close_on_escape};
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_components::user_avatar::{AvatarSource, UserAvatar, corner};
use lemon_state::Presence;
use lemon_theme::surface::{Tip as _, icon_button, raised};
use lemon_theme::tokens::{Radius, Tokens};

// Fluxer's `PROFILE_POPOUT_GEOMETRY`.
const WIDTH: f32 = 300.;
const MAX_HEIGHT: f32 = 520.;
const BANNER_HEIGHT: f32 = 105.;
const AVATAR: f32 = 80.;
const AVATAR_RING: f32 = 6.;
const AVATAR_LEFT: f32 = 10.;
const AVATAR_TOP: f32 = 55.;
const HEADER_HEIGHT: f32 = AVATAR_TOP + AVATAR + AVATAR_RING * 2.;
const PRESENCE_DOT: f32 = 22.;

/// What to keep between the card and the element it opened from, and the
/// window's edges.
const GAP: Pixels = px(8.);
const POP_STIFFNESS: f32 = 560.;
const POP_DAMPING: f32 = 34.;

/// Someone's profile, beside where they were clicked. Shows who they are at
/// once, and the rest when it loads.
pub(super) struct ProfileCard {
    user: Author,
    beside: Bounds<Pixels>,
    placement: Placement,
    /// `None` when it isn't known.
    presence: Option<Presence>,
    profile: Loadable<Arc<Profile>>,
    banner: Option<AvatarSource>,
    /// `None` outside a guild, where no one has roles.
    roles: Option<Entity<GuildRoles>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Spring pop-out progress (`0.0 -> 1.0`), active only until settled.
    progress: f32,
    velocity: f32,
    last_frame: Option<Instant>,
    /// True when dismissed by pressing down on the trigger that opened this
    /// card, so the matching mouse-up click doesn't immediately reopen it.
    dismissed_on_trigger: bool,
    _load: Option<Task<()>>,
    _roles_loaded: Option<Subscription>,
}

impl EventEmitter<OverlayCloseRequested> for ProfileCard {}

impl ProfileCard {
    pub(super) fn new(
        request: ProfileRequested,
        profile: prefetch::Pending<Arc<Profile>>,
        media: Media,
        guild: Option<(GuildId, Entity<GuildRoles>)>,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let ProfileRequested {
            user,
            beside,
            placement,
            ..
        } = request;
        let (guild, roles) = guild.unzip();
        let roles_loaded = roles.as_ref().map(|roles| {
            roles.update(cx, |roles, cx| roles.load(cx));
            cx.observe(roles, |_, _, cx| cx.notify())
        });
        let mut this = Self {
            user,
            beside,
            placement,
            presence: None,
            profile: Loadable::Loading,
            banner: None,
            _roles_loaded: roles_loaded,
            roles,
            focus,
            scroll: ScrollHandle::new(),
            progress: if cx.reduce_motion() { 1. } else { 0. },
            velocity: 0.,
            last_frame: (!cx.reduce_motion()).then(Instant::now),
            dismissed_on_trigger: false,
            _load: None,
        };
        this._load = prefetch::deliver(&mut this, profile, cx, move |this, result, cx| {
            if let Ok(profile) = &result {
                this.banner = media
                    .profile_banner(profile, guild.as_ref())
                    .map(crate::components::avatar_source);
            }
            this.profile = result.into();
            cx.notify();
        });
        this
    }

    pub(super) fn presence(mut self, presence: Option<Presence>) -> Self {
        self.presence = presence;
        self
    }

    pub(super) fn dismissed_on_trigger(&self) -> bool {
        self.dismissed_on_trigger
    }

    fn advance_pop(&mut self, window: &mut Window, cx: &App) -> f32 {
        let Some(last) = self.last_frame else {
            return self.progress;
        };
        if cx.reduce_motion() {
            self.progress = 1.;
            self.velocity = 0.;
            self.last_frame = None;
            return 1.;
        }
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(last)
            .as_secs_f32()
            .min(1. / 30.);
        self.last_frame = Some(now);
        if dt > 0. {
            let acc = (1. - self.progress) * POP_STIFFNESS - self.velocity * POP_DAMPING;
            self.velocity += acc * dt;
            self.progress += self.velocity * dt;
        }
        if (1. - self.progress).abs() < 0.002 && self.velocity.abs() < 0.02 {
            self.progress = 1.;
            self.velocity = 0.;
            self.last_frame = None;
        } else {
            window.request_animation_frame();
        }
        self.progress
    }

    fn render_header(&self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let card_r = t.radius(Radius::Card);
        let cutout = Hsla { a: 1., ..t.raised };
        let color = match &self.profile {
            Loadable::Loaded(profile) => profile.color(),
            Loadable::Loading | Loadable::Failed(_) => None,
        };
        let avatar = UserAvatar::new(self.user.name.clone(), self.user.avatar.clone())
            .playing(true)
            .size(px(AVATAR));
        div()
            .relative()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .child(
                div()
                    .h(px(BANNER_HEIGHT))
                    .relative()
                    .rounded_t(card_r)
                    .overflow_hidden()
                    .bg(color.map_or(t.well, |color| rgb(color).into()))
                    .when_some(self.banner.clone(), |header, banner| {
                        let picture = |source: ImageSource| {
                            img(source)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded_t(card_r)
                                .object_fit(ObjectFit::Cover)
                        };
                        // The animation plays over the still, which shows
                        // through while it loads.
                        header.child(picture(banner.still.into())).children(
                            banner
                                .animated
                                .and_then(|url| {
                                    lemon_components::animated_image::frame(
                                        "banner".into(),
                                        &url,
                                        window,
                                        cx,
                                    )?
                                    .ok()
                                })
                                .map(|frame| picture(frame.into()).id("banner")),
                        )
                    }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(AVATAR_TOP))
                    .left(px(AVATAR_LEFT))
                    .p(px(AVATAR_RING))
                    .rounded(corner(px(AVATAR + 2. * AVATAR_RING), cx))
                    .bg(cutout)
                    .child(avatar)
                    .children(self.presence.map(|presence| {
                        presence_dot(presence, px(PRESENCE_DOT), cutout, cx)
                            .bottom(px(AVATAR_RING))
                            .right(px(AVATAR_RING))
                    })),
            )
    }

    fn render_names(&self, cx: &App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, muted, faint) = (t.ink, t.ink_muted, t.ink_faint);
        let profile = match &self.profile {
            Loadable::Loaded(profile) => Some(&**profile),
            Loadable::Loading | Loadable::Failed(_) => None,
        };
        let name = match profile {
            Some(profile) => profile.display_name().to_owned().into(),
            None => self.user.name.clone(),
        };
        v_flex()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(18.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(EmojiText::new(name)),
            )
            .children(profile.map(|profile| {
                div()
                    .text_size(px(13.))
                    .text_color(muted)
                    .child(profile.user.username.clone())
            }))
            .children(profile.and_then(Profile::pronouns).map(|pronouns| {
                div()
                    .text_size(px(12.5))
                    .text_color(faint)
                    .child(pronouns.to_owned())
            }))
    }

    fn render_details(&self, cx: &App) -> AnyElement {
        let t = Tokens::get(cx);
        match &self.profile {
            Loadable::Loading => v_flex()
                .gap(px(8.))
                .child(
                    Skeleton::new()
                        .w_24()
                        .h(px(14.))
                        .rounded(t.radius(Radius::Control)),
                )
                .child(
                    Skeleton::new()
                        .h(px(14.))
                        .rounded(t.radius(Radius::Control)),
                )
                .into_any_element(),
            Loadable::Failed(error) => div()
                .text_size(px(13.))
                .text_color(t.danger)
                .child(format!("Couldn't load their profile. {error}"))
                .into_any_element(),
            Loadable::Loaded(profile) => {
                let bio = profile.bio().map(|bio| {
                    div()
                        .text_size(px(13.5))
                        .line_height(relative(1.45))
                        .text_color(t.ink.opacity(0.9))
                        .child(EmojiText::rich("bio", inline(bio)))
                });
                v_flex()
                    .gap(px(12.))
                    .child(div().h(px(1.)).bg(t.hairline))
                    .children(bio)
                    .child(self.render_dates(profile, cx))
                    .children(
                        profile
                            .member
                            .as_ref()
                            .and_then(|member| self.render_roles(member, cx)),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_dates(&self, profile: &Profile, cx: &App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let joined = profile.member.as_ref().map(|member| member.joined_at);
        let dates = [
            ("Member since", joined),
            ("Account created", self.user.id.created_at()),
        ];
        h_flex()
            .gap(px(20.))
            .children(dates.into_iter().filter_map(|(title, date)| {
                let date = date?;
                Some(
                    section(title, cx).child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.ink)
                            .child(date_label(date)),
                    ),
                )
            }))
    }

    fn render_roles(&self, member: &ProfileMember, cx: &App) -> Option<AnyElement> {
        let t = Tokens::get(cx);
        let (well, ink, muted, edge, pill_r) =
            (t.well, t.ink, t.ink_muted, t.edge(), t.radius(Radius::Chip));
        let roles = self.roles.as_ref()?.read(cx).roles();
        let mut roles: Vec<&GuildRole> = member
            .roles
            .iter()
            .filter_map(|&id| roles.get(id))
            .collect();
        if roles.is_empty() {
            return None;
        }
        roles.sort_by_key(|role| Reverse(role.position));
        let pills = roles.into_iter().map(move |role| {
            let color = match role.color {
                0 => muted,
                color => rgb(color).into(),
            };
            h_flex()
                .max_w_full()
                .items_center()
                .gap(px(6.))
                .px(px(7.))
                .py(px(3.))
                .rounded(pill_r)
                .bg(well)
                .shadow(vec![edge.clone()])
                .text_size(px(12.))
                .text_color(ink)
                .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(EmojiText::new(role.name.clone())),
                )
        });
        Some(
            section("Roles", cx)
                .child(h_flex().flex_wrap().gap(px(5.)).children(pills))
                .into_any_element(),
        )
    }
}

impl Render for ProfileCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.advance_pop(window, cx);
        let t = Tokens::get(cx);
        let viewport = window.viewport_size();
        let height = px(MAX_HEIGHT).min(viewport.height - GAP * 2.);
        let (dx, dy) = match self.placement {
            Placement::Top => (0., (1. - p) * 14.),
            _ => {
                let opens_right = self.beside.right() + GAP + px(WIDTH) + GAP <= viewport.width;
                (
                    (1. - p) * if opens_right { -16. } else { 16. },
                    (1. - p) * 6.,
                )
            }
        };
        let card = raised(cx)
            .id("profile-card")
            .relative()
            .left(px(dx))
            .top(px(dy))
            .flex()
            .flex_col()
            .opacity(p.clamp(0., 1.))
            .track_focus(&self.focus)
            .on_key_down(close_on_escape(cx))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.dismissed_on_trigger = this.beside.contains(&event.position);
                cx.emit(OverlayCloseRequested);
            }))
            .occlude()
            .overflow_hidden()
            .w(px(WIDTH))
            .max_h(height)
            .text_color(t.ink)
            .child(self.render_header(window, cx))
            .when_some(
                MainView::message_action(&self.user.id, cx),
                |card, message| {
                    card.child(
                        icon_button("profile-message", IconName::MessageCircle, cx)
                            .absolute()
                            .top(px(BANNER_HEIGHT + 8.))
                            .right(px(12.))
                            .tip("Message")
                            .on_click(message),
                    )
                },
            )
            .child(SmoothScroll::new(
                "profile-details-smooth",
                &self.scroll,
                v_flex()
                    .id("profile-details")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(16.))
                    .pb(px(16.))
                    .gap(px(12.))
                    .child(self.render_names(cx))
                    .child(self.render_details(cx)),
            ));
        Positioner::side(self.beside)
            .placement(self.placement)
            .align(Align::Start)
            .offset(GAP)
            .margin(GAP)
            .child(card)
    }
}

fn section(title: &'static str, cx: &App) -> Div {
    v_flex().gap(px(4.)).child(
        div()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(Tokens::get(cx).ink_faint)
            .child(title),
    )
}

pub(super) fn date_label(date: Timestamp) -> SharedString {
    date.to_zoned_datetime(TimeZone::system())
        .strftime("%b %-d, %Y")
        .to_string()
        .into()
}
