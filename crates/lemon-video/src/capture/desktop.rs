use tokio::sync::watch;

use super::publisher::Publisher;

pub fn run(_stop: watch::Receiver<bool>, mut publisher: Publisher) {
    eprintln!("voice: screen capture requires the xdg-desktop-portal screencast service");
    publisher.end();
}
