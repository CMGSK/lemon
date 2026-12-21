//! The call as the UI sees it: GPUI entities over a `lemon_voice`
//! connection, the self view, stream previews and the mute and deafen
//! switches.

pub(crate) mod controls;
pub(crate) mod lobby;
pub(crate) mod member_card;
pub(crate) mod members;
pub(crate) mod mute_button;
mod muted_voice;
pub(crate) mod panel;
mod self_view;
pub(crate) mod session;
mod stream_previews;
mod switches;
pub(crate) mod view;

pub use muted_voice::MutedVoiceLevel;
pub use self_view::SelfView;
pub use session::{
    CallEvent, CallState, Sharing, SpeakingState, StreamFrameChanged, StreamStatsState, VoiceCall,
    Watching,
};
pub use stream_previews::StreamPreviews;
pub use switches::{DeafenHold, VoiceSwitches};
