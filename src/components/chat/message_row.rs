use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::author_line::AuthorLine;
use super::clip_frame::ClipFrame;
use super::embed::EmbedView;
use super::embed_card::EmbedCard;
use super::picture_frame::{ImagePreview, ImagePreviewHandler, PictureFrame};
use super::timeline::stamp;
use super::timeline::{Attachment, Author, Body, Delivery, Entry};
use crate::components::context_menu::{UserMenu, message_menu};
use crate::components::emoji_text::EmojiText;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::components::user_avatar::UserAvatar;
use crate::components::{ClickHandler, HoverHandler};
use crate::design::tokens::{CONTROL_RADIUS, Tokens};

/// The avatar, and the gutter follow-ups keep free under it.
const AVATAR: f32 = 38.;
/// Horizontal content inset inside the full-width row.
const PAD_X: f32 = 22.;

#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    /// Names the row for its children's hover styles.
    group: SharedString,
    author: Author,
    time: SharedString,
    body: Option<Body>,
    source_text: SharedString,
    attachments: Vec<Attachment>,
    embeds: Vec<EmbedView>,
    status: Status,
    continues_group: bool,
    mentioned: bool,
    on_retry: Option<ClickHandler>,
    playing: bool,
    on_hover: Option<HoverHandler>,
    on_image_preview: Option<ImagePreviewHandler>,
    on_profile: Option<ProfileHandler>,
    user_menu: UserMenu,
}

enum Status {
    Sent,
    Sending,
    Failed(SharedString),
}

impl MessageRow {
    pub fn new(entry: &Entry, continues_group: bool, user_menu: UserMenu) -> Self {
        // A row's index can change when history is loaded or another message is removed.
        // Keep the open menu attached to the message that was right-clicked.
        let (kind, key, status) = match &entry.delivery {
            Delivery::Sent(id) => ("message", id.as_str(), Status::Sent),
            Delivery::Sending(nonce) => ("pending-message", nonce.as_str(), Status::Sending),
            Delivery::Failed { nonce, error } => (
                "pending-message",
                nonce.as_str(),
                Status::Failed(error.clone()),
            ),
        };
        let group: SharedString = format!("{kind}-{key}").into();
        Self {
            id: group.clone().into(),
            group,
            author: entry.author.clone(),
            // A follow-up shows its time beside a header that names the day.
            time: if continues_group {
                entry.clock.clone()
            } else {
                stamp(entry.day, &entry.clock)
            },
            body: entry.body.clone(),
            source_text: entry.source_text.clone(),
            attachments: entry.attachments.clone(),
            embeds: entry.embeds.clone(),
            status,
            continues_group,
            mentioned: false,
            on_retry: None,
            playing: false,
            on_hover: None,
            on_image_preview: None,
            on_profile: None,
            user_menu,
        }
    }

    pub fn mentioned(mut self, mentioned: bool) -> Self {
        self.mentioned = mentioned;
        self
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, faint, muted, danger) = (t.ink, t.ink_faint, t.ink_muted, t.danger);
        let (hover, wash, accent) = (t.hover, t.accent_wash, t.accent);
        let group = self.group.clone();

        let gutter = div().w(px(AVATAR)).flex_none().map(|gutter| {
            if self.continues_group {
                // A follow-up shows its time where the avatar would be, on hover.
                return gutter
                    .pt(px(4.))
                    .text_size(px(10.5))
                    .text_color(faint)
                    .opacity(0.)
                    .group_hover(group.clone(), |time| time.opacity(1.))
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

        let header =
            AuthorLine::new(self.author, self.time, self.user_menu).on_profile(self.on_profile);

        let body_text = || div().text_size(px(14.5)).line_height(relative(1.5));
        let body = self.body.map(|body| match body {
            Body::Text(content) => body_text()
                .text_color(match self.status {
                    Status::Sending => faint,
                    Status::Sent | Status::Failed(_) => ink.opacity(0.88),
                })
                .child(EmojiText::message("content", content)),
            Body::Notice(notice) => body_text().italic().text_color(muted).child(notice),
        });

        let frame = |id: (&'static str, usize), picture| {
            PictureFrame::new(id, picture)
                .playing(self.playing)
                .on_preview(self.on_image_preview.clone())
                .with_message_menu(self.source_text.clone())
                .into_any_element()
        };
        let attachments = (!self.attachments.is_empty()).then(|| {
            v_flex().gap_1().py_1().items_start().children(
                self.attachments.into_iter().enumerate().map(
                    |(index, attachment)| match attachment {
                        Attachment::Image(picture) => frame(("attachment", index), picture),
                        Attachment::Clip(clip) => {
                            ClipFrame::new(("attachment", index), clip).into_any_element()
                        }
                        Attachment::File { name, size, url } => {
                            render_file(index, name, size, url, cx)
                        }
                    },
                ),
            )
        });

        let embeds = (!self.embeds.is_empty()).then(|| {
            v_flex().w_full().gap_1().py_1().items_start().children(
                self.embeds
                    .into_iter()
                    .enumerate()
                    .map(|(index, embed)| match embed {
                        EmbedView::Media(picture) => frame(("embed", index), picture),
                        EmbedView::Clip(clip) => ClipFrame::new(("embed", index), clip)
                            .playing(self.playing)
                            .into_any_element(),
                        EmbedView::Card(card) => {
                            EmbedCard::new(("embed", index), *card, self.source_text.clone())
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
                    .child(format!("Couldn't send. {error}"))
                    .when_some(self.on_retry, |this, on_retry| {
                        this.child(
                            Button::new(self.id.clone())
                                .ghost()
                                .xsmall()
                                .label("Retry")
                                .on_click(on_retry),
                        )
                    }),
            ),
            Status::Sent | Status::Sending => None,
        };

        let row = h_flex()
            .id(self.id)
            .group(group)
            .relative()
            .w_full()
            .items_start()
            .gap(px(14.))
            .px(px(PAD_X))
            .py(px(3.))
            .when(!self.continues_group, |this| this.pt(px(6.)))
            .map(|this| match self.mentioned {
                true => this
                    .bg(wash)
                    .hover(move |this| this.bg(accent.opacity(0.18)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(px(2.))
                            .bg(accent),
                    ),
                false => this.hover(move |this| this.bg(hover)),
            })
            .when_some(self.on_hover, |this, on_hover| this.on_hover(on_hover))
            .child(gutter)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .when(!self.continues_group, |this| this.child(header))
                    .children(body)
                    .children(attachments)
                    .children(embeds)
                    .children(failure),
            );
        div()
            .when(!self.continues_group, |this| this.mt(px(12.)))
            .child(message_menu(row, self.source_text))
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
        .rounded(t.radius(CONTROL_RADIUS + 3.))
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
