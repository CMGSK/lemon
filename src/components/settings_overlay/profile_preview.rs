//! How your profile card looks to others: your profile as the open server
//! sees it, drawn the way everyone else's card draws it.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, skeleton::Skeleton, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;

use crate::components::chat::Author;
use crate::components::loadable::Loadable;
use crate::components::presence_avatar::presence_dot;
use crate::components::profile_card::date_label;
use crate::prefetch;
use fluxer_client::Media;
use fluxer_model::{GuildId, Profile};
use lemon_components::emoji_text::EmojiText;
use lemon_components::markup::inline;
use lemon_components::user_avatar::{AvatarSource, UserAvatar, corner};
use lemon_state::Presence;
use lemon_theme::tokens::{Radius, Tokens};

pub(super) const WIDTH: Pixels = px(300.);
const BANNER_HEIGHT: f32 = 108.;
const AVATAR: f32 = 84.;
const AVATAR_RING: f32 = 6.;
const AVATAR_LEFT: f32 = 14.;
const AVATAR_TOP: f32 = BANNER_HEIGHT - AVATAR / 2. - AVATAR_RING;
const HEADER_HEIGHT: f32 = AVATAR_TOP + AVATAR + AVATAR_RING * 2.;
const PRESENCE_DOT: f32 = 22.;

/// Where your profile comes from: the server open behind settings.
pub(crate) struct ProfileSource {
    pub(crate) pending: prefetch::Pending<Arc<Profile>>,
    pub(crate) media: Media,
    pub(crate) guild: GuildId,
    /// `None` when the member list hasn't shown you yet.
    pub(crate) presence: Option<Presence>,
}

/// What the preview knows about you.
pub(super) struct OwnProfile {
    /// `None` with no server open, when only your name and avatar are known.
    profile: Option<Loadable<Arc<Profile>>>,
    banner: Option<AvatarSource>,
    presence: Presence,
}

impl OwnProfile {
    pub(super) fn new(source: Option<&ProfileSource>) -> Self {
        Self {
            profile: source.map(|_| Loadable::Loading),
            banner: None,
            presence: source
                .and_then(|source| source.presence)
                .unwrap_or(Presence::Online),
        }
    }

    /// Takes in the profile `pending` delivered.
    pub(super) fn land(
        &mut self,
        result: Result<Arc<Profile>, SharedString>,
        media: &Media,
        guild: &GuildId,
    ) {
        if let Ok(profile) = &result {
            self.banner = media
                .profile_banner(profile, Some(guild))
                .map(crate::components::avatar_source);
        }
        self.profile = Some(result.into());
    }

    fn loaded(&self) -> Option<&Profile> {
        match &self.profile {
            Some(Loadable::Loaded(profile)) => Some(profile),
            _ => None,
        }
    }
}

pub(super) fn preview(user: &Author, own: &OwnProfile, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    v_flex()
        .w(WIDTH)
        .flex_none()
        .overflow_hidden()
        .rounded(t.radius(Radius::Card))
        .bg(t.raised)
        .shadow(t.float_shadow())
        .child(header(user, own, cx))
        .child(body(user, own, cx))
        .into_any_element()
}

/// Your banner, or your color, with the avatar cut out of its lower edge.
fn header(user: &Author, own: &OwnProfile, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let card_r = t.radius(Radius::Card);
    let cutout = Hsla { a: 1., ..t.raised };
    let base: Hsla = own
        .loaded()
        .and_then(Profile::color)
        .map_or(t.accent, |color| rgb(color).into());
    let deep = Hsla {
        h: (base.h + 0.06).fract(),
        l: (base.l * 0.62).clamp(0.1, 0.5),
        ..base
    };
    let banner = div()
        .relative()
        .h(px(BANNER_HEIGHT))
        .rounded_t(card_r)
        .overflow_hidden()
        .bg(linear_gradient(
            135.,
            linear_color_stop(base, 0.),
            linear_color_stop(deep, 1.),
        ))
        .map(|banner| match own.banner.clone() {
            Some(source) => {
                let picture = |url: SharedString| {
                    img(url)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                };
                // The animation plays over the still, which shows through
                // while it loads.
                banner.child(picture(source.still)).children(
                    source
                        .animated
                        .map(|animated| picture(animated).id("own-banner")),
                )
            }
            // Soft light pooling in a corner, so a plain color reads as a
            // surface rather than a flat swatch.
            None => banner
                .child(
                    div()
                        .absolute()
                        .top(px(-60.))
                        .right(px(-40.))
                        .size(px(180.))
                        .rounded_full()
                        .bg(white().opacity(0.14)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(-70.))
                        .left(px(90.))
                        .size(px(140.))
                        .rounded_full()
                        .bg(black().opacity(0.10)),
                ),
        });
    let avatar = div()
        .absolute()
        .top(px(AVATAR_TOP))
        .left(px(AVATAR_LEFT))
        .p(px(AVATAR_RING))
        .rounded(corner(px(AVATAR + 2. * AVATAR_RING), cx))
        .bg(cutout)
        .child(
            UserAvatar::new(user.name.clone(), user.avatar.clone())
                .playing(true)
                .size(px(AVATAR)),
        )
        .child(
            presence_dot(own.presence, px(PRESENCE_DOT), cutout, cx)
                .bottom(px(AVATAR_RING))
                .right(px(AVATAR_RING)),
        );
    div()
        .relative()
        .flex_none()
        .h(px(HEADER_HEIGHT))
        .child(banner)
        .child(avatar)
}

