//! Pure-Rust WebRTC + LiveKit signaling stack: `str0m` + WebSocket signaling
//! + RFC 5389 STUN + LiveKit SFrame E2EE.

pub mod e2ee;
pub mod peer;
mod publications;
pub mod room;
mod signal;
pub mod stun;
