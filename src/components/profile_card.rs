use std::cmp::Reverse;

use gpui_kit::base::{Align, Placement, Positioner};
use gpui_kit::component::{
    ActiveTheme as _, StyledExt as _, ThemeStyled as _, h_flex, skeleton::Skeleton, v_flex,
};
use gpui_kit::*;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::api::{GuildId, GuildRole, Profile, ProfileMember, Session};
use crate::components::chat::Author;
use crate::components::emoji_text::EmojiText;
use crate::components::loadable::Loadable;
use crate::components::modal_overlay::{OverlayCloseRequested, close_on_escape, dismiss_listener};
use crate::components::presence::Presence;
use crate::components::presence_avatar::presence_dot;
use crate::components::profile_trigger::ProfileRequested;
use crate::components::user_avatar::UserAvatar;
use crate::guild_roles::GuildRoles;
use crate::markup::inline;
use crate::runtime::spawn_request;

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
    profile: Loadable<Profile>,
    banner: Option<SharedString>,
    roles: Option<Entity<GuildRoles>>,
    focus: FocusHandle,
    _load: Task<()>,
    _roles_loaded: Option<Subscription>,
}

impl EventEmitter<OverlayCloseRequested> for ProfileCard {}

impl ProfileCard {
    pub(super) fn new(
        request: ProfileRequested,
        session: Session,
        guild: Option<(GuildId, Entity<GuildRoles>)>,
        focus: FocusHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ProfileRequested { user, beside } = request;
        let (guild, roles) = guild.unzip();
        let roles_loaded = roles.as_ref().map(|roles| {
            roles.update(cx, |roles, cx| roles.load(cx));
            cx.observe(roles, |_, _, cx| cx.notify())
        });
        let media = session.media().clone();
        let load = spawn_request(
            window,
            cx,
            {
                let (guild, user) = (guild.clone(), user.id.clone());
                async move { session.profile(guild.as_ref(), &user).await }
            },
            move |this, result, _, cx| {
                if let Ok(profile) = &result {
                    this.banner = media
                        .profile_banner(profile, guild.as_ref())
                        .map(Into::into);
                }
                this.profile = result.into();
                cx.notify();
            },
        );
        Self {
            user,
            beside,
            presence: None,
            profile: Loadable::Loading,
            banner: None,
            _roles_loaded: roles_loaded,
            roles,
            focus,
            _load: load,
        }
    }

    pub(super) fn presence(mut self, presence: Option<Presence>) -> Self {
        self.presence = presence;
        self
    }

    fn render_header(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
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
                    .rounded_t(theme.radius)
                    .bg(color.map_or(theme.muted, |color| rgb(color).into()))
                    .children(self.banner.clone().map(|banner| {
                        img(banner)
                            .id("banner")
                            .size_full()
                            .rounded_t(theme.radius)
                            .object_fit(ObjectFit::Cover)
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top(px(AVATAR_TOP))
                    .left(px(AVATAR_LEFT))
                    .p(px(AVATAR_RING))
                    .rounded_full()
                    .bg(theme.popover)
                    .child(avatar)
                    .children(self.presence.map(|presence| {
                        presence_dot(presence, px(PRESENCE_DOT), theme.popover, cx)
                            .bottom(px(AVATAR_RING))
                            .right(px(AVATAR_RING))
                    })),
            )
    }

    fn render_names(&self, cx: &App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let profile = match &self.profile {
            Loadable::Loaded(profile) => Some(profile),
            Loadable::Loading | Loadable::Failed(_) => None,
        };
        let name = match profile {
            Some(profile) => profile.display_name().to_owned().into(),
            None => self.user.name.clone(),
        };
        let line = |text: &str| div().text_sm().text_color(muted).child(text.to_owned());
        v_flex()
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_xl()
                    .line_height(rems(1.5))
                    .font_medium()
                    .child(EmojiText::new(name)),
            )
            .children(profile.map(|profile| line(&profile.user.username)))
            .children(profile.and_then(Profile::pronouns).map(line))
    }

    fn render_details(&self, cx: &App) -> AnyElement {
        match &self.profile {
            Loadable::Loading => v_flex()
                .gap_2()
                .child(Skeleton::new().w_24().rounded_md())
                .child(Skeleton::new().rounded_md())
                .into_any_element(),
            Loadable::Failed(error) => div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(format!("Couldn't load their profile. {error}"))
                .into_any_element(),
            Loadable::Loaded(profile) => {
                let bio = profile
                    .bio()
                    .map(|bio| div().text_sm().child(EmojiText::rich("bio", inline(bio))));
                v_flex()
                    .gap_3()
                    .children(bio)
                    .child(self.render_dates(profile))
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

    fn render_dates(&self, profile: &Profile) -> impl IntoElement {
        let joined = profile.member.as_ref().map(|member| member.joined_at);
        let dates = [
            ("Member since", joined),
            ("Account created", self.user.id.created_at()),
        ];
        h_flex().gap_6().children(
            dates
                .into_iter()
                .filter_map(|(title, date)| Some(section(title).child(date_label(date?)))),
        )
    }

    fn render_roles(&self, member: &ProfileMember, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let roles = self.roles.as_ref()?.read(cx).roles();
        let mut roles: Vec<&GuildRole> =
            member.roles.iter().filter_map(|id| roles.get(id)).collect();
        if roles.is_empty() {
            return None;
        }
        roles.sort_by_key(|role| Reverse(role.position));
        let pills = roles.into_iter().map(|role| {
            let color = match role.color {
                0 => theme.muted_foreground,
                color => rgb(color).into(),
            };
            h_flex()
                .max_w_full()
                .gap_1()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .child(div().size_2p5().flex_none().rounded_full().bg(color))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(EmojiText::new(role.name.clone())),
                )
        });
        Some(
            section("Roles")
                .child(h_flex().flex_wrap().gap_1().children(pills))
                .into_any_element(),
        )
    }
}

impl Render for ProfileCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = px(MAX_HEIGHT).min(window.viewport_size().height - GAP * 2.);
        let card = v_flex()
            .id("profile-card")
            .track_focus(&self.focus)
            .on_key_down(close_on_escape(cx))
            .on_mouse_down_out(dismiss_listener(cx))
            .occlude()
            .w(px(WIDTH))
            .max_h(height)
            .popover_style(cx)
            .child(self.render_header(cx))
            .child(
                v_flex()
                    .id("profile-details")
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_4()
                    .gap_3()
                    .line_height(rems(1.25))
                    .child(self.render_names(cx))
                    .child(self.render_details(cx)),
            );
        Positioner::side(self.beside)
            .placement(Placement::Right)
            .align(Align::Start)
            .offset(GAP)
            .margin(GAP)
            .child(card)
    }
}

fn section(title: &'static str) -> Div {
    v_flex()
        .gap_1()
        .text_sm()
        .child(div().font_semibold().child(title))
}

fn date_label(date: Timestamp) -> SharedString {
    date.to_zoned_datetime(TimeZone::system())
        .strftime("%b %-d, %Y")
        .to_string()
        .into()
}