fn body(user: &Author, own: &OwnProfile, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let profile = own.loaded();
    let name: SharedString = profile.map_or(user.name.clone(), |profile| {
        profile.display_name().to_owned().into()
    });
    let mut subtitle = Vec::new();
    if let Some(profile) = profile {
        subtitle.push(profile.user.username.clone());
        subtitle.extend(profile.pronouns().map(str::to_owned));
    }
    let names = v_flex()
        .gap(px(2.))
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(20.))
                .line_height(px(26.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child(EmojiText::new(name)),
        )
        .when(!subtitle.is_empty(), |names| {
            names.child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(t.ink_muted)
                    .child(subtitle.join(" · ")),
            )
        })
        .child(status(own.presence, cx));

    let details = match &own.profile {
        Some(Loadable::Loading) => v_flex()
            .gap(px(8.))
            .child(
                Skeleton::new()
                    .w_24()
                    .h(px(12.))
                    .rounded(t.radius(Radius::Chip)),
            )
            .child(Skeleton::new().h(px(12.)).rounded(t.radius(Radius::Chip)))
            .into_any_element(),
        Some(Loadable::Failed(error)) => div()
            .text_size(px(12.5))
            .text_color(t.danger)
            .child(format!("Couldn't load your profile. {error}"))
            .into_any_element(),
        Some(Loadable::Loaded(profile)) => {
            let bio = profile.bio().map(|bio| {
                div()
                    .text_size(px(13.5))
                    .line_height(relative(1.45))
                    .text_color(t.ink.opacity(0.9))
                    .child(EmojiText::rich("own-bio", inline(bio)))
            });
            let joined = profile.member.as_ref().map(|member| member.joined_at);
            v_flex()
                .gap(px(12.))
                .children(bio)
                .child(dates(joined, user.id.created_at(), cx))
                .into_any_element()
        }
        None => dates(None, user.id.created_at(), cx).into_any_element(),
    };

    v_flex()
        .px(px(16.))
        .pt(px(6.))
        .pb(px(16.))
        .gap(px(12.))
        .child(names)
        .child(div().h(px(1.)).bg(t.hairline))
        .child(details)
        .child(message_button(cx))
}

fn status(presence: Presence, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (color, label) = match presence {
        Presence::Online => (t.online, "Online"),
        Presence::Idle => (t.idle, "Idle"),
        Presence::Busy => (t.danger, "Do not disturb"),
        Presence::Offline => (t.ink_faint, "Offline"),
    };
    h_flex()
        .pt(px(2.))
        .gap(px(6.))
        .items_center()
        .text_size(px(12.5))
        .text_color(t.ink_muted)
        .child(div().size(px(7.)).rounded_full().bg(color))
        .child(label)
}

fn dates(joined: Option<Timestamp>, created: Option<Timestamp>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let dates = [("Member since", joined), ("Account created", created)];
    h_flex()
        .gap(px(20.))
        .children(dates.into_iter().filter_map(|(title, date)| {
            let date = date?;
            Some(
                v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ink_faint)
                            .child(title),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .text_size(px(13.))
                            .text_color(t.ink)
                            .child(
                                Icon::new(IconName::Calendar)
                                    .size(px(13.))
                                    .text_color(t.ink_muted),
                            )
                            .child(date_label(date)),
                    ),
            )
        }))
}

/// What others press to write to you. Drawn, not wired: this is a preview.
fn message_button(cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    h_flex()
        .h(px(34.))
        .w_full()
        .gap(px(8.))
        .items_center()
        .justify_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.accent)
        .shadow(vec![t.bevel()])
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.accent_ink)
        .child(Icon::new(IconName::MessageCircle).size(px(15.)))
        .child("Message")
}
