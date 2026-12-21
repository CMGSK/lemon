use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::members::{VoiceMembers, VoiceMembersChanged};
use fluxer_model::ChannelId;
use lemon_components::avatar::UserAvatar;
use lemon_components::button::Button;
use lemon_components::pane::{Aurora, PaneHeader};
use lemon_theme::tokens::{TextSize, Tokens};
use lemon_theme::window_chrome::drag_region;

const FACES: usize = 6;
const FACE: f32 = 40.;

#[derive(Clone)]
pub struct LobbyChannel {
    pub id: ChannelId,
    pub name: SharedString,
    pub bitrate: Option<i64>,
}

pub type JoinHandler = Rc<dyn Fn(&LobbyChannel, &mut Window, &mut App)>;

pub struct VoiceLobby {
    channel: LobbyChannel,
    voice: Entity<VoiceMembers>,
    on_join: JoinHandler,
    _members: Subscription,
}

impl VoiceLobby {
    pub fn new(
        channel: LobbyChannel,
        voice: Entity<VoiceMembers>,
        on_join: JoinHandler,
        cx: &mut Context<Self>,
    ) -> Self {
        let members = cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
            if event.affects_channel(&this.channel.id) {
                cx.notify();
            }
        });
        Self {
            channel,
            voice,
            on_join,
            _members: members,
        }
    }

    pub fn channel_id(&self) -> &ChannelId {
        &self.channel.id
    }

    pub fn channel_changed(&mut self, channel: LobbyChannel, cx: &mut Context<Self>) {
        self.channel = channel;
        cx.notify();
    }
}

impl Render for VoiceLobby {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let members = self.voice.read(cx).in_channel(&self.channel.id);
        let status: SharedString = match members.len() {
            0 => "No one is currently in voice".into(),
            1 => "1 person is in voice".into(),
            n => format!("{n} people are in voice").into(),
        };
        let faces = h_flex()
            .gap_2()
            .children(members.iter().take(FACES).map(|member| {
                UserAvatar::new(member.author.name.clone(), member.author.avatar.clone())
                    .size(px(FACE))
            }));
        let more = members.len().saturating_sub(FACES);
        let faces = faces.when(more > 0, |faces| {
            faces.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(FACE))
                    .rounded_full()
                    .bg(t.well)
                    .text_color(t.ink_muted)
                    .text_size(TextSize::Label)
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("+{more}")),
            )
        });
        let join = Button::new("join-voice", "Join Voice")
            .primary()
            .on_click(cx.listener(|this, _, window, cx| (this.on_join)(&this.channel, window, cx)));
        let body = drag_region(div().id("voice-lobby"))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .relative()
            .child(Aurora::new("voice-lobby-aurora"))
            .when(!members.is_empty(), |body| body.child(faces))
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(TextSize::Display)
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.ink)
                            .child(self.channel.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(TextSize::Label)
                            .text_color(t.ink_muted)
                            .child(status),
                    ),
            )
            .child(div().mt_2().child(join));
        v_flex()
            .size_full()
            .min_w_0()
            .child(PaneHeader::new(
                IconName::Volume2,
                self.channel.name.clone(),
            ))
            .child(body)
    }
}
