use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::emoji_text::EmojiText;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::user_avatar::UserAvatar;
use crate::components::voice_members::VoiceMember;

/// Width over height.
pub const ASPECT_RATIO: f32 = 16. / 9.;
const AVATAR: f32 = 80.;
const OUTLINE: f32 = 3.;

/// Someone in the call, as a tile in the call view.
#[derive(IntoElement)]
pub struct VoiceMemberCard {
    member: VoiceMember,
    speaking: bool,
    on_profile: ProfileHandler,
    /// Set while they share their screen.
    on_watch: Option<ClickHandler>,
}

impl VoiceMemberCard {
    pub fn new(member: VoiceMember, speaking: bool, on_profile: ProfileHandler) -> Self {
        Self {
            member,
            speaking,
            on_profile,
            on_watch: None,
        }
    }

    /// Shows them as live, with a button that watches their stream.
    pub fn on_watch(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_watch = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for VoiceMemberCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let VoiceMember {
            connection_id,
            author,
            muted,
            deafened,
        } = self.member;
        let status_icon = |icon: IconName| Icon::new(icon).size_3p5().text_color(theme.danger);
        let opens_profile =
            |id| opens_profile(div().id(id), author.clone(), self.on_profile.clone());
        let label = opens_profile("name")
            .absolute()
            .bottom_2()
            .left_2()
            .max_w(relative(0.9))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(theme.background.opacity(0.6))
            .text_xs()
            .font_medium()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(EmojiText::new(author.name.clone())),
            )
            .when(muted, |label| label.child(status_icon(IconName::MicOff)))
            .when(deafened, |label| {
                label.child(status_icon(IconName::HeadphoneOff))
            });
        let card = div()
            .id(ElementId::from(connection_id))
            .relative()
            .w_full()
            .aspect_ratio(ASPECT_RATIO)
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(theme.secondary);
        let card = match self.on_watch {
            // Fluxer shows the button where the avatar was.
            Some(on_watch) => card
                .child(
                    div()
                        .absolute()
                        .top_2()
                        .right_2()
                        .px_1p5()
                        .rounded_sm()
                        .bg(theme.danger)
                        .text_color(theme.danger_foreground)
                        .text_xs()
                        .font_bold()
                        .whitespace_nowrap()
                        .child("LIVE"),
                )
                .child(
                    Button::new("watch-stream")
                        .primary()
                        .small()
                        .icon(IconName::ScreenShare)
                        .label("Watch stream")
                        .on_click(on_watch),
                ),
            None => card.child(
                opens_profile("avatar")
                    .relative()
                    .size(px(AVATAR))
                    .child(
                        UserAvatar::new(author.name.clone(), author.avatar.clone())
                            .size(px(AVATAR)),
                    )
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
            ),
        };
        card.child(label)
    }
}
