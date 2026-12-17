use std::cmp::Reverse;
use std::sync::Arc;

use gpui_kit::base::{Align, Placement, Positioner};
use gpui_kit::component::{h_flex, skeleton::Skeleton, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::api::{GuildId, GuildRole, Media, Profile, ProfileMember};
use crate::components::chat::Author;
use crate::components::emoji_text::EmojiText;
use crate::components::loadable::Loadable;
use crate::components::modal_overlay::{OverlayCloseRequested, close_on_escape, dismiss_listener};
use crate::components::presence::Presence;
use crate::components::presence_avatar::presence_dot;
use crate::components::profile_trigger::ProfileRequested;
use crate::components::smooth_scroll::SmoothScroll;
use crate::components::user_avatar::{AvatarSource, UserAvatar, corner};
use crate::design::surface::raised;
use crate::design::tokens::Tokens;
use crate::guild_roles::GuildRoles;
use crate::markup::inline;
use crate::prefetch;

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

/// Someone's profile, beside where they were clicked. Shows who they are at
/// once, and the rest when it loads.
pub(super) struct ProfileCard {
    user: Author,
    beside: Bounds<Pixels>,
    /// `None` when it isn't known.
    presence: Option<Presence>,
    profile: Loadable<Arc<Profile>>,
    banner: Option<AvatarSource>,
    roles: Entity<GuildRoles>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _load: Option<Task<()>>,
    _roles_loaded: Subscription,
}

impl EventEmitter<OverlayCloseRequested> for ProfileCard {}

impl ProfileCard {
    pub(super) fn new(
        request: ProfileRequested,
        profile: prefetch::Pending<Arc<Profile>>,
        media: Media,
        guild: GuildId,
        roles: Entity<GuildRoles>,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let ProfileRequested { user, beside, .. } = request;
        roles.update(cx, |roles, cx| roles.load(cx));
        let mut this = Self {
            user,
            beside,
            presence: None,
            profile: Loadable::Loading,
            banner: None,
            _roles_loaded: roles_loaded,
            roles,
            focus,
            scroll: ScrollHandle::new(),
            _load: None,
        };
        this._load = prefetch::deliver(&mut this, profile, cx, move |this, result, cx| {
            if let Ok(profile) = &result {
                this.banner = media.profile_banner(profile, &guild).map(Into::into);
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

    fn render_header(&self, cx: &App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let card_r = t.card_radius();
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
                        let picture = |url: SharedString| {
                            img(url)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded_t(card_r)
                                .object_fit(ObjectFit::Cover)
                        };
                        // The animation plays over the still, which shows
                        // through while it loads.
                        header.child(picture(banner.still)).children(
                            banner
                                .animated
                                .map(|animated| picture(animated).id("banner")),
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
                        .rounded(t.control_radius()),
                )
                .child(Skeleton::new().h(px(14.)).rounded(t.control_radius()))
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
        let (well, ink, muted, edge, pill_r) = (t.well, t.ink, t.ink_muted, t.edge(), t.radius(6.));
        let roles = self.roles.read(cx).roles();
        let mut roles: Vec<&GuildRole> =
            member.roles.iter().filter_map(|id| roles.get(id)).collect();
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
        let t = Tokens::get(cx);
        let height = px(MAX_HEIGHT).min(window.viewport_size().height - GAP * 2.);
        let card = raised(cx)
            .id("profile-card")
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(close_on_escape(cx))
            .on_mouse_down_out(dismiss_listener(cx))
            .occlude()
            .overflow_hidden()
            .w(px(WIDTH))
            .max_h(height)
            .text_color(t.ink)
            .child(self.render_header(cx))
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
            .placement(Placement::Right)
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

fn date_label(date: Timestamp) -> SharedString {
    date.to_zoned_datetime(TimeZone::system())
        .strftime("%b %-d, %Y")
        .to_string()
        .into()
}
