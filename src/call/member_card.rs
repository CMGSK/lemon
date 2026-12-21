use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, StyledExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use std::sync::Arc;

use gpui_kit::*;

use crate::call::members::{VoiceMember, locally_muted};
use crate::call::{SelfView, SpeakingState, StreamPreviews, VoiceCall};
use crate::chat::Author;
use crate::context_menu::UserMenu;
use crate::settings::AppSettings;
use crate::widgets::ClickHandler;
use lemon_components::avatar::avatar_tint;
use lemon_components::avatar::{UserAvatar, corner};
use lemon_components::text::EmojiText;
use lemon_components::window::WindowFocus;
use lemon_theme::tokens::{Radius, Tokens};
use lemon_theme::{controls::button, motion};
use lemon_voice::ParticipantIdentity;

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

/// What a live member tile is showing.
#[derive(Clone, PartialEq, Eq)]
pub enum CardStream {
    None,
    Theirs(ParticipantIdentity),
    Ours,
}

/// Isolated leaf view for a member tile in `VoiceView`.
///
/// Observes `SpeakingState`, `StreamPreviews`, `SelfView`, and `WindowFocus`
/// directly and calls `cx.notify()` ONLY when this tile's own speaking ring,
/// preview frame, or paused state changes — so 10 Hz speaking ticks and live
/// screen-share preview frames never re-render `VoiceView` or sibling tiles.
pub struct LiveVoiceMemberCard {
    member: VoiceMember,
    show_watch_stream: bool,
    stream: CardStream,
    speaking: bool,
    paused: bool,
    /// Whether you muted them for yourself, so other settings changes pass by.
    locally_muted: bool,
    preview: Option<Arc<RenderImage>>,
    call: Entity<VoiceCall>,
    self_view: Entity<SelfView>,
    _subscriptions: [Subscription; 5],
}

impl LiveVoiceMemberCard {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        member: VoiceMember,
        show_watch_stream: bool,
        stream: CardStream,
        call: Entity<VoiceCall>,
        speaking_state: &Entity<SpeakingState>,
        previews: &Entity<StreamPreviews>,
        self_view: &Entity<SelfView>,
        focus: &Entity<WindowFocus>,
        cx: &mut Context<Self>,
    ) -> Self {
        let speaking = speaking_state
            .read(cx)
            .contains(member.connection_id.as_ref());
        let paused = !focus.read(cx).is_focused();
        let preview = match &stream {
            CardStream::None => None,
            CardStream::Theirs(_) => previews.read(cx).preview(member.connection_id.as_ref()),
            CardStream::Ours => self_view.read(cx).image(),
        };
        let subscriptions = [
            cx.observe(speaking_state, |this, state, cx| {
                let now = state.read(cx).contains(this.member.connection_id.as_ref());
                if now != this.speaking {
                    this.speaking = now;
                    if this.stream == CardStream::None {
                        cx.notify();
                    }
                }
            }),
            cx.observe(previews, |this, previews, cx| {
                if !matches!(this.stream, CardStream::Theirs(_)) {
                    return;
                }
                let next = previews
                    .read(cx)
                    .preview(this.member.connection_id.as_ref());
                if !same_image(&this.preview, &next) {
                    this.preview = next;
                    cx.notify();
                }
            }),
            cx.observe(self_view, |this, self_view, cx| {
                if this.stream != CardStream::Ours {
                    return;
                }
                let next = self_view.read(cx).image();
                if !same_image(&this.preview, &next) {
                    this.preview = next;
                    cx.notify();
                }
            }),
            cx.observe(focus, |this, focus, cx| {
                let paused = !focus.read(cx).is_focused();
                if paused != this.paused {
                    this.paused = paused;
                    if this.stream == CardStream::Ours {
                        cx.notify();
                    }
                }
            }),
            cx.observe_global::<AppSettings>(|this, cx| {
                let now = locally_muted(this.member.author.id, cx);
                if now != this.locally_muted {
                    this.locally_muted = now;
                    cx.notify();
                }
            }),
        ];
        Self {
            locally_muted: locally_muted(member.author.id, cx),
            member,
            show_watch_stream,
            stream,
            speaking,
            paused,
            preview,
            call,
            self_view: self_view.clone(),
            _subscriptions: subscriptions,
        }
    }

    pub fn sync(
        &mut self,
        member: VoiceMember,
        show_watch_stream: bool,
        stream: CardStream,
        previews: &Entity<StreamPreviews>,
        cx: &mut Context<Self>,
    ) {
        let preview = match &stream {
            CardStream::None => None,
            CardStream::Theirs(_) => previews.read(cx).preview(member.connection_id.as_ref()),
            CardStream::Ours => self.self_view.read(cx).image(),
        };
        let changed = self.member.muted != member.muted
            || self.member.deafened != member.deafened
            || self.member.author.name != member.author.name
            || self.member.author.avatar != member.author.avatar
            || self.show_watch_stream != show_watch_stream
            || self.stream != stream
            || !same_image(&self.preview, &preview);
        self.member = member;
        self.show_watch_stream = show_watch_stream;
        self.stream = stream;
        self.preview = preview;
        if changed {
            cx.notify();
        }
    }
}

