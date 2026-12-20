use std::ops::Range;

use gpui_kit::{
    FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle, px, rgb,
};

use crate::markup::{Span, SpanKind};

/// The styles that depend on the theme.
pub struct Styles {
    pub mention: HighlightStyle,
    pub link: HighlightStyle,
    pub code: HighlightStyle,
    pub timestamp: HighlightStyle,
    /// A revealed spoiler.
    pub shown: HighlightStyle,
    /// The block a hidden spoiler draws over its text.
    pub hidden: Hsla,
}

/// gpui wants highlights that never overlap, but a link can sit in bold
/// text, so each stretch gets every style that covers it.
pub fn highlights(spans: &[Span], styles: &Styles) -> Vec<(Range<usize>, HighlightStyle)> {
    if spans.is_empty() {
        return Vec::new();
    }
    // Mentions and links never nest, so most text needs no combining.
    if spans
        .windows(2)
        .all(|pair| pair[0].range.end <= pair[1].range.start)
    {
        return spans
            .iter()
            .filter(|span| !span.range.is_empty())
            .map(|span| (span.range.clone(), combine([&span.kind], styles)))
            .collect();
    }
    // Sweep-line over non-empty span endpoints: O(S log S + S * D) where D is
    // nesting depth, preserving original span precedence.
    let mut events: Vec<(usize, bool, usize)> = Vec::with_capacity(spans.len() * 2);
    for (idx, span) in spans.iter().enumerate() {
        if !span.range.is_empty() {
            events.push((span.range.start, false, idx));
            events.push((span.range.end, true, idx));
        }
    }
    if events.is_empty() {
        return Vec::new();
    }
    events.sort_unstable_by_key(|&(pos, _, _)| pos);

    let mut result = Vec::with_capacity(events.len());
    let mut active: Vec<usize> = Vec::with_capacity(4);
    let mut i = 0;
    while i < events.len() {
        let pos = events[i].0;
        while i < events.len() && events[i].0 == pos {
            let (_, is_end, idx) = events[i];
            if is_end {
                if let Some(pos_in_active) = active.iter().position(|&active_idx| active_idx == idx)
                {
                    active.remove(pos_in_active);
                }
            } else {
                let insert_at = active.partition_point(|&active_idx| active_idx < idx);
                active.insert(insert_at, idx);
            }
            i += 1;
        }
        if i < events.len() && !active.is_empty() {
            let next_pos = events[i].0;
            if pos < next_pos {
                let kinds = active.iter().map(|&idx| &spans[idx].kind);
                result.push((pos..next_pos, combine(kinds, styles)));
            }
        }
    }
    result
}

/// Every style of `kinds` over one stretch, a hidden spoiler over them all.
fn combine<'a>(kinds: impl IntoIterator<Item = &'a SpanKind>, styles: &Styles) -> HighlightStyle {
    let mut hidden = false;
    let combined = kinds
        .into_iter()
        .inspect(|kind| hidden |= matches!(kind, SpanKind::Spoiler { shown: false, .. }))
        .map(|kind| style(kind, styles))
        .reduce(HighlightStyle::highlight)
        .unwrap_or_default();
    match hidden {
        true => HighlightStyle {
            color: Some(styles.hidden),
            background_color: Some(styles.hidden),
            font_weight: combined.font_weight,
            font_style: combined.font_style,
            ..Default::default()
        },
        false => combined,
    }
}

fn style(kind: &SpanKind, styles: &Styles) -> HighlightStyle {
    match kind {
        SpanKind::Mention(Some(color)) => HighlightStyle {
            color: Some(rgb(*color).into()),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        },
        SpanKind::Mention(None) => styles.mention,
        SpanKind::Link(_) => styles.link,
        SpanKind::Bold => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        },
        SpanKind::Italic => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..Default::default()
        },
        SpanKind::Underline => HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        },
        SpanKind::Strike => HighlightStyle {
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
            ..Default::default()
        },
        SpanKind::Code => styles.code,
        SpanKind::Timestamp => styles.timestamp,
        SpanKind::Spoiler { shown: true, .. } => styles.shown,
        SpanKind::Spoiler { shown: false, .. } | SpanKind::CustomEmoji { .. } => {
            HighlightStyle::default()
        }
        SpanKind::Color(color) => HighlightStyle {
            color: Some(*color),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{hsla, red};

    use super::*;

    fn base() -> Styles {
        Styles {
            mention: HighlightStyle::default(),
            link: HighlightStyle::default(),
            code: HighlightStyle::default(),
            timestamp: HighlightStyle::default(),
            shown: HighlightStyle::default(),
            hidden: gpui_kit::black(),
        }
    }

    #[test]
    fn a_hidden_spoiler_covers_whatever_it_holds() {
        let styles = base();
        let spans = [
            Span {
                range: 0..6,
                kind: SpanKind::Spoiler {
                    index: 0,
                    shown: false,
                },
            },
            Span {
                range: 2..4,
                kind: SpanKind::Link("https://a.test".into()),
            },
        ];
        let hidden = HighlightStyle {
            color: Some(styles.hidden),
            background_color: Some(styles.hidden),
            ..Default::default()
        };

        assert_eq!(
            highlights(&spans, &styles),
            [(0..2, hidden), (2..4, hidden), (4..6, hidden)]
        );
    }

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
            ..base()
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
            ..base()
        };
        let span = |range, kind| Span { range, kind };
        let spans = [
            span(0..5, SpanKind::Mention(None)),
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

    #[test]
    fn sweep_line_matches_reference_on_complex_overlaps() {
        let styles = Styles {
            mention: HighlightStyle {
                color: Some(hsla(0.5, 1., 0.5, 1.)),
                ..Default::default()
            },
            link: HighlightStyle {
                color: Some(red()),
                ..Default::default()
            },
            ..base()
        };
        let span = |range, kind| Span { range, kind };
        let spans = [
            span(0..20, SpanKind::Bold),
            span(5..25, SpanKind::Italic),
            span(5..15, SpanKind::Link("https://a.test".into())),
            span(10..10, SpanKind::Bold),
            span(15..20, SpanKind::Mention(None)),
            span(0..5, SpanKind::Italic),
            span(30..40, SpanKind::Bold),
            span(30..40, SpanKind::Link("https://b.test".into())),
        ];
        // Reference O(S^2) cut-based computation over non-empty spans
        let mut cuts: Vec<usize> = spans
            .iter()
            .filter(|s| !s.range.is_empty())
            .flat_map(|s| [s.range.start, s.range.end])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let expected: Vec<_> = cuts
            .windows(2)
            .filter_map(|cut| {
                let stretch = cut[0]..cut[1];
                spans
                    .iter()
                    .filter(|s| s.range.start <= stretch.start && stretch.end <= s.range.end)
                    .map(|s| style(&s.kind, &styles))
                    .reduce(HighlightStyle::highlight)
                    .map(|style| (stretch, style))
            })
            .collect();

        assert_eq!(highlights(&spans, &styles), expected);
    }
}
