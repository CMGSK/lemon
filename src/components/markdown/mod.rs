//! A markdown document drawn block by block: headings, quotes, lists, code
//! boxes, spoilers and tables around its styled text.

mod code_box;
mod copy_button;
mod spoilers;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::server_emotes::GuildEmotes;
use code_box::CodeBox;
use fluxer_client::Media;
use lemon_components::emoji_text::{EmojiText, EmojiUrl, RevealHandler};
use lemon_components::markup::document::{AlertKind, Align, Block, Item};
use lemon_components::markup::{Document, Rich, highlight};
use lemon_theme::tokens::{Radius, Tokens};
use spoilers::Spoilers;

/// Space between a block and the next, in rems.
const BLOCK_GAP: f32 = 0.125;

#[derive(IntoElement)]
pub struct Markdown {
    id: ElementId,
    document: Document,
    /// A message's own text, whose lone paragraph of emoji draws them jumbo.
    message: bool,
    order: Option<u64>,
    media: Option<Media>,
    emotes: Option<Entity<GuildEmotes>>,
}

impl Markdown {
    /// A message's text.
    pub fn message(id: impl Into<ElementId>, document: Document) -> Self {
        Self {
            id: id.into(),
            document,
            message: true,
            order: None,
            media: None,
            emotes: None,
        }
    }

    pub(super) fn custom_emoji(
        mut self,
        media: Option<Media>,
        emotes: Option<Entity<GuildEmotes>>,
    ) -> Self {
        self.media = media;
        self.emotes = emotes;
        self
    }

    /// Text such as an embed's, where emoji stay text-sized.
    pub fn prose(id: impl Into<ElementId>, document: Document) -> Self {
        Self {
            message: false,
            ..Self::message(id, document)
        }
    }

    /// Lets a drag select its text; each block takes the orders after
    /// `order`, so the text reads in order.
    pub fn selectable(mut self, order: u64) -> Self {
        self.order = Some(order);
        self
    }
}

impl RenderOnce for Markdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let spoilers = (self.document.spoilers > 0).then(|| {
            window.use_keyed_state(
                ElementId::NamedChild(Arc::new(self.id.clone()), "spoilers".into()),
                cx,
                |_, _| Spoilers::default(),
            )
        });
        let look = Look::new(Tokens::get(cx), lemon_theme::fonts::code());
        let size = window.text_style().font_size.to_pixels(window.rem_size());
        let mut draw = Draw {
            id: Arc::new(self.id.clone()),
            spoilers,
            order: self.order,
            media: self.media,
            emotes: self.emotes,
            look,
            jumbo: self.message && self.document.paragraph().is_some(),
            next: 0,
            size,
            line_height: window.line_height(),
        };
        v_flex()
            .id(self.id)
            .min_w_0()
            .gap(rems(BLOCK_GAP))
            .children(draw.blocks(&self.document.blocks, cx))
    }
}

/// The theme's colours and shapes a document is drawn in.
#[derive(Clone)]
struct Look {
    ink_faint: Hsla,
    ink_muted: Hsla,
    hairline: Hsla,
    well: Hsla,
    /// What covers a hidden spoiler.
    hidden: Hsla,
    control: Pixels,
    chip: Pixels,
    mono: SharedString,
    /// Each alert kind's colour.
    alerts: [Hsla; 5],
}

impl Look {
    fn new(t: &Tokens, mono: SharedString) -> Self {
        Self {
            ink_faint: t.ink_faint,
            ink_muted: t.ink_muted,
            hairline: t.hairline,
            well: t.well,
            hidden: t.sheet.blend(t.ink_faint),
            control: t.radius(Radius::Control),
            chip: t.radius(Radius::Chip),
            mono,
            alerts: ALERTS.map(|(_, hue, _)| t.tint(hue).1),
        }
    }
}

