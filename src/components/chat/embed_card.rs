use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::embed::{Byline, Card, Field, Footer, Site};
use super::embed_media::EmbedMedia;
use super::picture_frame::{ImagePreviewHandler, PictureFrame};
use crate::components::emoji_text::EmojiText;
use crate::components::link_color::link_color;
use crate::markup::Block;

const MAX_WIDTH: Pixels = px(432.);
const GROUP: &str = "embed-card";

/// A link preview: the site, who wrote it, what it says and shows.
#[derive(IntoElement)]
pub struct EmbedCard {
    id: ElementId,
    card: Card,
    message_text: SharedString,
    playing: bool,
    on_preview: Option<ImagePreviewHandler>,
}

impl EmbedCard {
    pub fn new(id: impl Into<ElementId>, card: Card, message_text: SharedString) -> Self {
        Self {
            id: id.into(),
            card,
            message_text,
            playing: false,
            on_preview: None,
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn on_preview(mut self, handler: Option<ImagePreviewHandler>) -> Self {
        self.on_preview = handler;
        self
    }
}

impl RenderOnce for EmbedCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        // A touch lighter than the theme's border, so the card stands off the chat.
        let border = theme.border.blend(theme.foreground.opacity(0.1));
        let hovered_border = theme.foreground.opacity(0.24);
        let surface = theme.background.blend(theme.foreground.opacity(0.025));
        let Card {
            url,
            site,
            author,
            title,
            description,
            fields,
            thumbnail,
            media,
            footer,
        } = self.card;

        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .children(author.map(|author| render_author(author, cx)))
            .children(title.map(|title| render_title(title, url.clone(), cx)))
            .when(!description.is_empty(), |this| {
                this.child(
                    v_flex().gap_2().children(
                        description
                            .into_iter()
                            .enumerate()
                            .map(|(index, block)| render_block(index, block, cx)),
                    ),
                )
            })
            .when(!fields.is_empty(), |this| {
                this.child(render_fields(fields, cx))
            });

        let body = v_flex()
            .px_3p5()
            .pt_3()
            .pb_3()
            .gap_2p5()
            .children(site.map(|site| render_site(site, url, cx)))
            .child(
                h_flex()
                    .items_start()
                    .gap_4()
                    .child(text)
                    .children(thumbnail.map(|thumbnail| {
                        PictureFrame::new("thumbnail", thumbnail)
                            .radius(px(0.))
                            .playing(self.playing)
                            .on_preview(self.on_preview.clone())
                            .with_message_menu(self.message_text.clone())
                    })),
            );

        let has_media = media.is_some();
        v_flex()
            .id(self.id)
            .group(GROUP)
            .w_full()
            .max_w(MAX_WIDTH)
            .overflow_hidden()
            .bg(surface)
            .border_1()
            .border_color(border)
            .hover(move |this| this.border_color(hovered_border))
            .child(body)
            .children(media.map(|media| EmbedMedia {
                media,
                playing: self.playing,
                on_preview: self.on_preview,
                message_text: self.message_text,
                border,
            }))
            .children(footer.map(|footer| {
                div()
                    .px_3p5()
                    .pb_3()
                    .when(has_media, |this| this.pt_3())
                    .child(render_footer(footer, cx))
            }))
    }
}

fn render_site(site: Site, card_url: Option<SharedString>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let target = site.url.or(card_url);
    h_flex()
        .id("site")
        .gap_2()
        .items_center()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(div().flex_1().min_w_0().truncate().child(site.name))
        .when_some(target, |this, url| {
            this.cursor_pointer()
                .hover(move |this| this.text_color(foreground))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .child(
                    div()
                        .flex_none()
                        .text_color(muted.opacity(0.))
                        .group_hover(GROUP, move |this| this.text_color(muted))
                        .child(Icon::new(IconName::ExternalLink).size_3p5()),
                )
        })
}

fn render_author(author: Byline, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id("author")
        .gap_2()
        .items_center()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground)
        .children(
            author
                .icon
                .map(|icon| PictureFrame::new("avatar", icon).radius(px(0.))),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(EmojiText::new(author.name)),
        )
        .when_some(author.url, |this, url| {
            this.cursor_pointer()
                .hover(|this| this.underline())
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
}

fn render_title(title: SharedString, url: Option<SharedString>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let link = link_color(cx);
    div()
        .id("title")
        .text_base()
        .line_height(relative(1.35))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.foreground)
        .child(EmojiText::new(title))
        .when_some(url, |this, url| {
            this.text_color(link)
                .cursor_pointer()
                .hover(|this| this.underline())
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
}

fn render_block(index: usize, block: Block, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let prose = || div().text_sm().line_height(relative(1.5));
    match block {
        Block::Paragraph(rich) => prose()
            .text_color(theme.foreground.opacity(0.85))
            .child(EmojiText::rich(("paragraph", index), rich))
            .into_any_element(),
        Block::Quote(rich) => prose()
            .pl_3()
            .border_l_2()
            .border_color(theme.foreground.opacity(0.12))
            .text_color(theme.muted_foreground)
            .child(EmojiText::rich(("quote", index), rich))
            .into_any_element(),
    }
}

fn render_fields(rows: Vec<Vec<Field>>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (label, value) = (theme.muted_foreground, theme.foreground.opacity(0.85));
    v_flex()
        .pt_1()
        .gap_2p5()
        .children(rows.into_iter().enumerate().map(move |(row, fields)| {
            h_flex()
                .items_start()
                .gap_4()
                .children(fields.into_iter().enumerate().map(move |(column, field)| {
                    let id = row * 3 + column;
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(label)
                                .child(EmojiText::rich(("field-name", id), field.name)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(value)
                                .child(EmojiText::rich(("field-value", id), field.value)),
                        )
                }))
        }))
}

fn render_footer(footer: Footer, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let text = [
        Some(footer.text).filter(|text| !text.is_empty()),
        footer.time,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    h_flex()
        .gap_2()
        .items_center()
        .text_xs()
        .text_color(theme.muted_foreground)
        .children(
            footer
                .icon
                .map(|icon| PictureFrame::new("footer-icon", icon).radius(px(0.))),
        )
        .child(div().min_w_0().truncate().child(EmojiText::new(text)))
}
