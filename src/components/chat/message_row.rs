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
use super::picture_frame::PictureFrame;
use super::reaction_bar::ReactionBar;
use super::reactions::Reactions;
use super::row_motion::Pose;
use super::timeline::{Attachment, Author, Body, Delivery, Entry};
use crate::api::Media;
use crate::components::context_menu::{UserMenu, message_menu};
use crate::components::markdown::Markdown;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::react_actions::ReactActions;
use crate::components::user_avatar::UserAvatar;
use crate::components::{ClickHandler, HoverHandler};
use crate::design::button;
use crate::design::motion;
use crate::design::tokens::{Radius, Tokens};

/// The avatar, and the gutter follow-ups keep free under it.
const AVATAR: f32 = 36.;
/// Horizontal content inset inside the full-width row.
const PAD_X: f32 = 16.;

#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    /// Where the message reads among the others, for a drag that selects text across them.
    order: u64,
    author: Author,
    time: SharedString,
    body: Option<Body>,
    source_text: SharedString,
    attachments: Arc<[Attachment]>,
    embeds: Arc<[EmbedView]>,
    reactions: Reactions,
    /// `None` until the message is sent, when no one can react yet.
    react: Option<ReactActions>,
    media: Option<Media>,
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
            // A follow-up shows its time beside a header that names the day.
            time: if continues_group {
                entry.clock.clone()
            } else {
                entry.header_stamp()
            },
            body: entry.body.clone(),
            source_text: entry.source_text.clone(),
            attachments: entry.attachments.clone(),
            embeds: entry.embeds.clone(),
            reactions: entry.reactions.clone(),
            react: None,
            media: None,
            status,
            continues_group,
            mentioned: false,
            on_retry: None,
            playing: false,
            highlighted: false,
            on_hover: None,
            on_image_preview: None,
            on_profile: None,
            pose: Pose::SETTLED,
        }
    }

    /// Lets the reader react, with custom emoji pictures from `media`.
    pub fn reacting(mut self, actions: ReactActions, media: Media) -> Self {
        self.react = Some(actions);
        self.media = Some(media);
        self
    }

    pub fn mentioned(mut self, mentioned: bool) -> Self {
        self.mentioned = mentioned;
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
        let t = Tokens::get(cx);
        let (ink, faint, muted, danger) = (t.ink, t.ink_faint, t.ink_muted, t.danger);
        let (hover, wash, accent) = (t.hover, t.accent_wash, t.accent);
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

        let header = AuthorLine::new(self.author, self.time).on_profile(self.on_profile);

        let body_text = || div().text_size(px(14.5)).line_height(relative(1.4));
        let body = self.body.map(|body| match body {
            Body::Text(content) => body_text()
                .text_color(match self.status {
                    Status::Sending => faint,
                    Status::Sent => motion::mix(faint, ink.opacity(0.88), self.pose.settle),
                    Status::Failed(_) => ink.opacity(0.88),
                })
                .child(Markdown::message("content", content).selectable(self.order)),
            Body::Notice(notice) => body_text().italic().text_color(muted).child(notice),
        });

        let frame = |id: (&'static str, usize), picture| {
            PictureFrame::new(id, picture)
                .playing(self.playing)
                .on_preview(self.on_image_preview.clone())
                .with_message_menu(self.source_text.clone())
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
                            EmbedCard::new(("embed", index), card.clone(), self.source_text.clone())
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

        let row = h_flex()
            .id(self.id)
            .relative()
            .w_full()
            .items_start()
            .gap(px(12.))
            .px(px(PAD_X))
            .py(px(2.))
            .when(!self.continues_group, |this| this.pt(px(4.)))
            .map(|this| match self.mentioned {
                true => this
                    .bg(if highlighted {
                        accent.opacity(0.18)
                    } else {
                        wash
                    })
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(px(2.))
                            .bg(accent),
                    ),
                false => this.when(highlighted, |this| this.bg(hover)),
            })
            .when_some(row_hover, |this, on_hover| this.on_hover(on_hover))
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
            )
            .when_some(
                self.react.clone().filter(|_| highlighted),
                |this, actions| this.child(HoverToolbar::new(actions).on_hover(bar_hover)),
            );
        div()
            .when(!self.continues_group, |this| this.mt(px(8.)))
            .child(message_menu(row, self.source_text, self.react))
    }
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
