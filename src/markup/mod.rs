#[cfg(test)]
mod bench;
pub mod document;
pub mod highlight;
pub mod link;
pub mod markdown;
mod rich;
mod timestamp;

pub use document::{Document, Reader, inline};
pub use rich::{Rich, Span, SpanKind};
