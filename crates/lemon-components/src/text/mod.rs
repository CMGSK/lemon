#[cfg(test)]
mod bench;
mod copied;
mod highlights;
mod layout;
mod link_color;
mod paint;
mod pill;
mod selectable;

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::emoji::{self, Segment};
use crate::markup::{Rich, Span, SpanKind};
use highlights::{Styles, highlights};
use layout::{EmojiLayout, SPACE_STRS, SPACES, Sizing, TextMetrics, push_placeholder};
use lemon_theme::tokens::Tokens;
use link_color::link_color;
use paint::{Draw, Placed, paint};
use pill::{Pill, PillColors};
use selectable::Selectable;
pub use selectable::copy_when_unfocused;

/// Cap on cached `(Font, font_size)` metrics entries; apps use ~4–8 distinct styles.
const MAX_FONT_METRICS: usize = 64;

/// Entries per generation in the two-generation prepared layout cache (max 1024).
const PREPARED_GENERATION_LIMIT: usize = 512;

/// Text with unicode emoji drawn as Fluxer draws them. Each emoji becomes
/// fixed-width spaces the text wraps and truncates around, with the emoji
/// painted over them.
#[derive(IntoElement)]
pub struct EmojiText {
    id: Option<ElementId>,
    rich: Rich,
    emoji_url: Option<EmojiUrl>,
    kind: Kind,
    /// Where the text sits among the window's selectable text, if it can be selected.
    order: Option<u64>,
    on_reveal: Option<RevealHandler>,
}

/// Shows the spoiler of the given index when its hidden text is clicked.
pub type RevealHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The address of a custom emoji image: its id, whether it plays, and how many
/// pixels across.
pub type EmojiUrl = Rc<dyn Fn(u64, bool, u32) -> SharedString>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// Emoji from the color emoji font at the text size.
    Name,
    /// Larger emoji images, jumbo when the text is only emoji.
    Message,
    /// Larger emoji images, never jumbo.
    Prose,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FontMetricsKey {
    font: Font,
    font_size_bits: u32,
}

#[derive(Clone, Copy)]
struct CachedFontMetrics {
    ascent: f32,
    descent: f32,
    spaces: [(char, f32); 6],
}

#[derive(Default)]
struct FontMetricsCache {
    entries: HashMap<FontMetricsKey, CachedFontMetrics>,
}

impl Global for FontMetricsCache {}

#[derive(Clone, PartialEq, Eq, Hash)]
struct PreparedKey {
    source: SharedString,
    kind: Kind,
    family: SharedString,
    weight_bits: u32,
    font_style: FontStyle,
    font_size_bits: u32,
    line_height_bits: u32,
    rem_bits: u32,
    /// Non-zero only for `Kind::Name`, so system-glyph loads invalidate name
    /// layouts without invalidating message/prose SVG layouts.
    glyph_epoch: u64,
}

struct SpanMetadata {
    pills: Arc<[Pill]>,
    links: Arc<[Range<usize>]>,
    urls: Arc<[SharedString]>,
    /// Inline code, in the mono face.
    mono: Arc<[(Range<usize>, SharedString)]>,
    /// Hidden spoilers and their indices.
    spoilers: Arc<[(Range<usize>, usize)]>,
    highlights_dark: bool,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

struct Prepared {
    source_spans: Arc<[Span]>,
    content: SharedString,
    placed: Arc<[Placed]>,
    layout: Option<EmojiLayout>,
    sizing: Sizing,
    spans: Arc<[Span]>,
    meta: SpanMetadata,
}

/// Cache for span-only (no-emoji) `Rich` messages keyed by `Arc<[Span]>`
/// pointer identity (keeping a strong `Arc` ref to prevent ABA reuse).
#[derive(Default)]
struct SpanOnlyCache {
    current: HashMap<usize, (Arc<[Span]>, Arc<SpanMetadata>)>,
    previous: HashMap<usize, (Arc<[Span]>, Arc<SpanMetadata>)>,
}

impl Global for SpanOnlyCache {}

impl SpanOnlyCache {
    fn get(&mut self, spans: &Arc<[Span]>, is_dark: bool) -> Option<Arc<SpanMetadata>> {
        let ptr = Arc::as_ptr(spans) as *const () as usize;
        if let Some((cached_spans, meta)) = self.current.get(&ptr)
            && Arc::ptr_eq(cached_spans, spans)
            && meta.highlights_dark == is_dark
        {
            return Some(meta.clone());
        }
        if let Some((cached_spans, meta)) = self.previous.get(&ptr)
            && Arc::ptr_eq(cached_spans, spans)
            && meta.highlights_dark == is_dark
        {
            let entry = (cached_spans.clone(), meta.clone());
            let meta = entry.1.clone();
            self.insert(ptr, entry.0, entry.1);
            return Some(meta);
        }
        None
    }

