//! Which of a document's spoilers its reader has clicked open.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use lemon_components::markup::{Rich, Span, SpanKind};

#[derive(Default)]
pub struct Spoilers {
    shown: HashSet<usize>,
    /// Text with its shown spoilers marked, by the address of its spans, so
    /// a paragraph keeps one copy and its styling stays cached.
    marked: HashMap<usize, (Arc<[Span]>, Rich)>,
}

impl Spoilers {
    /// Shows the spoiler; whether it was hidden.
    pub fn reveal(&mut self, index: usize) -> bool {
        let hidden = self.shown.insert(index);
        if hidden {
            self.marked.clear();
        }
        hidden
    }

    pub fn is_shown(&self, index: usize) -> bool {
        self.shown.contains(&index)
    }

    /// `rich` with the spoilers shown so far marked as shown.
    pub fn apply(&mut self, rich: &Rich) -> Rich {
        let shows = |span: &Span| matches!(span.kind, SpanKind::Spoiler { index, shown: false } if self.shown.contains(&index));
        if !rich.spans.iter().any(shows) {
            return rich.clone();
        }
        let key = Arc::as_ptr(&rich.spans) as *const () as usize;
        if let Some((spans, marked)) = self.marked.get(&key)
            && Arc::ptr_eq(spans, &rich.spans)
        {
            return marked.clone();
        }
        let spans = rich
            .spans
            .iter()
            .map(|span| match span.kind {
                SpanKind::Spoiler { index, .. } if self.shown.contains(&index) => Span {
                    range: span.range.clone(),
                    kind: SpanKind::Spoiler { index, shown: true },
                },
                _ => span.clone(),
            })
            .collect();
        let marked = Rich {
            text: rich.text.clone(),
            spans,
        };
        self.marked
            .insert(key, (rich.spans.clone(), marked.clone()));
        marked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lemon_components::markup::{Document, Reader};

    fn paragraph(source: &str) -> Rich {
        let document = Document::new(source, &Reader::local());
        document.paragraph().expect("one paragraph").clone()
    }

    fn shown(rich: &Rich) -> Vec<bool> {
        rich.spans
            .iter()
            .filter_map(|span| match span.kind {
                SpanKind::Spoiler { shown, .. } => Some(shown),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_click_shows_only_its_spoiler() {
        let rich = paragraph("||a|| and ||b||");
        let mut spoilers = Spoilers::default();

        assert_eq!(shown(&spoilers.apply(&rich)), [false, false]);
        assert!(spoilers.reveal(1));
        assert!(!spoilers.reveal(1));
        assert_eq!(shown(&spoilers.apply(&rich)), [false, true]);
        assert!(spoilers.is_shown(1) && !spoilers.is_shown(0));
    }

    #[test]
    fn marked_text_is_made_once() {
        let rich = paragraph("||a||");
        let mut spoilers = Spoilers::default();
        spoilers.reveal(0);

        let first = spoilers.apply(&rich);
        let again = spoilers.apply(&rich);

        assert!(Arc::ptr_eq(&first.spans, &again.spans));
    }

    #[test]
    fn text_without_shown_spoilers_stays_as_it_is() {
        let rich = paragraph("**bold** ||a||");
        let mut spoilers = Spoilers::default();

        assert!(Arc::ptr_eq(&spoilers.apply(&rich).spans, &rich.spans));
    }
}
