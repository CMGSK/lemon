mod error;
mod models;

pub use error::{ApiError, Error, Result};
pub use models::{Channel, ChannelKind, ChannelTree, Guild, GuildId};
