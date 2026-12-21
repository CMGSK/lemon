//! The call as the UI sees it: GPUI entities over a `lemon_voice`
//! connection, the self view, stream previews and the mute and deafen
//! switches.

mod call;
mod muted_voice;
mod self_view;
mod stream_previews;
mod switches;

pub use call::{
    CallEvent, CallState, Sharing, SpeakingState, StreamFrameChanged, StreamStatsState, VoiceCall,
    Watching,
};
pub use muted_voice::MutedVoiceLevel;
pub use self_view::SelfView;
pub use stream_previews::StreamPreviews;
pub use switches::{DeafenHold, VoiceSwitches};