/// What drawing a document keeps track of as it goes.
struct Draw {
    /// The document's id, under which its code boxes keep their state.
    id: Arc<ElementId>,
    look: Look,
    spoilers: Option<Entity<Spoilers>>,
    order: Option<u64>,
    jumbo: bool,
    media: Option<Media>,
    emotes: Option<Entity<GuildEmotes>>,
    /// The next text's number, for its id and selection order.
    next: usize,
    size: Pixels,
    line_height: Pixels,
}

impl Draw {
    fn blocks(&mut self, blocks: &[Block], cx: &mut App) -> Vec<AnyElement> {
        blocks.iter().map(|block| self.block(block, cx)).collect()
    }

    fn column(&mut self, blocks: &[Block], cx: &mut App) -> Div {
        v_flex()
            .min_w_0()
            .gap(rems(BLOCK_GAP))
            .children(self.blocks(blocks, cx))
    }

    fn block(&mut self, block: &Block, cx: &mut App) -> AnyElement {
        let look = self.look.clone();
        match block {
            Block::Paragraph(rich) => self.text(rich, cx),
            Block::Gap(lines) => div().h(self.line_height * *lines as f32).into_any_element(),
            Block::Heading(level, rich) => {
                let scale = match level {
                    1 => 1.5,
                    2 => 1.3,
                    3 => 1.15,
                    _ => 1.,
                };
                div()
                    .pt(px(4.))
                    .text_size(self.size * scale)
                    .line_height(relative(1.3))
                    .font_weight(FontWeight::BOLD)
                    .child(self.text(rich, cx))
                    .into_any_element()
            }
            Block::Subtext(rich) => div()
                .text_size(self.size * 0.8)
                .text_color(look.ink_faint)
                .child(self.text(rich, cx))
                .into_any_element(),
            Block::Quote(blocks) => self
                .column(blocks, cx)
                .pl_3()
                .border_l_4()
                .border_color(look.hairline)
                .into_any_element(),
            Block::Alert(kind, blocks) => {
                let index = ALERTS
                    .iter()
                    .position(|(alert, ..)| alert == kind)
                    .unwrap_or(0);
                let (color, label) = (look.alerts[index], ALERTS[index].2);
                v_flex()
                    .min_w_0()
                    .gap(rems(BLOCK_GAP))
                    .pl_3()
                    .border_l_4()
                    .border_color(color)
                    .child(
                        div()
                            .text_color(color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .children(self.blocks(blocks, cx))
                    .into_any_element()
            }
            Block::List(items) => v_flex()
                .min_w_0()
                .children(items.iter().map(|item| self.item(item, cx)))
                .into_any_element(),
            Block::Code { language, text } => {
                let rich = highlight::cached(language.as_ref(), text, cx);
                let id =
                    ElementId::NamedChild(self.id.clone(), format!("code-{}", self.next).into());
                CodeBox {
                    id,
                    language: language.clone(),
                    source: text.clone(),
                    code: self.text(&rich, cx),
                    font: look.mono,
                    size: self.size,
                }
                .render(cx)
            }
            Block::Spoiler(index, blocks) => self.spoiler(*index, blocks, cx),
            Block::Table {
                header,
                align,
                rows,
            } => self.table(header, align, rows, cx),
        }
    }

    fn item(&mut self, item: &Item, cx: &mut App) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .min_w(self.size)
                    .text_color(self.look.ink_muted)
                    .child(item.marker.clone()),
            )
            .child(self.column(&item.blocks, cx).flex_1())
            .into_any_element()
    }

    fn spoiler(&mut self, index: usize, blocks: &[Block], cx: &mut App) -> AnyElement {
        let (well, hidden, radius) = (self.look.well, self.look.hidden, self.look.chip);
        let inner = self.column(blocks, cx);
        let Some(spoilers) = self.spoilers.clone() else {
            return inner.into_any_element();
        };
        if spoilers.read(cx).is_shown(index) {
            return inner.px_1().rounded(radius).bg(well).into_any_element();
        }
        div()
            .id(("spoiler", index))
            .rounded(radius)
            .bg(hidden)
            .cursor_pointer()
            .on_click(move |_, _, cx| reveal(&spoilers, index, cx))
            .child(inner.opacity(0.))
            .into_any_element()
    }

