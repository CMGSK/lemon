use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::embed::{Byline, Card, Field, Footer, Site};
use super::embed_media::EmbedMedia;
use super::image_preview::ImagePreviewHandler;
use super::picture_frame::PictureFrame;
use crate::components::emoji_text::EmojiText;
use crate::design::tokens::{Radius, Tokens};
use crate::markup::Block;

const MAX_WIDTH: Pixels = px(432.);
const PADDING: Pixels = px(12.);
const GROUP: &str = "embed-card";

/// A link preview: the site, who wrote it, what it says and shows, in a
/// card no wider than it needs.
#[derive(IntoElement)]
pub struct EmbedCard {
    id: ElementId,
    card: Arc<Card>,
    message_text: SharedString,
    playing: bool,
    on_preview: Option<ImagePreviewHandler>,
}

impl EmbedCard {
    pub fn new(id: impl Into<ElementId>, card: Arc<Card>, message_text: SharedString) -> Self {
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
        let t = Tokens::get(cx);
        let card = self.card.as_ref();

        let has_text = card.author.is_some()
            || card.title.is_some()
            || !card.description.is_empty()
            || !card.fields.is_empty();
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .children(card.author.as_ref().map(|author| render_author(author, cx)))
            .children(
                card.title
                    .as_ref()
                    .map(|title| render_title(title.clone(), card.url.clone(), cx)),
            )
            .when(!card.description.is_empty(), |this| {
                this.child(
                    v_flex().gap_2().children(
                        card.description
                            .iter()
                            .enumerate()
                            .map(|(index, block)| render_block(index, block, cx)),
                    ),
                )
            })
            .when(!card.fields.is_empty(), |this| {
                this.child(render_fields(&card.fields, cx))
            });
        let thumbnail = card.thumbnail.as_ref().map(|thumbnail| {
            PictureFrame::new("thumbnail", thumbnail.clone())
                .radius(t.radius(Radius::Control))
                .playing(self.playing)
                .on_preview(self.on_preview.clone())
                .with_message_menu(self.message_text.clone())
        });

        v_flex()
            .id(self.id)
            .group(GROUP)
            .max_w(MAX_WIDTH)
            .min_w_0()
            .p(PADDING)
            .gap(px(8.))
            .rounded(t.radius(Radius::Card))
            .bg(t.bar())
            .shadow(t.card_shadow())
            .children(
                card.site
                    .as_ref()
                    .map(|site| render_site(site, card.url.as_ref(), cx)),
            )
            .when(has_text || thumbnail.is_some(), |this| {
                this.child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .child(text)
                        .children(thumbnail),
                )
            })
            .children(card.media.as_ref().map(|media| EmbedMedia {
                media: media.clone(),
                playing: self.playing,
                on_preview: self.on_preview,
                message_text: self.message_text,
            }))
            .children(card.footer.as_ref().map(|footer| render_footer(footer, cx)))
    }
}

fn render_site(site: &Site, card_url: Option<&SharedString>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (muted, foreground) = (t.ink_faint, t.ink_muted);
    let target = site.url.as_ref().or(card_url).cloned();
    h_flex()
        .id("site")
        .gap(px(6.))
        .items_center()
        .text_size(px(11.5))
        .text_color(muted)
        .child(div().flex_1().min_w_0().truncate().child(site.name.clone()))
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

fn render_author(author: &Byline, cx: &App) -> impl IntoElement {
    h_flex()
        .id("author")
        .gap_2()
        .items_center()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_muted)
        .children(author.icon.as_ref().map(|icon| {
            PictureFrame::new("avatar", icon.clone())
                .radius(Tokens::get(cx).radius(Radius::Control))
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(EmojiText::new(author.name.clone())),
        )
        .when_some(author.url.clone(), |this, url| {
            this.cursor_pointer()
                .hover(|this| this.underline())
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
}

fn render_title(title: SharedString, url: Option<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .id("title")
        .text_size(px(14.5))
        .line_height(relative(1.35))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Tokens::get(cx).ink)
        .child(EmojiText::new(title))
        .when_some(url, |this, url| {
            this.cursor_pointer()
                .hover(|this| this.underline())
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
}

fn render_block(index: usize, block: &Block, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    let prose = || div().text_size(px(13.)).line_height(relative(1.45));
    match block {
        Block::Paragraph(rich) => prose()
            .text_color(t.ink_muted)
            .child(EmojiText::rich(("paragraph", index), rich.clone()))
            .into_any_element(),
        Block::Quote(rich) => prose()
            .pl_3()
            .border_l_2()
            .border_color(t.hairline)
            .text_color(t.ink_faint)
            .child(EmojiText::rich(("quote", index), rich.clone()))
            .into_any_element(),
    }
}

fn render_fields(rows: &[Vec<Field>], cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (label, value) = (t.ink_faint, t.ink_muted);
    v_flex()
        .pt_1()
        .gap_2p5()
        .children(rows.iter().enumerate().map(move |(row, fields)| {
            h_flex()
                .items_start()
                .gap_4()
                .children(fields.iter().enumerate().map(move |(column, field)| {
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
                                .child(EmojiText::rich(("field-name", id), field.name.clone())),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(value)
                                .child(EmojiText::rich(("field-value", id), field.value.clone())),
                        )
                }))
        }))
}

fn render_footer(footer: &Footer, cx: &App) -> impl IntoElement {
    let faint = Tokens::get(cx).ink_faint;
    let text = match (!footer.text.is_empty(), footer.time.as_ref()) {
        (true, Some(time)) => SharedString::from(format!("{} · {time}", footer.text)),
        (true, None) => footer.text.clone(),
        (false, Some(time)) => time.clone(),
        (false, None) => SharedString::default(),
    };
    h_flex()
        .gap_2()
        .items_center()
        .text_size(px(11.5))
        .text_color(faint)
        .children(footer.icon.as_ref().map(|icon| {
            PictureFrame::new("footer-icon", icon.clone())
                .radius(Tokens::get(cx).radius(Radius::Chip))
        }))
        .child(div().min_w_0().truncate().child(EmojiText::new(text)))
}