    fn insert(&mut self, ptr: usize, spans: Arc<[Span]>, meta: Arc<SpanMetadata>) {
        if self.current.len() >= PREPARED_GENERATION_LIMIT && !self.current.contains_key(&ptr) {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(ptr, (spans, meta));
    }
}

/// Two-generation bounded cache for expanded emoji layouts: O(1) lookup and
/// insert while keeping the active viewport warm.
#[derive(Default)]
struct PreparedCache {
    current: HashMap<PreparedKey, Arc<Prepared>>,
    previous: HashMap<PreparedKey, Arc<Prepared>>,
}

impl Global for PreparedCache {}

impl PreparedCache {
    fn get(
        &mut self,
        key: &PreparedKey,
        spans: &Arc<[Span]>,
        is_dark: bool,
    ) -> Option<Arc<Prepared>> {
        if let Some(entry) = self.current.get(key) {
            return (spans_match(&entry.source_spans, spans)
                && (entry.spans.is_empty() || entry.meta.highlights_dark == is_dark))
                .then(|| entry.clone());
        }
        if let Some(entry) = self.previous.get(key)
            && spans_match(&entry.source_spans, spans)
            && (entry.spans.is_empty() || entry.meta.highlights_dark == is_dark)
        {
            let entry = entry.clone();
            self.insert(key.clone(), entry.clone());
            return Some(entry);
        }
        None
    }

    fn insert(&mut self, key: PreparedKey, entry: Arc<Prepared>) {
        if self.current.len() >= PREPARED_GENERATION_LIMIT && !self.current.contains_key(&key) {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(key, entry);
    }
}

#[inline]
fn spans_match(a: &Arc<[Span]>, b: &Arc<[Span]>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl EmojiText {
    /// Plain text such as channel and user names.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            rich: Rich::plain(text),
            emoji_url: None,
            kind: Kind::Name,
            order: None,
            on_reveal: None,
        }
    }

    /// Message content, with its mentions as pills and links to click.
    pub fn message(id: impl Into<ElementId>, rich: Rich) -> Self {
        Self {
            id: Some(id.into()),
            rich,
            emoji_url: None,
            kind: Kind::Message,
            order: None,
            on_reveal: None,
        }
    }

    /// Formatted text such as an embed's, where emoji stay text-sized.
    pub fn rich(id: impl Into<ElementId>, rich: Rich) -> Self {
        Self {
            id: Some(id.into()),
            rich,
            emoji_url: None,
            kind: Kind::Prose,
            order: None,
            on_reveal: None,
        }
    }

    /// Draws custom emoji from the images `url` names. Without it they stay text.
    pub fn custom_emoji(mut self, url: Option<EmojiUrl>) -> Self {
        self.emoji_url = url;
        self
    }

    /// Lets a drag select the text, with the window's other selectable text
    /// whose `order` falls between where it starts and ends.
    pub fn selectable(mut self, order: u64) -> Self {
        self.order = Some(order);
        self
    }

