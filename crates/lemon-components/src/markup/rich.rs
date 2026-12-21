use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{Hsla, SharedString};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich {
    pub text: SharedString,
    pub spans: Arc<[Span]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpanKind {
    CustomEmoji { id: Option<u64>, animated: bool },
    Mention(Option<u32>),
    Link(SharedString),
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Spoiler { index: usize, shown: bool },
    Timestamp,
    Color(Hsla),
}

impl Rich {
    pub fn plain(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            spans: Arc::default(),
        }
    }
}

#[derive(Default)]
pub struct RichBuilder {
    text: String,
    spans: Vec<Span>,
}

impl RichBuilder {
    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn push(&mut self, c: char) {
        self.text.push(c);
    }

    pub fn push_str(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn link(&mut self, label: &str, url: &str) {
        let start = self.len();
        self.push_str(label);
        self.span(start, SpanKind::Link(url.to_owned().into()));
    }

    pub fn span(&mut self, start: usize, kind: SpanKind) {
        if start < self.text.len() {
            self.spans.push(Span {
                range: start..self.text.len(),
                kind,
            });
        }
    }

    pub fn finish(mut self) -> Rich {
        self.spans
            .sort_by_key(|span| (span.range.start, std::cmp::Reverse(span.range.end)));
        Rich {
            text: self.text.into(),
            spans: self.spans.into(),
        }
    }
}
