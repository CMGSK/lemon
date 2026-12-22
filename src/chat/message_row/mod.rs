mod media;
mod reply;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::reply::render_reply;
use crate::chat::BODY_TEXT;
use crate::chat::author_line::AuthorLine;
use crate::chat::embed::EmbedView;
use crate::chat::hover_toolbar::{HoverToolbar, share_hover};
use crate::chat::image_preview::{ImagePreview, ImagePreviewHandler};
use crate::chat::markdown::Markdown;
use crate::chat::react_actions::ReactActions;
use crate::chat::reaction_bar::ReactionBar;
use crate::chat::reactions::Reactions;
use crate::chat::row_motion::Pose;
use crate::chat::timeline::{Attachment, Author, Body, Delivery, Reply, Row};
use crate::context_menu::{MessageActions, UserMenu, message_menu};
use crate::members::profile_trigger::{ProfileHandler, opens_profile};
use crate::widgets::{ClickHandler, HoverHandler};
use fluxer_client::Media;
use lemon_components::avatar::UserAvatar;
use lemon_components::button::Button;
use lemon_components::feedback::Note;
use lemon_theme::motion;
use lemon_theme::tokens::{TextSize, Tokens};

const AVATAR: f32 = 36.;
const PAD_X: f32 = 16.;
const GAP: f32 = 12.;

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

impl MessageRow {
    fn render_gutter(&self, cx: &App) -> Div {
        let gutter = div().w(px(AVATAR)).flex_none();
        if self.continues_group {
            return gutter
                .pt(px(4.))
                .text_size(TextSize::Micro)
                .text_color(Tokens::get(cx).ink_faint)
                .opacity(if self.highlighted { 1. } else { 0. })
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
    }

    fn render_body(&mut self, cx: &App) -> Option<Div> {
        let t = Tokens::get(cx);
        let line = div().text_size(BODY_TEXT).line_height(relative(1.4));
        Some(match self.body.take()? {
            Body::Text(content) => line
                .text_color(match self.status {
                    Status::Sending => t.ink_faint,
                    Status::Sent => motion::mix(t.ink_faint, t.ink.opacity(0.88), self.pose.settle),
                    Status::Failed(_) => t.ink.opacity(0.88),
                })
                .child(
                    Markdown::message("content", content)
                        .selectable(self.order)
                        .custom_emoji(self.media.clone(), self.emotes.clone()),
                ),
            Body::Notice(notice) => line.italic().text_color(t.ink_muted).child(notice),
        })
    }

    fn render_failure(&mut self) -> Option<Div> {
        let Status::Failed(error) = &self.status else {
            return None;
        };
        let note = Note::error(format!("Couldn't send. {error}"));
        let note = match self.on_retry.take() {
            Some(on_retry) => note.action(
                Button::new(self.id.clone(), "Retry")
                    .small()
                    .on_click(on_retry),
            ),
            None => note,
        };
        Some(div().opacity(self.pose.fail).child(note))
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
        let highlighted = self.highlighted;
        let (row_hover, bar_hover) = match (self.on_hover.take(), self.react.is_some()) {
            (Some(on_hover), true) => {
                let key = ElementId::NamedChild(Arc::new(self.id.clone()), "hover".into());
                let (row, bar) = share_hover(key, on_hover, window, cx);
                (Some(row), Some(bar))
            }
            (on_hover, _) => (on_hover, None),
        };

        let gutter = self.render_gutter(cx);
        let body = self.render_body(cx);
        let attachments = self.render_attachments(cx);
        let embeds = self.render_embeds();
        let failure = self.render_failure();
        let header = AuthorLine::new(self.author, self.time)
            .color(self.author_color)
            .on_profile(self.on_profile.clone());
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
            .map(|this| backdrop(this, self.mentioned, target, highlighted, cx))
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

fn backdrop(
    row: Stateful<Div>,
    mentioned: bool,
    targeted: f32,
    highlighted: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (mark, shown) = match mentioned {
        true => (t.accent, 1.),
        false if targeted > 0. => (t.link, targeted),
        false => return row.when(highlighted, |row| row.bg(t.hover)),
    };
    let fill = mark.opacity(if highlighted { 0.18 } else { t.accent_wash.a });
    let rest = if highlighted {
        t.hover
    } else {
        fill.opacity(0.)
    };
    row.bg(motion::mix(rest, fill, shown)).child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(2.))
            .bg(mark.opacity(shown)),
    )
}
