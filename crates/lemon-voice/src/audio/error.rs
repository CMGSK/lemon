use pipewire as pw;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("couldn't start an audio thread: {0}")]
    Thread(#[from] std::io::Error),
    #[error("PipeWire: {0}")]
    PipeWire(#[from] pw::Error),
    #[error("the PipeWire thread died")]
    ThreadDied,
}
