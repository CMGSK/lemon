use std::sync::OnceLock;

use super::target::CaptureSources;
use super::{niri, wayland};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compositor {
    Niri,
    Standard,
}

impl Compositor {
    pub fn current() -> Option<Self> {
        static CURRENT: OnceLock<Option<Compositor>> = OnceLock::new();
        *CURRENT.get_or_init(|| {
            if std::env::var_os("NIRI_SOCKET").is_some() {
                Some(Self::Niri)
            } else {
                wayland::supported().then_some(Self::Standard)
            }
        })
    }

    pub fn sources(self) -> anyhow::Result<CaptureSources> {
        match self {
            Self::Niri => niri::sources(),
            Self::Standard => wayland::sources(),
        }
    }
}
