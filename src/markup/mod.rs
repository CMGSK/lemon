#[cfg(test)]
mod bench;
mod inline;
pub mod link;
mod rich;

pub use inline::{Block, blocks, inline};
pub use rich::{Rich, RichBuilder, Span, SpanKind};
