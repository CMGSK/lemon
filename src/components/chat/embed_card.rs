use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::embed::{Byline, Card, Field, Footer, Site};
use super::embed_media::EmbedMedia;
use super::picture_frame::{ImagePreviewHandler, PictureFrame};
use crate::components::emoji_text::EmojiText;
use crate::design::tokens::Tokens;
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
        let t = Tokens::get(cx);
        let (border, surface, shadow) = (t.hairline, t.raised, t.card_shadow());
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
            .p(px(14.))
            .gap(px(6.))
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
            .rounded(t.card_radius())
            .bg(surface)
            .shadow(shadow)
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
                    .px(px(14.))
                    .pb(px(12.))
                    .when(has_media, |this| this.pt(px(12.)))
                    .child(render_footer(footer, cx))
            }))
    }
}

fn render_site(site: Site, card_url: Option<SharedString>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (muted, foreground) = (t.ink_faint, t.ink_muted);
    let target = site.url.or(card_url);
    h_flex()
        .id("site")
        .gap(px(6.))
        .items_center()
        .text_size(px(11.5))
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
    h_flex()
        .id("author")
        .gap_2()
        .items_center()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_muted)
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

fn render_block(index: usize, block: Block, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    let prose = || div().text_size(px(13.)).line_height(relative(1.45));
    match block {
        Block::Paragraph(rich) => prose()
            .text_color(t.ink_muted)
            .child(EmojiText::rich(("paragraph", index), rich))
            .into_any_element(),
        Block::Quote(rich) => prose()
            .pl_3()
            .border_l_2()
            .border_color(t.hairline)
            .text_color(t.ink_faint)
            .child(EmojiText::rich(("quote", index), rich))
            .into_any_element(),
    }
}

fn render_fields(rows: Vec<Vec<Field>>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (label, value) = (t.ink_faint, t.ink_muted);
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
    let faint = Tokens::get(cx).ink_faint;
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
        .text_size(px(11.5))
        .text_color(faint)
        .children(
            footer
                .icon
                .map(|icon| PictureFrame::new("footer-icon", icon).radius(px(0.))),
        )
        .child(div().min_w_0().truncate().child(EmojiText::new(text)))
}
