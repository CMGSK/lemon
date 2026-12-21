use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::BODY_TEXT;
use super::author_line::AuthorLine;
use super::clip_frame::ClipFrame;
use super::embed::EmbedView;
use super::embed_card::EmbedCard;
use super::hover_toolbar::{HoverToolbar, share_hover};
use super::image_preview::{ImagePreview, ImagePreviewHandler};
use super::picture_frame::PictureFrame;
use super::reaction_bar::ReactionBar;
use super::reactions::Reactions;
use super::row_motion::Pose;
use super::timeline::{Attachment, Author, Body, Delivery, Original, Quote, Reply, Row};
use crate::chat::markdown::Markdown;
use crate::chat::react_actions::ReactActions;
use crate::context_menu::{MessageActions, UserMenu, message_menu};
use crate::members::profile_trigger::{ProfileHandler, opens_profile};
use crate::widgets::{ClickHandler, HoverHandler};
use fluxer_client::Media;
use lemon_components::avatar::{self, UserAvatar};
use lemon_components::button::Button;
use lemon_components::feedback::Note;
use lemon_components::text::EmojiText;
use lemon_theme::motion;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

const AVATAR: f32 = 36.;
const PAD_X: f32 = 16.;
const GAP: f32 = 12.;
const REPLY_HEIGHT: f32 = 18.;
const REPLY_AVATAR: f32 = 16.;
const REPLY_SPACING: f32 = 4.;
const SPINE_WIDTH: f32 = 2.;
const SPINE_RADIUS: f32 = 10.;
const SPINE_GAP: f32 = 3.;

#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    order: u64,
    author: Author,
    author_color: Option<u32>,
    time: SharedString,
    body: Option<Body>,
    reply: Option<Reply>,
    actions: MessageActions,
    attachments: Arc<[Attachment]>,
    embeds: Arc<[EmbedView]>,
    reactions: Reactions,
    react: Option<ReactActions>,
    media: Option<Media>,
    emotes: Option<Entity<crate::emoji::server_emotes::GuildEmotes>>,
    status: Status,
    continues_group: bool,
    mentioned: bool,
    on_retry: Option<ClickHandler>,
    playing: bool,
    highlighted: bool,
    on_hover: Option<HoverHandler>,
    on_image_preview: Option<ImagePreviewHandler>,
    on_profile: Option<ProfileHandler>,
    on_jump: Option<ClickHandler>,
    targeted: bool,
    pose: Pose,
}

enum Status {
    Sent,
    Sending,
    Failed(SharedString),
}

impl MessageRow {
    pub fn new(row: &Row, continues_group: bool) -> Self {
        let entry = &row.item;
        let status = match &row.delivery {
            Delivery::Sent(_) => Status::Sent,
            Delivery::Sending(_) => Status::Sending,
            Delivery::Failed { error, .. } => Status::Failed(error.into()),
        };
        Self {
            id: entry.group.clone().into(),
            order: entry.order,
            author: entry.author.clone(),
            author_color: None,
            time: if continues_group {
                entry.clock.clone()
            } else {
                entry.header_stamp()
            },
            body: entry.body.clone(),
            reply: entry.reply.clone(),
            actions: MessageActions {
                text: entry.source_text.clone(),
                ..Default::default()
            },
            attachments: entry.attachments.clone(),
            embeds: entry.embeds.clone(),
            reactions: entry.reactions.clone(),
            react: None,
            media: None,
            emotes: None,
            status,
            continues_group,
            mentioned: false,
            on_retry: None,
            playing: false,
            highlighted: false,
            on_hover: None,
            on_image_preview: None,
            on_profile: None,
            on_jump: None,
            targeted: false,
            pose: Pose::SETTLED,
        }
    }

    pub(super) fn custom_emoji(
        mut self,
        media: Media,
        emotes: Option<Entity<crate::emoji::server_emotes::GuildEmotes>>,
    ) -> Self {
        self.media = Some(media);
        self.emotes = emotes;
        self
    }

    pub fn reacting(mut self, actions: ReactActions) -> Self {
        self.react = Some(actions);
        self
    }

    pub fn targeted(mut self, targeted: bool) -> Self {
        self.targeted = targeted;
        self
    }

    pub fn on_reply(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.actions.on_reply = Some(Rc::new(handler));
        self
    }

    pub fn on_delete(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.actions.on_delete = Some(Rc::new(handler));
        self
    }

    pub fn on_jump(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_jump = Some(Box::new(handler));
        self
    }

    pub fn mentioned(mut self, mentioned: bool) -> Self {
        self.mentioned = mentioned;
        self
    }

    pub fn author_color(mut self, color: Option<u32>) -> Self {
        self.author_color = color;
        self
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn pose(mut self, pose: Pose) -> Self {
        self.pose = pose;
        self
    }

    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }

    pub fn on_image_preview(mut self, handler: impl Fn(ImagePreview, &mut App) + 'static) -> Self {
        self.on_image_preview = Some(Rc::new(handler));
        self
    }

    pub fn on_profile(mut self, handler: ProfileHandler) -> Self {
        self.on_profile = Some(handler);
        self
    }