    /// Lets a click on a hidden spoiler show it.
    pub fn on_reveal(mut self, handler: RevealHandler) -> Self {
        self.on_reveal = Some(handler);
        self
    }
}

impl RenderOnce for EmojiText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Rich {
            text: source,
            spans,
        } = self.rich;
        let selection = self.id.clone().zip(self.order);

        // Zero-allocation fast path for ASCII, mention padding, Latin, Cyrillic,
        // Arabic, and CJK text without emoji trigger characters.
        let custom = self.emoji_url.is_some()
            && spans
                .iter()
                .any(|span| matches!(span.kind, SpanKind::CustomEmoji { id: Some(_), .. }));
        if !custom && !emoji::may_contain_emoji(&source) {
            if spans.is_empty() && selection.is_none() {
                return source.into_any_element();
            }
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let is_dark = PillColors::is_dark(cx);
            let meta = cx
                .default_global::<SpanOnlyCache>()
                .get(&spans, is_dark)
                .unwrap_or_else(|| {
                    let meta = Arc::new(extract_span_metadata(&spans, cx));
                    let ptr = Arc::as_ptr(&spans) as *const () as usize;
                    cx.default_global::<SpanOnlyCache>()
                        .insert(ptr, spans.clone(), meta.clone());
                    meta
                });
            return render_prepared(
                self.id,
                source,
                Arc::default(),
                None,
                Sizing::Text,
                &meta,
                selection,
                self.on_reveal,
                None,
                font_size,
                window,
                cx,
            );
        }

        let style = window.text_style();
        let rem = window.rem_size();
        let font_size = style.font_size.to_pixels(rem);
        let line_height = window.line_height();
        let glyph_epoch = match self.kind {
            Kind::Name => emoji::metrics_epoch(cx),
            Kind::Message | Kind::Prose => 0,
        };
        let is_dark = if spans.is_empty() {
            false
        } else {
            PillColors::is_dark(cx)
        };
        let key = PreparedKey {
            source: source.clone(),
            kind: self.kind,
            family: style.font_family.clone(),
            weight_bits: style.font_weight.0.to_bits(),
            font_style: style.font_style,
            font_size_bits: font_size.as_f32().to_bits(),
            line_height_bits: line_height.as_f32().to_bits(),
            rem_bits: rem.as_f32().to_bits(),
            glyph_epoch,
        };

        let prepared = cx
            .default_global::<PreparedCache>()
            .get(&key, &spans, is_dark)
            .unwrap_or_else(|| {
                let prepared = Arc::new(prepare(
                    self.kind,
                    source,
                    spans,
                    custom,
                    &style,
                    font_size,
                    line_height,
                    rem,
                    window,
                    cx,
                ));
                cx.default_global::<PreparedCache>()
                    .insert(key, prepared.clone());
                prepared
            });

        if prepared.placed.is_empty() && prepared.spans.is_empty() && selection.is_none() {
            return prepared.content.clone().into_any_element();
        }

