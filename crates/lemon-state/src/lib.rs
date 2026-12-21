//! Chat state that Lemon's views render from, with no GPUI, networking or
//! storage. A view keeps only what it draws; the rules for what a channel
//! holds, in which order, live here and are tested headless.

mod direct_messages;
mod friends;
mod messages;

pub use direct_messages::DirectMessages;
pub use friends::{Friends, Outcome, Person, Presence};
pub use messages::{Change, Delivery, MessageLog, Nonce, Slot};
