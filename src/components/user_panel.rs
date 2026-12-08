use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::chat::Author;
use crate::components::mute_buttons::MuteButtons;
use crate::components::noise_suppression_button::NoiseSuppressionButton;
use crate::components::user_avatar::UserAvatar;
use crate::voice::VoiceCall;

#[derive(IntoElement)]
pub struct UserPanel {
    user: Author,
    call: Option<Entity<VoiceCall>>,
    on_settings: ClickHandler,
}

impl UserPanel {
    pub fn new(
        user: Author,
        call: Option<Entity<VoiceCall>>,
        on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            user,
            call,
            on_settings: Box::new(on_settings),
        }
    }
}

impl RenderOnce for UserPanel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .h(px(56.))
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().sidebar_border)
            .child(UserAvatar::new(self.user.name.clone(), self.user.avatar).size(px(32.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_semibold()
                    .child(self.user.name),
            )
            .children(self.call.is_some().then_some(NoiseSuppressionButton))
            .children(self.call.map(MuteButtons::new))
            .child(
                Button::new("open-settings")
                    .ghost()
                    .small()
                    .icon(IconName::Settings)
                    .tooltip("Settings")
                    .accessibility_label("Settings")
                    .on_click(self.on_settings),
            )
    }
}