impl Render for LiveVoiceMemberCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = VoiceMemberCard::new(self.member.clone(), self.speaking, self.show_watch_stream);
        match &self.stream {
            CardStream::None => card,
            CardStream::Ours => {
                if !self.paused {
                    self.self_view.read(cx).want_next();
                }
                card.own_stream(self.paused).preview(self.preview.clone())
            }
            CardStream::Theirs(streamer) => {
                let call = self.call.clone();
                let streamer = streamer.clone();
                card.preview(self.preview.clone())
                    .on_watch(move |_, _, cx| {
                        let streamer = Some(streamer.clone());
                        call.update(cx, |call, cx| call.watch(streamer, cx));
                    })
            }
        }
    }
}

fn same_image(a: &Option<Arc<RenderImage>>, b: &Option<Arc<RenderImage>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Someone in the call, as a tile in the call view.
#[derive(IntoElement)]
pub struct VoiceMemberCard {
    member: VoiceMember,
    speaking: bool,
    show_watch_stream: bool,
    /// Set while they share their screen.
    stream: Option<Stream>,
    /// Their stream's latest still, drawn behind the button.
    preview: Option<Arc<RenderImage>>,
}

impl VoiceMemberCard {
    pub fn new(member: VoiceMember, speaking: bool, show_watch_stream: bool) -> Self {
        Self {
            member,
            speaking,
            show_watch_stream,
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = motion::presence(
            ElementId::from(self.member.connection_id.clone()),
            true,
            motion::STANDARD,
            window,
            cx,
        )
        .unwrap_or(1.);
        let ring = motion::fade(
            ElementId::from(self.member.connection_id.clone()),
            self.speaking,
            motion::QUICK,
            window,
            cx,
        );
        let tint = avatar_tint(
            &self.member.author.name,
            self.member.author.avatar.as_ref(),
            window,
            cx,
        );
        // The tile takes its avatar's colour, eased in once the picture loads.
        let tinted = motion::fade(
            ElementId::NamedChild(
                Arc::new(ElementId::from(self.member.connection_id.clone())),
                "tint".into(),
            ),
            tint.is_some(),
            motion::STANDARD,
            window,
            cx,
        );
        let t = Tokens::get(cx);
        let card_r = t.radius(Radius::Card);
        let fill = tint.map_or(t.well, |tint| motion::mix(t.well, tint, tinted));
        let VoiceMember {
            connection_id,
            author,
            muted,
            deafened,
            streaming: _,
        } = self.member;
        let locally_muted = locally_muted(author.id, cx);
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
            .rounded(t.radius(Radius::Control))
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
            .when(locally_muted, |label| {
                label.child(status_icon(IconName::VolumeX))
            })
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
            .bg(fill)
            .shadow(vec![t.edge()])
            .when(shown < 1., |card| card.opacity(shown));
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
            None => card.child(avatar(&author, self.speaking, ring, cx)),
        };
        UserMenu::attach_voice(card.child(label), &author, self.show_watch_stream)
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
                button::primary_with_icon("watch-stream", IconName::ScreenShare, "Watch stream", cx)
                    .h(px(32.))
                    .px(px(12.))
                    .text_size(px(13.))
                    .on_click(on_watch)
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
        .rounded_full()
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

/// Their avatar, ringed while they speak. `ring` fades the ring in and out.
fn avatar(author: &Author, speaking: bool, ring: f32, cx: &App) -> Div {
    div()
        .relative()
        .size(px(AVATAR))
        .child(
            UserAvatar::new(author.name.clone(), author.avatar.clone())
                .playing(speaking)
                .size(px(AVATAR)),
        )
        .when(ring > 0., |avatar| {
            avatar.child(
                div()
                    .absolute()
                    .top(px(-OUTLINE))
                    .left(px(-OUTLINE))
                    .size(px(AVATAR + 2. * OUTLINE))
                    .rounded(corner(px(AVATAR + 2. * OUTLINE), cx))
                    .border(px(OUTLINE))
                    .border_color(Tokens::get(cx).online.opacity(ring)),
            )
        })
}