    fn table(
        &mut self,
        header: &[Rich],
        align: &[Align],
        rows: &[Vec<Rich>],
        cx: &mut App,
    ) -> AnyElement {
        let look = self.look.clone();
        let mut row = |cells: &[Rich], head: bool, cx: &mut App| {
            div()
                .flex()
                .flex_row()
                .when(head, |this| {
                    this.bg(look.well).font_weight(FontWeight::SEMIBOLD)
                })
                .children(cells.iter().enumerate().map(|(column, cell)| {
                    let cell_div = div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .py_1()
                        .when(column > 0, |this| {
                            this.border_l_1().border_color(look.hairline)
                        });
                    match align.get(column) {
                        Some(Align::Center) => cell_div.text_center(),
                        Some(Align::Right) => cell_div.text_right(),
                        _ => cell_div,
                    }
                    .child(self.text(cell, cx))
                }))
        };
        let mut table = v_flex()
            .my(px(2.))
            .rounded(look.control)
            .border_1()
            .border_color(look.hairline)
            .overflow_hidden()
            .child(row(header, true, cx));
        for cells in rows {
            table = table.child(
                row(cells, false, cx)
                    .border_t_1()
                    .border_color(look.hairline),
            );
        }
        table.into_any_element()
    }

    fn text(&mut self, rich: &Rich, cx: &mut App) -> AnyElement {
        let index = self.next;
        self.next += 1;
        let rich = match &self.spoilers {
            Some(spoilers) => spoilers.update(cx, |spoilers, _| spoilers.apply(rich)),
            None => rich.clone(),
        };
        let mut rich = rich;
        if let Some(emotes) = &self.emotes
            && rich.spans.iter().any(|span| {
                matches!(
                    span.kind,
                    lemon_components::markup::SpanKind::CustomEmoji { id: None, .. }
                )
            })
        {
            for span in Arc::make_mut(&mut rich.spans) {
                if let lemon_components::markup::SpanKind::CustomEmoji { id, animated } =
                    &mut span.kind
                    && id.is_none()
                    && let Some(emoji) = emotes.read(cx).emojis.iter().find(|emoji| {
                        emoji.name == rich.text[span.range.start + 1..span.range.end - 1]
                    })
                {
                    *id = emoji.id.parse().ok();
                    *animated = emoji.animated;
                }
            }
        }
        let mut text = match self.jumbo {
            true => EmojiText::message(("text", index), rich),
            false => EmojiText::rich(("text", index), rich),
        };
        text = text.custom_emoji(self.media.clone().map(|media| -> EmojiUrl {
            Rc::new(move |id, animated, pixels| {
                media.emoji_image(&id.to_string(), animated, pixels).into()
            })
        }));
        if let Some(order) = self.order {
            text = text.selectable(order.saturating_add(index as u64));
        }
        if let Some(spoilers) = self.spoilers.clone() {
            let handler: RevealHandler = Rc::new(move |index, _, cx| reveal(&spoilers, index, cx));
            text = text.on_reveal(handler);
        }
        text.into_any_element()
    }
}

fn reveal(spoilers: &Entity<Spoilers>, index: usize, cx: &mut App) {
    spoilers.update(cx, |spoilers, cx| {
        if spoilers.reveal(index) {
            cx.notify();
        }
    });
}

/// Each alert kind's hue and title.
const ALERTS: [(AlertKind, f32, &str); 5] = [
    (AlertKind::Note, 210., "Note"),
    (AlertKind::Tip, 140., "Tip"),
    (AlertKind::Important, 280., "Important"),
    (AlertKind::Warning, 40., "Warning"),
    (AlertKind::Caution, 0., "Caution"),
];