    pub fn on_retry(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_retry = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for MessageRow {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = motion::fade(
            (self.id.clone(), "targeted"),
            self.targeted,
            motion::EXPRESSIVE,
            window,
            cx,
        );
        let t = Tokens::get(cx);
        let (ink, faint, muted) = (t.ink, t.ink_faint, t.ink_muted);
        let hover = t.hover;
        let (accent, link, wash) = (t.accent, t.link, t.accent_wash.a);
        let highlighted = self.highlighted;
        let (row_hover, bar_hover) = match (self.on_hover.take(), self.react.is_some()) {
            (Some(on_hover), true) => {
                let key = ElementId::NamedChild(Arc::new(self.id.clone()), "hover".into());
                let (row, bar) = share_hover(key, on_hover, window, cx);
                (Some(row), Some(bar))
            }
            (on_hover, _) => (on_hover, None),
        };

        let gutter = div().w(px(AVATAR)).flex_none().map(|gutter| {
            if self.continues_group {
                return gutter
                    .pt(px(4.))
                    .text_size(TextSize::Micro)
                    .text_color(faint)
                    .opacity(if highlighted { 1. } else { 0. })
                    .child(self.time.clone());
            }
            let Author { name, avatar, .. } = self.author.clone();
            let avatar = div().id("author-avatar").child(
                UserAvatar::new(name, avatar)
                    .size(px(AVATAR))
                    .playing(self.playing),
            );
            gutter.pt(px(2.)).child(match self.on_profile.clone() {
                Some(on_profile) => UserMenu::attach(
                    opens_profile(avatar, self.author.clone(), on_profile),
                    &self.author,
                )
                .into_any_element(),
                None => avatar.into_any_element(),
            })
        });

        let header = AuthorLine::new(self.author, self.time)
            .color(self.author_color)
            .on_profile(self.on_profile.clone());

        let body_text = || div().text_size(BODY_TEXT).line_height(relative(1.4));
        let body = self.body.map(|body| match body {
            Body::Text(content) => body_text()
                .text_color(match self.status {
                    Status::Sending => faint,
                    Status::Sent => motion::mix(faint, ink.opacity(0.88), self.pose.settle),
                    Status::Failed(_) => ink.opacity(0.88),
                })
                .child(
                    Markdown::message("content", content)
                        .selectable(self.order)
                        .custom_emoji(self.media.clone(), self.emotes.clone()),
                ),
            Body::Notice(notice) => body_text().italic().text_color(muted).child(notice),
        });

        let frame = |id: (&'static str, usize), picture| {
            PictureFrame::new(id, picture)
                .playing(self.playing)
                .on_preview(self.on_image_preview.clone())
                .with_message_menu(self.actions.clone())
                .into_any_element()
        };
        let attachments =
            (!self.attachments.is_empty()).then(|| {
                v_flex().gap_1().py_1().items_start().children(
                    self.attachments.iter().enumerate().map(
                        |(index, attachment)| match attachment {
                            Attachment::Image(picture) => {
                                frame(("attachment", index), picture.clone())
                            }
                            Attachment::Clip(clip) => {
                                ClipFrame::new(("attachment", index), clip.clone())
                                    .on_preview(self.on_image_preview.clone())
                                    .into_any_element()
                            }
                            Attachment::File { name, size, url } => {
                                render_file(index, name.clone(), size.clone(), url.clone(), cx)
                            }
                        },
                    ),
                )
            });

        let embeds = (!self.embeds.is_empty()).then(|| {
            v_flex().w_full().gap_1().py_1().items_start().children(
                self.embeds
                    .iter()
                    .enumerate()
                    .map(|(index, embed)| match embed {
                        EmbedView::Media(picture) => frame(("embed", index), picture.clone()),
                        EmbedView::Clip(clip) => ClipFrame::new(("embed", index), clip.clone())
                            .playing(self.playing)
                            .on_preview(self.on_image_preview.clone())
                            .into_any_element(),
                        EmbedView::Card(card) => {
                            EmbedCard::new(("embed", index), card.clone(), self.actions.clone())
                                .playing(self.playing)
                                .on_preview(self.on_image_preview.clone())
                                .into_any_element()
                        }
                    }),
            )
        });

        let failure = match self.status {
            Status::Failed(error) => {
                let note = Note::error(format!("Couldn't send. {error}"));
                let note = match self.on_retry {
                    Some(on_retry) => note.action(
                        Button::new(self.id.clone(), "Retry")
                            .small()
                            .on_click(on_retry),
                    ),
                    None => note,
                };
                Some(div().opacity(self.pose.fail).child(note))
            }
            Status::Sent | Status::Sending => None,
        };

        let mark = match (self.mentioned, target > 0.) {
            (true, _) => Some((accent, 1.)),
            (false, true) => Some((link, target)),
            (false, false) => None,
        };
        let reply = self
            .reply
            .map(|reply| render_reply(reply, self.on_profile, self.on_jump, cx));

        let row = v_flex()
            .id(self.id)
            .relative()
            .w_full()
            .px(px(PAD_X))
            .py(px(2.))
            .when(!self.continues_group, |this| this.pt(px(4.)))
            .map(|this| match mark {
                Some((mark, shown)) => {
                    let fill = mark.opacity(if highlighted { 0.18 } else { wash });
                    let rest = if highlighted { hover } else { fill.opacity(0.) };
                    this.bg(motion::mix(rest, fill, shown)).child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(px(2.))
                            .bg(mark.opacity(shown)),
                    )
                }
                None => this.when(highlighted, |this| this.bg(hover)),
            })
            .when_some(row_hover, |this, on_hover| this.on_hover(on_hover))
            .children(reply)
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(GAP))
                    .child(gutter)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .when(!self.continues_group, |this| this.child(header))
                            .children(body)
                            .children(attachments)
                            .children(embeds)
                            .when(self.reactions.shows_anything(), |this| {
                                this.child(
                                    ReactionBar::new(self.reactions)
                                        .actions(self.react.clone())
                                        .media(self.media),
                                )
                            })
                            .children(failure),
                    ),
            )
            .when_some(
                self.react.clone().filter(|_| highlighted),
                |this, actions| {
                    this.child(
                        HoverToolbar::new(actions)
                            .on_delete(self.actions.on_delete.clone())
                            .on_hover(bar_hover),
                    )
                },
            );
        div()
            .when(!self.continues_group, |this| this.mt(px(8.)))
            .child(message_menu(row, self.actions, self.react))
    }
}

