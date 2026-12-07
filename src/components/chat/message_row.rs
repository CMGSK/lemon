use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::author_line::AuthorLine;
use super::timeline::{Attachment, Body, Delivery, Entry, Picture};
use crate::components::ClickHandler;
use crate::components::emoji_text::EmojiText;
use crate::components::user_avatar::{AvatarSource, UserAvatar};

type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;
type ImagePreviewHandler = Rc<dyn Fn(ImagePreview, &mut App)>;

#[derive(Clone)]
pub struct ImagePreview {
    pub full_size_url: SharedString,
}

#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    author: SharedString,
    avatar: Option<AvatarSource>,
    time: SharedString,
    body: Option<Body>,
    attachments: Vec<Attachment>,
    status: Status,
    continues_group: bool,
    mentioned: bool,
    on_retry: Option<ClickHandler>,
    playing: bool,
    on_hover: Option<HoverHandler>,
    on_image_preview: Option<ImagePreviewHandler>,
}

enum Status {
    Sent,
    Sending,
    Failed(SharedString),
}

impl MessageRow {
    pub fn new(index: usize, entry: &Entry, continues_group: bool) -> Self {
        let status = match &entry.delivery {
            Delivery::Sent(_) => Status::Sent,
            Delivery::Sending(_) => Status::Sending,
            Delivery::Failed { error, .. } => Status::Failed(error.clone()),
        };
        Self {
            id: ElementId::NamedInteger("message".into(), index as u64),
            author: entry.author.name.clone(),
            avatar: entry.author.avatar.clone(),
            time: entry.time_label.clone(),
            body: entry.body.clone(),
            attachments: entry.attachments.clone(),
            status,
            continues_group,
            mentioned: false,
            on_retry: None,
            playing: false,
            on_hover: None,
            on_image_preview: None,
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
        let theme = cx.theme();
        let muted = theme.muted_foreground;

        let gutter = div()
            .w_10()
            .flex_none()
            // `--message-avatar-align-offset`: centred on the first two lines.
            .mt(px(2.))
            .when(!self.continues_group, |this| {
                this.child(UserAvatar::new(self.author.clone(), self.avatar).playing(self.playing))
            });

        let header = AuthorLine::new(self.author, self.time);

        // Fluxer's `.messageText`: 1rem, with `.markup`'s 1.5 line height.
        let body_text = || div().text_base().line_height(relative(1.5)).pb(px(1.));
        let body = self.body.map(|body| match body {
            Body::Text(content) => body_text()
                .when(matches!(self.status, Status::Sending), |this| {
                    this.text_color(muted)
                })
                .child(EmojiText::message(content.text).mentions(content.mentions)),
            Body::Notice(notice) => body_text().italic().text_color(muted).child(notice),
        });

        let attachments = (!self.attachments.is_empty()).then(|| {
            v_flex().gap_1().py_1().items_start().children(
                self.attachments.into_iter().enumerate().map(
                    |(index, attachment)| match attachment {
                        Attachment::Image(picture) => render_picture(
                            index,
                            picture,
                            self.playing,
                            self.on_image_preview.clone(),
                            cx,
                        ),
                        Attachment::File { name, size, url } => {
                            render_file(index, name, size, url, cx)
                        }
                    },
                ),
            )
        });

        let failure = match self.status {
            Status::Failed(error) => Some(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.danger)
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

        let mention = Hsla::from(rgb(0xeac532));
        let (background, hovered) = match self.mentioned {
            true => (mention.opacity(0.1), mention.opacity(0.14)),
            false => (transparent_black(), theme.muted.opacity(0.4)),
        };
        let bar = self.mentioned.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(rems(0.125))
                .bg(mention)
        });

        h_flex()
            .id(self.id)
            .relative()
            .w_full()
            .items_start()
            .gap_3()
            .px_4()
            .py_0p5()
            .when(!self.continues_group, |this| this.mt_4())
            .bg(background)
            .hover(|this| this.bg(hovered))
            .children(bar)
            .when_some(self.on_hover, |this, on_hover| this.on_hover(on_hover))
            .child(gutter)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!self.continues_group, |this| this.child(header))
                    .children(body)
                    .children(attachments)
                    .children(failure),
            )
    }
}

fn render_picture(
    index: usize,
    picture: Picture,
    playing: bool,
    on_image_preview: Option<ImagePreviewHandler>,
    cx: &App,
) -> AnyElement {
    let Picture {
        name,
        still,
        animated,
        size,
        full,
    } = picture;
    let muted = cx.theme().muted_foreground;
    let frame = move |url: SharedString| img(url).size_full().object_fit(ObjectFit::Cover);
    let url = match (playing, animated) {
        (true, Some(animated)) => animated,
        _ => still.clone(),
    };
    div()
        .id(("attachment", index))
        .w(size.width)
        .h(size.height)
        .flex_none()
        .overflow_hidden()
        .rounded_md()
        .bg(cx.theme().muted)
        .when_some(
            full.zip(on_image_preview),
            |this, (full_size_url, on_image_preview)| {
                let preview = ImagePreview { full_size_url };
                this.cursor_pointer().on_click(move |_, _, cx| {
                    on_image_preview(preview.clone(), cx);
                })
            },
        )
        .child(
            frame(url)
                // `img` keeps its current frame in element state, which needs an id.
                .id("picture")
                .with_loading(move || frame(still.clone()).into_any_element())
                .with_fallback(move || {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_2()
                        .text_xs()
                        .text_color(muted)
                        .child(name.clone())
                        .into_any_element()
                }),
        )
        .into_any_element()
}

fn render_file(
    index: usize,
    name: SharedString,
    size: SharedString,
    url: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(("attachment", index))
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.4))
        .child(Icon::new(IconName::File).text_color(theme.muted_foreground))
        .child(div().text_sm().child(name))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(size),
        )
        .when_some(url, |this, url| {
            this.cursor_pointer()
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
        .into_any_element()
}
