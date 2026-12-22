use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::author_line::AuthorLine;
use super::clip_frame::ClipFrame;
use super::embed::EmbedView;
use super::embed_card::EmbedCard;
use super::hover_toolbar::{HoverToolbar, share_hover};
use super::image_preview::{ImagePreview, ImagePreviewHandler};
use super::message_editor::MessageEditor;
use super::picture_frame::PictureFrame;
use super::reaction_bar::ReactionBar;
use super::reactions::Reactions;
use super::row_motion::Pose;
use super::timeline::{Attachment, Author, Body, Delivery, Entry, Original, Quote, Reply};
use crate::api::Media;
use crate::components::context_menu::{MessageActions, UserMenu, message_menu};
use crate::components::emoji_text::EmojiText;
use crate::components::markdown::Markdown;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::react_actions::ReactActions;
use crate::components::user_avatar::{self, UserAvatar};
use crate::components::{ClickHandler, HoverHandler};
use crate::design::button;
use crate::design::motion;
use crate::design::tokens::{Radius, Tokens};

/// The avatar, and the gutter follow-ups keep free under it.
const AVATAR: f32 = 36.;
/// Horizontal content inset inside the full-width row.
const PAD_X: f32 = 16.;
/// Between the avatar and the text.
const GAP: f32 = 12.;
/// The line above a reply that says what it answers.
const REPLY_HEIGHT: f32 = 18.;
const REPLY_TEXT: f32 = 13.;
/// The picture beside the quoted author's name.
const REPLY_AVATAR: f32 = 16.;
/// Below the reply line, before the message.
const REPLY_SPACING: f32 = 4.;
/// Fluxer's reply spine: the bent line from above the avatar to the quote.
const SPINE_WIDTH: f32 = 2.;
const SPINE_RADIUS: f32 = 10.;
/// How far short of the quote the spine stops, and how far it runs on
/// down, tucking under the avatar.
const SPINE_GAP: f32 = 3.;

#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    /// Where the message reads among the others, for a drag that selects text across them.
    order: u64,
    author: Author,
    author_color: Option<u32>,
    time: SharedString,
    body: Option<Body>,
    editor: Option<Entity<MessageEditor>>,
    reply: Option<Reply>,
    actions: MessageActions,
    attachments: Arc<[Attachment]>,
    embeds: Arc<[EmbedView]>,
    reactions: Reactions,
    /// `None` until the message is sent, when no one can react yet.
    react: Option<ReactActions>,
    media: Option<Media>,
    emotes: Option<Entity<crate::components::server_emotes::GuildEmotes>>,
    status: Status,
    continues_group: bool,
    mentioned: bool,
    on_retry: Option<ClickHandler>,
    playing: bool,
    /// Paints the hover state. The row never reads hover itself: its owner
    /// tracks it from the hover listener, which the wheel never hides.
    highlighted: bool,
    on_hover: Option<HoverHandler>,
    on_image_preview: Option<ImagePreviewHandler>,
    on_profile: Option<ProfileHandler>,
    on_jump: Option<ClickHandler>,
    /// Being replied to, or just jumped to.
    targeted: bool,
    /// Where its send motions stand: the text firming, the failure fading in.
    pose: Pose,
}

enum Status {
    Sent,
    Sending,
    Failed(SharedString),
}

impl MessageRow {
    pub fn new(entry: &Entry, continues_group: bool) -> Self {
        let status = match &entry.delivery {
            Delivery::Sent(_) => Status::Sent,
            Delivery::Sending(_) => Status::Sending,
            Delivery::Failed { error, .. } => Status::Failed(error.clone()),
        };
        Self {
            id: entry.group.clone().into(),
            order: entry.order,
            author: entry.author.clone(),
            author_color: None,
            // A follow-up shows its time beside a header that names the day.
            time: if continues_group {
                entry.clock.clone()
            } else {
                entry.header_stamp()
            },
            body: entry.body.clone(),
            editor: None,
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
        emotes: Option<Entity<crate::components::server_emotes::GuildEmotes>>,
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

    pub fn on_edit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.actions.on_edit = Some(Rc::new(handler));
        self
    }

    /// Shows `editor` in place of the body.
    pub fn editor(mut self, editor: Entity<MessageEditor>) -> Self {
        self.body = None;
        self.editor = Some(editor);
        self
    }

    /// Deletes it, `true` skipping the confirmation.
    pub fn on_delete(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.actions.on_delete = Some(Rc::new(handler));
        self
    }

    /// Makes clicking the quote show the message it answers.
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

    /// Makes clicking the author request their profile.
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
        // Fluxer eases the mark in and out rather than snapping it.
        let target = motion::fade(
            (self.id.clone(), "targeted"),
            self.targeted,
            motion::EXPRESSIVE,
            window,
            cx,
        );
        let t = Tokens::get(cx);
        let (ink, faint, muted, danger) = (t.ink, t.ink_faint, t.ink_muted, t.danger);
        let hover = t.hover;
        let (accent, link, wash) = (t.accent, t.link, t.accent_wash.a);
        let highlighted = self.highlighted;
        // The toolbar rises over the row above, so the row and the bar share
        // one hover.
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
                // A follow-up shows its time where the avatar would be, on hover.
                return gutter
                    .pt(px(4.))
                    .text_size(px(10.5))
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

        let body_text = || div().text_size(px(14.5)).line_height(relative(1.4));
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
            Status::Failed(error) => Some(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(danger)
                    .opacity(self.pose.fail)
                    .child(format!("Couldn't send. {error}"))
                    .when_some(self.on_retry, |this, on_retry| {
                        this.child(
                            button::raised(self.id.clone(), "Retry", cx)
                                .h(px(22.))
                                .px(px(8.))
                                .text_size(px(11.5))
                                .on_click(on_retry),
                        )
                    }),
            ),
            Status::Sent | Status::Sending => None,
        };

        // A mention washes the row in the accent. The message being replied to
        // or jumped to takes the link colour instead, as Fluxer marks it in
        // blue, so the two never read the same; a mention wins, as in Fluxer.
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
                            .children(self.editor)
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

/// Fluxer's `.repliedMessage`: a line above the message saying who and what
/// it answers, with an arrow rising from above the avatar to point at it.
fn render_reply(
    reply: Reply,
    on_profile: Option<ProfileHandler>,
    on_jump: Option<ClickHandler>,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    // Fluxer's `.repliedMessage:before`: from the avatar's middle it rises,
    // bends and runs to just short of the quote, along the line's middle,
    // and down past the spacing to tuck under the avatar.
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
        .text_size(px(REPLY_TEXT))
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

/// What a reply shows when its original can't be: a reply badge where the
/// avatar would be, and why.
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
                .rounded(user_avatar::corner(size, cx))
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
        .child(div().text_size(px(13.)).text_color(t.ink).child(name))
        .child(
            div()
                .text_size(px(11.5))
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
