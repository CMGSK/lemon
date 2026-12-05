//! libwebrtc links its own PipeWire stubs for screen capture, and they
//! shadow the `pw_init`, `pw_stream_new` and other symbols the `pipewire`
//! crate calls. Each stub jumps through a pointer that stays null until
//! webrtc loads libpipewire, so it must load before any PipeWire call.

unsafe extern "C" {
    /// `bool webrtc::InitializePipeWire()`: loads libpipewire into the stubs
    /// once, and returns whether it loaded.
    #[link_name = "_ZN6webrtc18InitializePipeWireEv"]
    fn initialize_pipewire() -> bool;
}

/// Fills webrtc's stubs, so PipeWire calls reach libpipewire.
pub fn load() -> Result<(), &'static str> {
    // SAFETY: takes no arguments and guards itself with a function-local
    // static, so any thread may call it any number of times.
    if unsafe { initialize_pipewire() } {
        Ok(())
    } else {
        Err("could not load libpipewire")
    }
}
