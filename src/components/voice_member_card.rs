use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use std::sync::Arc;

use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::user_avatar::{UserAvatar, corner};
use crate::components::voice_members::VoiceMember;
use crate::design::tokens::Tokens;

/// Width over height.
pub const ASPECT_RATIO: f32 = 16. / 9.;
const AVATAR: f32 = 80.;
const OUTLINE: f32 = 3.;
/// Darkens a live preview under the button and the name.
const SCRIM: f32 = 0.35;
/// Darkens our frozen share under the message that it is paused.
const PAUSED_SCRIM: f32 = 0.6;
const PAUSE_ICON: f32 = 40.;

enum Stream {
    Theirs(ClickHandler),
    /// Paused while the window is in the background.
    Ours {
        paused: bool,
    },
}

/// Someone in the call, as a tile in the call view.
#[derive(IntoElement)]
pub struct VoiceMemberCard {
    member: VoiceMember,
    speaking: bool,
    show_watch_stream: bool,
    user_menu: UserMenu,
    /// Set while they share their screen.
    stream: Option<Stream>,
    /// Their stream's latest still, drawn behind the button.
    preview: Option<Arc<RenderImage>>,
}

impl VoiceMemberCard {
    pub fn new(
        member: VoiceMember,
        speaking: bool,
        show_watch_stream: bool,
        user_menu: UserMenu,
    ) -> Self {
        Self {
            member,
            speaking,
            show_watch_stream,
            user_menu,
            stream: None,
            preview: None,
        }
    }

    /// Shows them as live, with a button that watches their stream.
    pub fn on_watch(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.stream = Some(Stream::Theirs(Box::new(handler)));
        self
    }

    /// Shows us as live, our share moving as the preview unless `paused`.
    pub fn own_stream(mut self, paused: bool) -> Self {
        self.stream = Some(Stream::Ours { paused });
        self
    }

    /// Shown only while they are live.
    pub fn preview(mut self, preview: Option<Arc<RenderImage>>) -> Self {
        self.preview = preview;
        self
    }
}

impl RenderOnce for VoiceMemberCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let card_r = t.card_radius();
        let VoiceMember {
            connection_id,
            author,
            muted,
            deafened,
            streaming: _,
        } = self.member;
        let status_icon = |icon: IconName| Icon::new(icon).size_3p5().text_color(t.danger);
        let label = div()
            .absolute()
            .bottom_2()
            .left_2()
            .max_w(relative(0.9))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .rounded(t.control_radius())
            .bg(t.raised.opacity(0.84))
            .text_color(t.ink)
            .shadow(vec![t.edge()])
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
            .rounded(card_r)
            .bg(t.well)
            .shadow(vec![t.edge()]);
        let card = match self.stream {
            // Fluxer shows the button where the avatar was.
            Some(stream) => {
                // Over a preview the text is white, else it follows the theme.
                let ink = if self.preview.is_some() {
                    white()
                } else {
                    t.ink
                };
                card.when_some(self.preview, |card, preview| {
                    card.children(backdrop(preview, stream.scrim(), card_r))
                })
                .child(live_badge(cx))
                .child(stream.action(ink, cx))
            }
            None => card.child(avatar(&author, self.speaking, cx)),
        };
        self.user_menu
            .attach_with_stream(card.child(label), &author, self.show_watch_stream)
    }
}

impl Stream {
    /// How much to darken the preview behind this stream's overlay.
    fn scrim(&self) -> f32 {
        match self {
            Stream::Theirs(_) => SCRIM,
            Stream::Ours { paused: false } => 0.,
            Stream::Ours { paused: true } => PAUSED_SCRIM,
        }
    }

    /// What sits in the middle of the tile.
    fn action(self, ink: Hsla, cx: &App) -> AnyElement {
        match self {
            Stream::Theirs(on_watch) => {
                let t = Tokens::get(cx);
                h_flex()
                    .id("watch-stream")
                    .items_center()
                    .gap(px(6.))
                    .h(px(32.))
                    .px(px(12.))
                    .rounded(t.control_radius())
                    .bg(t.accent)
                    .text_color(t.accent_ink)
                    .shadow(t.float_shadow())
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .active(|s| s.opacity(0.8))
                    .on_click(on_watch)
                    .child(Icon::new(IconName::ScreenShare).size(px(15.)))
                    .child("Watch stream")
                    .into_any_element()
            }
            Stream::Ours { paused: false } => Empty.into_any_element(),
            Stream::Ours { paused: true } => paused_notice(ink).into_any_element(),
        }
    }
}

/// The preview filling the tile, darkened by `scrim`.
fn backdrop(preview: Arc<RenderImage>, scrim: f32, radius: Pixels) -> [AnyElement; 2] {
    [
        img(preview)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Cover)
            .rounded(radius)
            .into_any_element(),
        div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .bg(black().opacity(scrim))
            .into_any_element(),
    ]
}

fn live_badge(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .absolute()
        .top_2()
        .right_2()
        .flex()
        .items_center()
        .justify_center()
        .h(px(18.))
        .px(px(7.))
        .rounded(t.radius(999.))
        .bg(t.danger)
        .text_color(white())
        .text_size(px(10.5))
        .line_height(px(12.))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child("LIVE")
}

fn paused_notice(ink: Hsla) -> Div {
    v_flex()
        .relative()
        .items_center()
        .gap_1()
        .text_color(ink)
        .child(Icon::new(IconName::Pause).size(px(PAUSE_ICON)))
        .child(
            div()
                .mt_2()
                .text_lg()
                .font_bold()
                .child("Preview paused to save resources"),
        )
        .child(
            div()
                .text_sm()
                .text_color(ink.opacity(0.8))
                .child("Your stream is still live"),
        )
}

/// Their avatar, ringed while they speak.
fn avatar(author: &Author, speaking: bool, cx: &App) -> Div {
    div()
        .relative()
        .size(px(AVATAR))
        .child(
            UserAvatar::new(author.name.clone(), author.avatar.clone())
                .playing(speaking)
                .size(px(AVATAR)),
        )
        .when(speaking, |avatar| {
            avatar.child(
                div()
                    .absolute()
                    .top(px(-OUTLINE))
                    .left(px(-OUTLINE))
                    .size(px(AVATAR + 2. * OUTLINE))
                    .rounded(corner(px(AVATAR + 2. * OUTLINE), cx))
                    .border(px(OUTLINE))
                    .border_color(Tokens::get(cx).online),
            )
        })
}
