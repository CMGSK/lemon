#[cfg(test)]
mod bench;
mod inline;
pub mod link;
pub mod markdown;
mod rich;

pub use inline::{Block, blocks, inline};
pub use rich::{Rich, RichBuilder, Span, SpanKind};
