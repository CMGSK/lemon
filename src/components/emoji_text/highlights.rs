use std::ops::Range;

use gpui_kit::{FontStyle, FontWeight, HighlightStyle, Hsla, UnderlineStyle, px};

use crate::markup::{Span, SpanKind};

/// The styles that depend on the theme.
pub struct Styles {
    pub mention: HighlightStyle,
    pub link: HighlightStyle,
}

/// gpui wants highlights that never overlap, but a link can sit in bold
/// text, so each stretch gets every style that covers it.
pub fn highlights(spans: &[Span], styles: &Styles) -> Vec<(Range<usize>, HighlightStyle)> {
    // Mentions and links never nest, so most text needs no combining.
    if spans
        .windows(2)
        .all(|pair| pair[0].range.end <= pair[1].range.start)
    {
        return spans
            .iter()
            .filter(|span| !span.range.is_empty())
            .map(|span| (span.range.clone(), style(&span.kind, styles)))
            .collect();
    }
    let mut cuts: Vec<usize> = spans
        .iter()
        .flat_map(|span| [span.range.start, span.range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|cut| {
            let stretch = cut[0]..cut[1];
            spans
                .iter()
                .filter(|span| span.range.start <= stretch.start && stretch.end <= span.range.end)
                .map(|span| style(&span.kind, styles))
                .reduce(HighlightStyle::highlight)
                .map(|style| (stretch, style))
        })
        .collect()
}

/// Underlines the stretches of one link, the way a hovered link looks.
pub fn underline(
    highlights: &mut [(Range<usize>, HighlightStyle)],
    link: &Range<usize>,
    color: Hsla,
) {
    for (stretch, style) in highlights {
        if link.start <= stretch.start && stretch.end <= link.end {
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: false,
            });
        }
    }
}

fn style(kind: &SpanKind, styles: &Styles) -> HighlightStyle {
    match kind {
        SpanKind::Mention => styles.mention,
        SpanKind::Link(_) => styles.link,
        SpanKind::Bold => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        },
        SpanKind::Italic => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{hsla, red};

    use super::*;

    #[test]
    fn a_link_in_bold_is_bold_and_link_colored() {
        let link = HighlightStyle {
            color: Some(red()),
            ..Default::default()
        };
        let styles = Styles {
            mention: HighlightStyle {
                color: Some(hsla(0.5, 1., 0.5, 1.)),
                ..Default::default()
            },
            link,
        };
        let bold = style(&SpanKind::Bold, &styles);
        let spans = [
            Span {
                range: 0..10,
                kind: SpanKind::Bold,
            },
            Span {
                range: 2..4,
                kind: SpanKind::Link("https://a.test".into()),
            },
            Span {
                range: 12..14,
                kind: SpanKind::Italic,
            },
        ];

        assert_eq!(
            highlights(&spans, &styles),
            [
                (0..2, bold),
                (2..4, bold.highlight(link)),
                (4..10, bold),
                (12..14, style(&SpanKind::Italic, &styles)),
            ]
        );
    }

    #[test]
    fn spans_apart_keep_their_own_styles() {
        let styles = Styles {
            mention: HighlightStyle {
                color: Some(hsla(0.5, 1., 0.5, 1.)),
                ..Default::default()
            },
            link: HighlightStyle {
                color: Some(red()),
                ..Default::default()
            },
        };
        let span = |range, kind| Span { range, kind };
        let spans = [
            span(0..5, SpanKind::Mention),
            span(5..9, SpanKind::Link("https://a.test".into())),
            span(9..9, SpanKind::Bold),
            span(12..14, SpanKind::Italic),
        ];

        assert_eq!(
            highlights(&spans, &styles),
            [
                (0..5, styles.mention),
                (5..9, styles.link),
                (12..14, style(&SpanKind::Italic, &styles)),
            ]
        );
    }
}
