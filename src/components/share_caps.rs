//! What a screen share can usefully send: no more than the server allows,
//! and no taller or faster than your best display shows.

use gpui_kit::*;

use crate::voice::{FrameRate, Resolution, StreamQuality};
use fluxer_client::ShareLimits;

/// The tallest and fastest of your displays. `None` where the platform
/// doesn't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayCaps {
    pub height: Option<u32>,
    pub hz: Option<u32>,
}

impl DisplayCaps {
    /// Displays report logical sizes, so this scales them by the window's
    /// scale rounded up: overshooting only keeps an option open, while
    /// undershooting would lock away one the screen really shows.
    pub fn probe(window: &Window, cx: &App) -> Self {
        let scale = window.scale_factor().ceil();
        let displays = cx.displays();
        let height = displays
            .iter()
            .map(|display| (f32::from(display.bounds().size.height) * scale).round() as u32)
            .max();
        let hz = displays
            .iter()
            .filter_map(|display| display.refresh_interval())
            .map(|interval| (1.0 / interval.as_secs_f64()).round() as u32)
            .max();
        Self { height, hz }
    }
}

/// Why an option is locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Server,
    Display,
}

impl Block {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Server => "Above this server's limit",
            Self::Display => "More than your displays show",
        }
    }

    /// The short marker beside a locked option.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Display => "display",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Caps {
    /// Unknown outside a call.
    pub server: Option<ShareLimits>,
    pub display: DisplayCaps,
}

impl Caps {
    pub fn block(self, quality: StreamQuality) -> Option<Block> {
        if self.server.is_some_and(|limits| !quality.fits(limits)) {
            return Some(Block::Server);
        }
        let too_tall = self
            .display
            .height
            .zip(height(quality.resolution))
            .is_some_and(|(display, wanted)| wanted > display);
        // A few hertz of slack, so a 59.94 Hz panel still offers 60 fps.
        let too_fast = self
            .display
            .hz
            .is_some_and(|hz| quality.frame_rate.fps() > hz + 2);
        (too_tall || too_fast).then_some(Block::Display)
    }

    /// Said only when the server locks something away.
    pub fn server_note(self, shown: StreamQuality) -> Option<String> {
        let limits = self.server?;
        (!best(shown).fits(limits)).then(|| {
            format!(
                "This server caps streams at {}p, {} fps and {} Mbps.",
                limits.height,
                limits.fps,
                limits.bitrate as f64 / 1_000_000.0
            )
        })
    }

    /// Said only when your displays lock something away.
    pub fn display_note(self, shown: StreamQuality) -> Option<String> {
        let only_display = Caps {
            server: None,
            ..self
        };
        let fastest = StreamQuality {
            frame_rate: FrameRate::Fps120,
            ..shown
        };
        let tallest = StreamQuality {
            resolution: Resolution::P1440,
            ..shown
        };
        let slow = only_display.block(fastest).is_some();
        let short = only_display.block(tallest).is_some();
        let DisplayCaps { height, hz } = self.display;
        match (short, slow, height, hz) {
            (true, true, Some(h), Some(hz)) => {
                Some(format!("Your displays show up to {h}p at {hz} Hz."))
            }
            (true, _, Some(h), _) => Some(format!("Your displays show up to {h}p.")),
            (_, true, _, Some(hz)) => Some(format!("Your displays refresh at up to {hz} Hz.")),
            _ => None,
        }
    }
}

/// The most a stream can ask for, keeping `shown`'s encoder.
fn best(shown: StreamQuality) -> StreamQuality {
    StreamQuality {
        resolution: Resolution::Source,
        frame_rate: FrameRate::Fps120,
        ..shown
    }
}

/// Source is whatever the screen is, so it never outgrows it.
fn height(resolution: Resolution) -> Option<u32> {
    match resolution {
        Resolution::P480 => Some(480),
        Resolution::P720 => Some(720),
        Resolution::P1080 => Some(1080),
        Resolution::P1440 => Some(1440),
        Resolution::Source => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, Caps, DisplayCaps};
    use crate::voice::{FrameRate, Resolution, StreamQuality};
    use fluxer_client::ShareLimits;

    fn quality(resolution: Resolution, frame_rate: FrameRate) -> StreamQuality {
        StreamQuality {
            resolution,
            frame_rate,
            ..StreamQuality::default()
        }
    }

    fn display(height: u32, hz: u32) -> Caps {
        Caps {
            server: None,
            display: DisplayCaps {
                height: Some(height),
                hz: Some(hz),
            },
        }
    }

    #[test]
    fn a_1080p_60hz_display_locks_1440p_and_120fps() {
        let caps = display(1080, 60);
        assert_eq!(
            caps.block(quality(Resolution::P1440, FrameRate::Fps60)),
            Some(Block::Display)
        );
        assert_eq!(
            caps.block(quality(Resolution::P1080, FrameRate::Fps120)),
            Some(Block::Display)
        );
        assert_eq!(
            caps.block(quality(Resolution::P1080, FrameRate::Fps60)),
            None
        );
    }

    #[test]
    fn source_is_never_too_tall() {
        let caps = display(720, 60);
        assert_eq!(
            caps.block(quality(Resolution::Source, FrameRate::Fps30)),
            None
        );
    }

    #[test]
    fn a_59_94hz_panel_still_offers_60fps() {
        let caps = display(1080, 59);
        assert_eq!(
            caps.block(quality(Resolution::P1080, FrameRate::Fps60)),
            None
        );
    }

    #[test]
    fn the_server_is_named_before_the_display() {
        let caps = Caps {
            server: Some(ShareLimits {
                bitrate: 9_000_000,
                height: 720,
                fps: 30,
            }),
            ..display(1080, 60)
        };
        assert_eq!(
            caps.block(quality(Resolution::P1440, FrameRate::Fps120)),
            Some(Block::Server)
        );
    }

    #[test]
    fn unknown_displays_lock_nothing() {
        let caps = Caps::default();
        assert_eq!(
            caps.block(quality(Resolution::P1440, FrameRate::Fps120)),
            None
        );
        assert_eq!(caps.display_note(StreamQuality::default()), None);
    }
}
