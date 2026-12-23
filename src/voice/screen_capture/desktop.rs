//! Fallback when the desktop portal is unavailable (e.g. non-Wayland desktop).

use tokio::sync::watch;

use super::publisher::Publisher;

pub fn run(_stop: watch::Receiver<bool>, mut publisher: Publisher) {
    tracing::warn!("voice: screen capture requires the xdg-desktop-portal screencast service");
    publisher.end();
}
