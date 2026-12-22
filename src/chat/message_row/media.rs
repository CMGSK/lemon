use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::MessageRow;
use crate::chat::clip::Clip;
use crate::chat::clip_frame::ClipFrame;
use crate::chat::embed::EmbedView;
use crate::chat::embed_card::EmbedCard;
use crate::chat::picture::Picture;
use crate::chat::picture_frame::PictureFrame;
use crate::chat::timeline::Attachment;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

type FrameId = (&'static str, usize);

impl MessageRow {
    pub(super) fn render_attachments(&self, cx: &App) -> Option<Div> {
        let attachments = self.attachments.iter().enumerate();
        stack(attachments.map(|(index, attachment)| {
            let id = ("attachment", index);
            match attachment {
                Attachment::Image(picture) => self.render_picture(id, picture),
                Attachment::Clip(clip) => self.render_clip(id, clip).into_any_element(),
                Attachment::File { name, size, url } => {
                    render_file(index, name.clone(), size.clone(), url.clone(), cx)
                }
            }
        }))
    }

    pub(super) fn render_embeds(&self) -> Option<Div> {
        let embeds = self.embeds.iter().enumerate();
        let stack = stack(embeds.map(|(index, embed)| {
            let id = ("embed", index);
            match embed {
                EmbedView::Media(picture) => self.render_picture(id, picture),
                EmbedView::Clip(clip) => self
                    .render_clip(id, clip)
                    .playing(self.playing)
                    .into_any_element(),
                EmbedView::Card(card) => EmbedCard::new(id, card.clone(), self.actions.clone())
                    .playing(self.playing)
                    .on_preview(self.on_image_preview.clone())
                    .into_any_element(),
            }
        }))?;
        Some(stack.w_full())
    }

    fn render_picture(&self, id: FrameId, picture: &Picture) -> AnyElement {
        PictureFrame::new(id, picture.clone())
            .playing(self.playing)
            .on_preview(self.on_image_preview.clone())
            .with_message_menu(self.actions.clone())
            .into_any_element()
    }

    fn render_clip(&self, id: FrameId, clip: &Clip) -> ClipFrame {
        ClipFrame::new(id, clip.clone()).on_preview(self.on_image_preview.clone())
    }
}

fn stack(items: impl ExactSizeIterator<Item = AnyElement>) -> Option<Div> {
    (items.len() > 0).then(|| v_flex().gap_1().py_1().items_start().children(items))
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