        render_prepared(
            self.id,
            prepared.content.clone(),
            prepared.placed.clone(),
            prepared.layout,
            prepared.sizing,
            &prepared.meta,
            selection,
            self.on_reveal,
            self.emoji_url.as_ref(),
            font_size,
            window,
            cx,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    kind: Kind,
    source: SharedString,
    spans: Arc<[Span]>,
    custom: bool,
    style: &TextStyle,
    font_size: Pixels,
    line_height: Pixels,
    rem: Pixels,
    window: &Window,
    cx: &mut App,
) -> Prepared {
    let images = kind != Kind::Name;
    let segments = match (images, custom) {
        (true, true) => {
            let mut segments = Vec::new();
            let mut start = 0;
            for span in spans
                .iter()
                .filter(|span| matches!(span.kind, SpanKind::CustomEmoji { id: Some(_), .. }))
            {
                segments.extend(emoji::message_segments(&source[start..span.range.start]));
                segments.push(Segment::Emoji(&source[span.range.clone()]));
                start = span.range.end;
            }
            segments.extend(emoji::message_segments(&source[start..]));
            segments
        }
        (true, false) => emoji::message_segments(&source),
        (false, _) => emoji::segments(&source),
    };
    let has_emoji = segments.iter().any(|s| matches!(s, Segment::Emoji(_)));
    if !has_emoji {
        let meta = extract_span_metadata(&spans, cx);
        return Prepared {
            source_spans: spans.clone(),
            content: source,
            placed: Arc::default(),
            layout: None,
            sizing: Sizing::Text,
            spans,
            meta,
        };
    }

    let sizing = match kind {
        Kind::Name => Sizing::Text,
        Kind::Message => Sizing::message(&segments),
        Kind::Prose => Sizing::Message,
    };
    let cached_font = font_metrics(style, font_size, window, cx);
    let metrics = TextMetrics {
        font_size: font_size.as_f32(),
        line_height: line_height.as_f32(),
        ascent: cached_font.ascent,
        descent: cached_font.descent,
        rem: rem.as_f32(),
    };
    let layout = EmojiLayout::new(sizing, &metrics);
    let em_px = layout.size * window.scale_factor();

    let mut text = String::with_capacity(source.len());
    let mut placed = Vec::new();
    let mut starts = if spans.is_empty() {
        Vec::new()
    } else {
        Vec::with_capacity(segments.len() + 1)
    };
    let mut index = 0;
    let mut custom_spans = spans
        .iter()
        .filter_map(|span| match span.kind {
            SpanKind::CustomEmoji {
                id: Some(id),
                animated,
            } if custom => Some((span.range.start, id, animated)),
            _ => None,
        })
        .peekable();
    for segment in segments {
        let custom = custom_spans.next_if(|(start, _, _)| *start == index);

        if !spans.is_empty() {
            // Where the segment starts in the source and in the text, and
            // whether spaces stand in for it.
            starts.push((index, text.len(), false));
        }
        index += match segment {
            Segment::Text(text) | Segment::Emoji(text) => text.len(),
        };
        let emoji = match segment {
            Segment::Text(plain) => {
                text.push_str(plain);
                continue;
            }
            Segment::Emoji(emoji) => emoji,
        };
        let draw = match images {
            true => custom.map_or(Draw::Image, |(_, id, animated)| Draw::Custom {
                id,
                animated,
            }),
            false => match emoji::metrics_for_size(emoji, em_px, cx) {
                Some(metrics) => Draw::Glyph(metrics),
                None => {
                    text.push_str(emoji);
                    continue;
                }
            },
        };
        let width = match draw {
            Draw::Glyph(metrics) => metrics.advance * layout.size,
            Draw::Image | Draw::Custom { .. } => layout.size,
        };
        let start = text.len();
        let Some(last_space) = push_placeholder(&mut text, width, &cached_font.spaces) else {
            text.push_str(emoji);
            continue;
        };
        if let Some(segment) = starts.last_mut() {
            segment.2 = true;
        }
        placed.push(Placed {
            emoji: emoji.to_owned().into(),
            draw,
            start,
            last: text.len() - last_space.len_utf8(),
        });
    }

    if placed.is_empty() {
        let meta = extract_span_metadata(&spans, cx);
        return Prepared {
            source_spans: spans.clone(),
            content: source,
            placed: Arc::default(),
            layout: None,
            sizing,
            spans,
            meta,
        };
    }

    let remapped_spans: Arc<[Span]> = if spans.is_empty() {
        Arc::default()
    } else {
        // So a span that ends with the text's last emoji ends after it.
        starts.push((index, text.len(), false));

        // An offset inside an emoji the spaces stand in for, as where a
        // skin tone follows a bold base, moves past the spaces.
        let moved = |index: usize| {
            let segment = starts.partition_point(|&(source, _, _)| source <= index);
            let (source, start, replaced) = starts[segment.saturating_sub(1)];
            match replaced && index > source {
                true => starts[segment].1,
                false => start + (index - source),
            }
        };
        spans
            .iter()
            .map(|span| Span {
                range: moved(span.range.start)..moved(span.range.end),
                kind: span.kind.clone(),
            })
            .collect()
    };
    let meta = extract_span_metadata(&remapped_spans, cx);
    Prepared {
        source_spans: spans,
        content: text.into(),
        placed: placed.into(),
        layout: Some(layout),
        sizing,
        spans: remapped_spans,
        meta,
    }
}

fn extract_span_metadata(spans: &[Span], cx: &App) -> SpanMetadata {
    if spans.is_empty() {
        return SpanMetadata {
            pills: Arc::default(),
            links: Arc::default(),
            urls: Arc::default(),
            mono: Arc::default(),
            spoilers: Arc::default(),
            highlights_dark: false,
            highlights: Vec::new(),
        };
    }
    let mut pills = Vec::new();
    let mut links = Vec::new();
    let mut urls = Vec::new();
    let mut mono = Vec::new();
    let spoilers: Vec<_> = spans
        .iter()
        .filter_map(|span| match span.kind {
            SpanKind::Spoiler {
                index,
                shown: false,
            } => Some((span.range.clone(), index)),
            _ => None,
        })
        .collect();
    let hidden = |range: &Range<usize>| {
        spoilers
            .iter()
            .any(|(spoiler, _)| spoiler.start <= range.start && range.end <= spoiler.end)
    };
    let family = lemon_theme::fonts::code();

    let is_dark = PillColors::is_dark(cx);
    let colors = PillColors::new(cx);

    for span in spans {
        match &span.kind {
            SpanKind::Mention(_) if hidden(&span.range) => {}
            SpanKind::Mention(color) => pills.push(Pill {
                range: span.range.clone(),
                colors: match color {
                    Some(c) => PillColors::for_role(*c, is_dark),
                    None => colors,
                },
            }),
            SpanKind::Link(url) => {
                links.push(span.range.clone());
                urls.push(url.clone());
            }
            SpanKind::Code => mono.push((span.range.clone(), family.clone())),
            SpanKind::Bold
            | SpanKind::Italic
            | SpanKind::Underline
            | SpanKind::Strike
            | SpanKind::Spoiler { .. }
            | SpanKind::CustomEmoji { .. }
            | SpanKind::Timestamp
            | SpanKind::Color(_) => {}
        }
    }
    let link_color = link_color(cx);
    let t = Tokens::get(cx);
    let well = HighlightStyle {
        background_color: Some(t.well),
        ..Default::default()
    };
    let styles = Styles {
        mention: HighlightStyle {
            color: Some(colors.text),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        },
        link: HighlightStyle {
            color: Some(link_color),
            ..Default::default()
        },
        code: well,
        timestamp: well,
        shown: well,
        hidden: t.sheet.blend(t.ink_faint),
    };
    SpanMetadata {
        pills: pills.into(),
        links: links.into(),
        urls: urls.into(),
        mono: mono.into(),
        spoilers: spoilers.into(),
        highlights_dark: is_dark,
        highlights: highlights(spans, &styles),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_prepared(
    id: Option<ElementId>,
    content: SharedString,
    placed: Arc<[Placed]>,
    layout: Option<EmojiLayout>,
    sizing: Sizing,
    meta: &SpanMetadata,
    selection: Option<(ElementId, u64)>,
    on_reveal: Option<RevealHandler>,
    emoji_url: Option<&EmojiUrl>,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let image_id = id.clone();
    let order = selection.as_ref().map(|(_, order)| *order);
    let clickable = id.filter(|_| !meta.links.is_empty() || !meta.spoilers.is_empty());
    let id_with_links = clickable.clone().filter(|_| !meta.links.is_empty());
    let id_arc = id_with_links.as_ref().map(|id| Arc::new(id.clone()));

    let mut text = StyledText::new(content.clone());
    if !meta.highlights.is_empty() {
        text = text.with_highlights(meta.highlights.clone());
    }
    if !meta.mono.is_empty() {
        text = text.with_font_family_overrides(meta.mono.iter().cloned());
    }

    let text_layout = text.layout().clone();
    let link_hover = id_arc.as_ref().map(|id_arc| {
        let key = ElementId::NamedChild(id_arc.clone(), "hovered-link".into());
        let color = link_color(cx);
        // Retain the leaf view in element state without subscribing the
        // enclosing view (e.g. `ChannelView`), so hovering a URL never
        // re-renders the message list or re-shapes the paragraph.
        let entity = window.with_global_id(key, |global_id, window| {
            window.with_element_state(global_id, |state: Option<Entity<LinkHover>>, _| {
                let entity = state.unwrap_or_else(|| {
                    cx.new(|_| LinkHover {
                        hovered: None,
                        layout: text_layout.clone(),
                        links: meta.links.clone(),
                        color,
                    })
                });
                (entity.clone(), entity)
            })
        });
        entity.update(cx, |state, _| {
            state.layout = text_layout.clone();
            state.links = meta.links.clone();
            state.color = color;
            if state.hovered.is_some_and(|i| i >= state.links.len()) {
                state.hovered = None;
            }
        });
        entity
    });

    // Hidden spoilers come first, so a click on a link inside one shows it.
    let text = match clickable {
        None => text.into_any_element(),
        Some(id) => {
            let spoilers = meta.spoilers.clone();
            let urls = meta.urls.clone();
            let ranges = spoilers
                .iter()
                .map(|(range, _)| range.clone())
                .chain(meta.links.iter().cloned())
                .collect();
            let text = InteractiveText::new(id, text).on_click(ranges, move |index, window, cx| {
                match spoilers.get(index) {
                    Some(&(_, spoiler)) => {
                        if let Some(reveal) = &on_reveal {
                            reveal(spoiler, window, cx);
                        }
                    }
                    None => cx.open_url(&urls[index - spoilers.len()]),
                }
            });
            match id_arc.zip(link_hover.clone()) {
                // InteractiveText reports hovers only while the pointer is over
                // it, never the exit, so the wrapper tracks the link instead.
                Some((id_arc, hovered)) => {
                    let (ranges, layout, left) =
                        (meta.links.clone(), text_layout.clone(), hovered.clone());
                    div()
                        .id(ElementId::NamedChild(id_arc, "links".into()))
                        .on_mouse_move(move |event, _, cx| {
                            hover_link(&hovered, link_at(&ranges, &layout, event.position), cx);
                        })
                        .on_hover(move |hovering, _, cx| {
                            if !hovering {
                                hover_link(&left, None, cx);
                            }
                        })
                        .child(text)
                        .into_any_element()
                }
                None => text.into_any_element(),
            }
        }
    };
    let text = match selection {
        Some((id, order)) => Selectable::new(
            ElementId::NamedChild(Arc::new(id), "selection".into()),
            order,
            content.clone(),
            text_layout.clone(),
            placed.clone(),
            text,
        )
        .into_any_element(),
        None => text,
    };

    // Emoji in a hidden spoiler stay unpainted, as its text does.
    let placed: Arc<[Placed]> = match meta.spoilers.is_empty() {
        true => placed,
        false => placed
            .iter()
            .filter(|emoji| {
                !meta
                    .spoilers
                    .iter()
                    .any(|(range, _)| range.contains(&emoji.start))
            })
            .cloned()
            .collect(),
    };
    let custom_images = emoji_url
        .map(|emoji_url| {
            placed
                .iter()
                .filter_map(|emoji| {
                    let Draw::Custom { id, animated } = emoji.draw else {
                        return None;
                    };
                    let animated = animated && !cx.reduce_motion();
                    let url =
                        emoji_url(id, animated, if sizing == Sizing::Jumbo { 128 } else { 64 });
                    let image = if animated {
                        let key = ElementId::NamedChild(
                            Arc::new(image_id.clone().unwrap_or_else(|| "emoji".into())),
                            format!("custom-{}-{}", order.unwrap_or_default(), emoji.start).into(),
                        );
                        crate::picture::frame(key, &url, window, cx)
                    } else {
                        window.use_asset::<ImgResourceLoader>(&Resource::Uri(url.into()), cx)
                    };
                    image.and_then(Result::ok).map(|image| (emoji.start, image))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let has_pills = !meta.pills.is_empty();
    let needs_canvas = has_pills || !placed.is_empty();
    let grow_line = layout.filter(|_| sizing != Sizing::Text && !placed.is_empty());
    if !needs_canvas && grow_line.is_none() && link_hover.is_none() {
        return text;
    }

    let pills = if has_pills {
        Some((meta.pills.clone(), content))
    } else {
        None
    };

    div()
        .relative()
        .when_some(grow_line, |this, layout| {
            this.line_height(px(layout.line_height))
                .mt(px(-layout.lift))
                .mb(px(layout.lift))
        })
        .when(needs_canvas, |this| {
            this.child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        if let Some((pills, content)) = &pills {
                            pill::paint(&text_layout, content, pills, font_size, window);
                        }
                        if let Some(layout) = layout {
                            paint(&text_layout, &placed, &custom_images, layout, window, cx);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        })
        .child(text)
        .children(link_hover)
        .into_any_element()
}

/// Cached `(Font, font_size)` ascent, descent, and space widths; avoids calling
/// `resolve_font` and `6 × shape_line` on every emoji-containing element.
fn font_metrics(
    style: &TextStyle,
    font_size: Pixels,
    window: &Window,
    cx: &mut App,
) -> CachedFontMetrics {
    let key = FontMetricsKey {
        font: style.font(),
        font_size_bits: font_size.as_f32().to_bits(),
    };
    if let Some(&cached) = cx.default_global::<FontMetricsCache>().entries.get(&key) {
        return cached;
    }
    let text_system = window.text_system();
    let font = text_system.resolve_font(&key.font);
    let ascent = text_system.ascent(font, font_size).as_f32();
    let descent = -text_system.descent(font, font_size).as_f32();
    let mut spaces = [(' ', 0.0f32); 6];
    for (slot, (space, space_str)) in spaces.iter_mut().zip(SPACES.into_iter().zip(SPACE_STRS)) {
        let run = style.to_run(space_str.len());
        let line = text_system.shape_line(space_str.into(), font_size, &[run], None);
        *slot = (space, line.width.as_f32());
    }
    let entry = CachedFontMetrics {
        ascent,
        descent,
        spaces,
    };
    let cache = cx.default_global::<FontMetricsCache>();
    if cache.entries.len() >= MAX_FONT_METRICS {
        cache.entries.clear();
    }
    cache.entries.insert(key, entry);
    entry
}

/// Isolated leaf view that paints the hovered link's underline and pointer
/// cursor without re-rendering the enclosing view or re-shaping text.
struct LinkHover {
    hovered: Option<usize>,
    layout: TextLayout,
    links: Arc<[Range<usize>]>,
    color: Hsla,
}

impl Render for LinkHover {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Some(range) = self.hovered.and_then(|i| self.links.get(i)).cloned() else {
            return Empty.into_any_element();
        };
        let layout = self.layout.clone();
        let color = self.color;
        div()
            .absolute()
            .inset_0()
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, _| paint_link_underline(&layout, &range, color, window),
                )
                .size_full(),
            )
            .into_any_element()
    }
}

fn paint_link_underline(
    layout: &TextLayout,
    range: &Range<usize>,
    color: Hsla,
    window: &mut Window,
) {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    let line_height = layout.line_height();
    let baseline = layout.line_layout_for_index(range.start).map_or_else(
        || line_height * 0.8,
        |line| {
            let line = &line.unwrapped_layout;
            (line_height - line.ascent - line.descent) / 2.0 + line.ascent
        },
    );
    let offset = baseline + px(1.5);
    let thickness = px(1.);
    let bounds = layout.bounds();
    let mut draw_line = |left: Pixels, right: Pixels, top: Pixels| {
        if right > left {
            let y = window.pixel_snap(top + offset);
            window.paint_quad(fill(
                Bounds::new(point(left, y), size(right - left, thickness)),
                color,
            ));
        }
    };
    if start.y == end.y {
        draw_line(start.x, end.x, start.y);
        return;
    }
    draw_line(start.x, bounds.right(), start.y);
    let mut y = start.y + line_height;
    while y + line_height * 0.5 < end.y {
        draw_line(bounds.left(), bounds.right(), y);
        y += line_height;
    }
    draw_line(bounds.left(), end.x, end.y);
}

/// Underlines `link`, or none, re-rendering only the leaf `LinkHover` view.
/// The link under `position`, by its index in `ranges`.
fn link_at(ranges: &[Range<usize>], layout: &TextLayout, position: Point<Pixels>) -> Option<usize> {
    let index = layout.index_for_position(position).ok()?;
    let i = ranges.partition_point(|range| range.end <= index);
    ranges
        .get(i)
        .filter(|range| range.contains(&index))
        .map(|_| i)
}

fn hover_link(hovered: &Entity<LinkHover>, link: Option<usize>, cx: &mut App) {
    hovered.update(cx, |hovered, cx| {
        if hovered.hovered != link {
            hovered.hovered = link;
            cx.notify();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{FontStyle, FontWeight, SharedString};

    use super::{
        Kind, PREPARED_GENERATION_LIMIT, Prepared, PreparedCache, PreparedKey, Sizing, SpanMetadata,
    };
    use crate::markup::{Span, SpanKind};

    fn key(source: &str, glyph_epoch: u64) -> PreparedKey {
        PreparedKey {
            source: SharedString::from(source.to_owned()),
            kind: Kind::Name,
            family: SharedString::from("IBM Plex Sans"),
            weight_bits: FontWeight::NORMAL.0.to_bits(),
            font_style: FontStyle::Normal,
            font_size_bits: 16.0f32.to_bits(),
            line_height_bits: 22.0f32.to_bits(),
            rem_bits: 16.0f32.to_bits(),
            glyph_epoch,
        }
    }

    fn prepared(content: &str, spans: Arc<[Span]>) -> Arc<Prepared> {
        Arc::new(Prepared {
            source_spans: spans.clone(),
            content: SharedString::from(content.to_owned()),
            placed: Arc::default(),
            layout: None,
            sizing: Sizing::Text,
            spans,
            meta: SpanMetadata {
                pills: Arc::default(),
                links: Arc::default(),
                urls: Arc::default(),
                mono: Arc::default(),
                spoilers: Arc::default(),
                highlights_dark: true,
                highlights: Vec::new(),
            },
        })
    }

    #[test]
    fn prepared_cache_hits_promotes_and_respects_spans_and_epoch() {
        let mut cache = PreparedCache::default();
        let spans_a: Arc<[Span]> = Arc::from([Span {
            range: 0..4,
            kind: SpanKind::Bold,
        }]);
        let spans_b: Arc<[Span]> = Arc::from([Span {
            range: 0..4,
            kind: SpanKind::Italic,
        }]);

        let k0 = key("😳general", 1);
        cache.insert(k0.clone(), prepared("out0", spans_a.clone()));
        assert!(cache.get(&k0, &spans_a, true).is_some());
        assert!(cache.get(&k0, &spans_a, false).is_none());
        assert!(cache.get(&k0, &spans_b, true).is_none());
        assert!(cache.get(&key("😳general", 2), &spans_a, true).is_none());

        // Fill the current generation to rotate `k0` into `previous`.
        for i in 0..PREPARED_GENERATION_LIMIT {
            cache.insert(key(&format!("chan-{i}"), 1), prepared("x", Arc::default()));
        }
        assert!(cache.previous.contains_key(&k0));
        // Accessing `k0` promotes it back into `current`.
        assert!(cache.get(&k0, &spans_a, true).is_some());
        assert!(cache.current.contains_key(&k0));
    }
}
