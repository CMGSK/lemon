use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::user_avatar::UserAvatar;
use crate::components::voice_members::VoiceMember;
use crate::voice::SpeakingState;

const AVATAR: f32 = 24.;
/// Fluxer's speaking outline, `min(0.1875rem, 10cqi)` around the avatar.
const OUTLINE: f32 = 2.4;

/// Someone in a voice channel, under the channel's row.
#[derive(IntoElement)]
pub struct VoiceMemberRow {
    id: ElementId,
    author: Author,
    on_profile: ProfileHandler,
    user_menu: UserMenu,
    muted: bool,
    deafened: bool,
    speaking: bool,
    /// This session's own connection.
    current: bool,
    show_watch_stream: bool,
}

impl VoiceMemberRow {
    pub fn new(
        id: impl Into<ElementId>,
        author: Author,
        on_profile: ProfileHandler,
        user_menu: UserMenu,
    ) -> Self {
        Self {
            id: id.into(),
            author,
            on_profile,
            user_menu,
            muted: false,
            deafened: false,
            speaking: false,
            current: false,
            show_watch_stream: false,
        }
    }

    pub fn muted(mut self, muted: bool, deafened: bool) -> Self {
        self.muted = muted;
        self.deafened = deafened;
        self
    }

    pub fn speaking(mut self, speaking: bool) -> Self {
        self.speaking = speaking;
        self
    }

    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn show_watch_stream(mut self, show: bool) -> Self {
        self.show_watch_stream = show;
        self
    }
}

impl RenderOnce for VoiceMemberRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, foreground, muted) = (
            theme.sidebar_accent.opacity(0.5),
            theme.foreground,
            theme.muted_foreground,
        );
        let avatar =
            UserAvatar::new(self.author.name.clone(), self.author.avatar.clone()).size(px(AVATAR));
        let row = opens_profile(div().id(self.id), self.author.clone(), self.on_profile)
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded_md()
            .text_color(muted)
            .map(|row| {
                if self.speaking || self.current {
                    row.bg(hover).text_color(foreground)
                } else {
                    row.hover(|row| row.bg(hover).text_color(foreground))
                }
            })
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
                                .size(px(AVATAR + 2. * OUTLINE))
                                .rounded_full()
                                .border(px(OUTLINE))
                                .border_color(theme.success),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .line_height(px(20.))
                    .font_medium()
                    .child(EmojiText::new(self.author.name.clone())),
            )
            .when(self.muted || self.deafened, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .text_color(muted)
                        .when(self.muted, |icons| {
                            icons.child(Icon::new(IconName::MicOff).size_4())
                        })
                        .when(self.deafened, |icons| {
                            icons.child(Icon::new(IconName::HeadphoneOff).size_4())
                        }),
                )
            });
        self.user_menu
            .attach_with_stream(row, &self.author, self.show_watch_stream)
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
    user_menu: UserMenu,
    current: bool,
    show_watch_stream: bool,
    speaking: bool,
    _speaking: Subscription,
}

impl LiveVoiceMemberRow {
    pub(super) fn new(
        member: VoiceMember,
        on_profile: ProfileHandler,
        user_menu: UserMenu,
        current: bool,
        show_watch_stream: bool,
        speaking_state: &Entity<SpeakingState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = speaking_state
            .read(cx)
            .contains(member.connection_id.as_ref());
        let subscription = cx.observe(speaking_state, |this, state, cx| {
            let now = state.read(cx).contains(this.member.connection_id.as_ref());
            if now != this.speaking {
                this.speaking = now;
                cx.notify();
            }
        });
        Self {
            member,
            on_profile,
            user_menu,
            current,
            show_watch_stream,
            speaking: initial,
            _speaking: subscription,
        }
    }

    pub(super) fn sync(
        &mut self,
        member: VoiceMember,
        current: bool,
        show_watch_stream: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.member.muted != member.muted
            || self.member.deafened != member.deafened
            || self.member.author.name != member.author.name
            || self.current != current
            || self.show_watch_stream != show_watch_stream;
        self.member = member;
        self.current = current;
        self.show_watch_stream = show_watch_stream;
        if changed {
            cx.notify();
        }
    }
}

impl Render for LiveVoiceMemberRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        VoiceMemberRow::new(
            self.member.connection_id.clone(),
            self.member.author.clone(),
            self.on_profile.clone(),
            self.user_menu.clone(),
        )
        .muted(self.member.muted, self.member.deafened)
        .speaking(self.speaking)
        .current(self.current)
        .show_watch_stream(self.show_watch_stream)
    }
}