fn render_reply(
    reply: Reply,
    on_profile: Option<ProfileHandler>,
    on_jump: Option<ClickHandler>,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let top = REPLY_HEIGHT / 2. - SPINE_WIDTH / 2.;
    let spine = div()
        .absolute()
        .left(px(AVATAR / 2.))
        .top(px(top))
        .w(px(AVATAR / 2. + GAP - SPINE_GAP))
        .h(px(REPLY_HEIGHT + REPLY_SPACING + SPINE_GAP - top))
        .border_t(px(SPINE_WIDTH))
        .border_l(px(SPINE_WIDTH))
        .rounded_tl(px(SPINE_RADIUS))
        .border_color(t.ink_faint);
    let line = h_flex()
        .relative()
        .w_full()
        .h(px(REPLY_HEIGHT))
        .mb(px(REPLY_SPACING))
        .pl(px(AVATAR + GAP))
        .gap(px(4.))
        .text_size(TextSize::Body)
        .line_height(px(REPLY_HEIGHT))
        .text_color(t.ink_muted)
        .child(spine);
    let quote = match reply.original {
        Original::Shown(quote) => quote,
        Original::Deleted => return line.child(missing("Original message was deleted", cx)),
        Original::Unknown => return line.child(missing("Original message failed to load", cx)),
    };
    let Quote {
        author,
        by_webhook,
        text,
    } = quote;
    let on_profile = on_profile.filter(|_| !by_webhook);
    let avatar = div()
        .id("reply-avatar")
        .flex_none()
        .child(UserAvatar::new(author.name.clone(), author.avatar.clone()).size(px(REPLY_AVATAR)));
    let name = match reply.pinged {
        true => format!("@{}", author.name).into(),
        false => author.name.clone(),
    };
    let name = div()
        .id("reply-author")
        .flex_none()
        .max_w(relative(0.3))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.ink_muted)
        .child(EmojiText::new(name));
    let (avatar, name) = match on_profile {
        Some(on_profile) => (
            opens_profile(avatar, author.clone(), on_profile.clone()),
            opens_profile(name, author, on_profile).hover(|name| name.underline()),
        ),
        None => (avatar, name),
    };
    let ink = t.ink;
    let preview = div()
        .id("reply-text")
        .flex_1()
        .min_w_0()
        .truncate()
        .map(|preview| match text {
            Some(text) => preview.child(EmojiText::rich("reply-quote", text)),
            None => preview.italic().child("Message contains attached media"),
        })
        .when_some(on_jump, |preview, on_jump| {
            preview
                .cursor_pointer()
                .hover(move |preview| preview.text_color(ink))
                .on_click(on_jump)
        });
    line.child(avatar).child(name).child(preview)
}

fn missing(reason: &'static str, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let size = px(REPLY_AVATAR);
    h_flex()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .flex_none()
                .size(size)
                .flex()
                .items_center()
                .justify_center()
                .rounded(avatar::corner(size, cx))
                .bg(t.well)
                .shadow(vec![t.edge()])
                .child(
                    Icon::new(IconName::Reply)
                        .size(px(10.))
                        .text_color(t.ink_muted),
                ),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .italic()
                .text_color(t.ink_faint)
                .child(reason),
        )
}

fn render_file(
    index: usize,
    name: SharedString,
    size: SharedString,
    url: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let t = Tokens::get(cx);
    let hover = t.hover;
    h_flex()
        .id(("attachment", index))
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(Icon::new(IconName::File).text_color(t.ink_faint))
        .child(
            div()
                .text_size(TextSize::Body)
                .text_color(t.ink)
                .child(name),
        )
        .child(
            div()
                .text_size(TextSize::Caption)
                .text_color(t.ink_faint)
                .child(size),
        )
        .when_some(url, |this, url| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hover))
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
        .into_any_element()
}
