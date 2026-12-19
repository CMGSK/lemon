use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::context_menu::{CurrentUser, UserMenu};
use crate::components::emoji_text::EmojiText;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::user_avatar::{UserAvatar, corner};
use crate::components::voice_members::VoiceMember;
use crate::design::tokens::{Radius, Tokens};
use crate::settings::AppSettings;
use crate::voice::SpeakingState;

const AVATAR: f32 = 20.;
const OUTLINE: f32 = 2.;
/// Lines the avatar up with the channel name above it: the channel row's
/// own padding, icon and gap.
const INDENT: f32 = 36.;
/// A voice member row's height, under the same gap as a channel row.
pub const ROW_HEIGHT: f32 = 28.;

/// Someone in a voice channel, listed under its channel. No fill of its own:
/// the name brightens and the face rings green while they talk, and a `LIVE`
/// pill marks when they are streaming.
#[derive(IntoElement)]
pub(super) struct VoiceMemberRow {
    id: ElementId,
    author: Author,
    on_profile: ProfileHandler,
    user_menu: UserMenu,
    muted: bool,
    deafened: bool,
    speaking: bool,
    streaming: bool,
    show_watch_stream: bool,
}

impl VoiceMemberRow {
    pub(super) fn from_member(member: VoiceMember, on_profile: ProfileHandler) -> Self {
        Self {
            id: member.connection_id.into(),
            author: member.author,
            on_profile,
            muted: member.muted,
            deafened: member.deafened,
            speaking: false,
            streaming: member.streaming,
            show_watch_stream: false,
        }
    }
}

impl RenderOnce for VoiceMemberRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, ink, faint, online, danger) = (t.hover, t.ink, t.ink_faint, t.online, t.danger);
        let ring = px(AVATAR + 2. * OUTLINE);
        let avatar = UserAvatar::new(self.author.name.clone(), self.author.avatar.clone())
            .playing(self.speaking)
            .size(px(AVATAR));
        let locally_muted = !CurrentUser::is_me(&self.author.id, cx)
            && AppSettings::try_get(cx)
                .is_some_and(|s| s.audio.user_audio(self.author.id.as_str()).muted);
        let row = opens_profile(div().id(self.id), self.author.clone(), self.on_profile)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(ROW_HEIGHT))
            .pl(px(INDENT))
            .pr(px(8.))
            .rounded(t.radius(Radius::Control))
            .text_color(if self.speaking { ink } else { t.ink_muted })
            .hover(move |row| row.bg(hover).text_color(ink))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(px(AVATAR))
                    .child(avatar)
                    .when(self.speaking, |avatar| {
                        avatar.child(
                            div()
                                .absolute()
                                .top(px(-OUTLINE))
                                .left(px(-OUTLINE))
                                .size(ring)
                                .rounded(corner(ring, cx))
                                .border(px(OUTLINE))
                                .border_color(online),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(EmojiText::new(self.author.name.clone())),
            )
            .when(locally_muted || self.muted || self.deafened, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .text_color(faint)
                        .when(locally_muted, |icons| {
                            icons.child(
                                Icon::new(IconName::VolumeX)
                                    .size(px(14.))
                                    .text_color(danger),
                            )
                        })
                        .when(self.muted, |icons| {
                            icons.child(Icon::new(IconName::MicOff).size(px(14.)))
                        })
                        .when(self.deafened, |icons| {
                            icons.child(Icon::new(IconName::HeadphoneOff).size(px(14.)))
                        }),
                )
            })
            .when(self.streaming, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(16.))
                        .px(px(6.))
                        .rounded_full()
                        .bg(danger)
                        .text_color(white())
                        .text_size(px(10.))
                        .line_height(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .child("LIVE"),
                )
            });
        UserMenu::attach_voice(row, &self.author, self.show_watch_stream)
    }
}

/// Isolated leaf view for a member in our joined voice channel.
///
/// Observes `Entity<SpeakingState>` directly and calls `cx.notify()` ONLY when
/// this member's own speaking boolean flips, so 5–20 Hz speaking activity never
/// re-renders `ChannelList` or any silent sibling rows.
pub(super) struct LiveVoiceMemberRow {
    member: VoiceMember,
    on_profile: ProfileHandler,
    streaming: bool,
    show_watch_stream: bool,
    speaking: bool,
    _subscriptions: [Subscription; 2],
}

impl LiveVoiceMemberRow {
    pub(super) fn new(
        member: VoiceMember,
        on_profile: ProfileHandler,
        streaming: bool,
        show_watch_stream: bool,
        speaking_state: &Entity<SpeakingState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = speaking_state
            .read(cx)
            .contains(member.connection_id.as_ref());
        let subscriptions = [
            cx.observe(speaking_state, |this, state, cx| {
                let now = state.read(cx).contains(this.member.connection_id.as_ref());
                if now != this.speaking {
                    this.speaking = now;
                    cx.notify();
                }
            }),
            cx.observe_global::<AppSettings>(|_, cx| cx.notify()),
        ];
        Self {
            member,
            on_profile,
            streaming,
            show_watch_stream,
            speaking: initial,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn sync(
        &mut self,
        member: VoiceMember,
        streaming: bool,
        show_watch_stream: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.member.muted != member.muted
            || self.member.deafened != member.deafened
            || self.member.author.name != member.author.name
            || self.member.author.avatar != member.author.avatar
            || self.streaming != streaming
            || self.show_watch_stream != show_watch_stream;
        self.member = member;
        self.streaming = streaming;
        self.show_watch_stream = show_watch_stream;
        if changed {
            cx.notify();
        }
    }
}

impl Render for LiveVoiceMemberRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        VoiceMemberRow {
            id: self.member.connection_id.clone().into(),
            author: self.member.author.clone(),
            on_profile: self.on_profile.clone(),
            muted: self.member.muted,
            deafened: self.member.deafened,
            speaking: self.speaking,
            streaming: self.streaming,
            show_watch_stream: self.show_watch_stream,
        }
    }
}
