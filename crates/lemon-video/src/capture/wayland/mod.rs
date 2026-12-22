mod buffer;
mod catalog;
mod constraints;
mod picture;
mod recording;
mod session;

use std::sync::mpsc;
use std::time::Duration;

use tokio::sync::watch;
use wayland_client::Connection;

use super::owners::{self, Owners};
use super::publisher::Publisher;
use super::target::{CaptureSource, CaptureSources, CaptureTarget};
use catalog::Catalog;

const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

pub fn supported() -> bool {
    let (answer, answered) = mpsc::channel();
    let probe = std::thread::Builder::new()
        .name("wayland-probe".into())
        .spawn(move || {
            let supported = Connection::connect_to_env()
                .ok()
                .and_then(|connection| Catalog::open(&connection).ok())
                .is_some_and(|catalog| catalog.can_capture());
            answer.send(supported).ok();
        });
    probe.is_ok() && answered.recv_timeout(PROBE_TIMEOUT).unwrap_or(false)
}

pub fn sources() -> anyhow::Result<CaptureSources> {
    let owners = owners::owners().unwrap_or_default();
    list(&Connection::connect_to_env()?, &owners)
}

fn list(connection: &Connection, owners: &Owners) -> anyhow::Result<CaptureSources> {
    let mut catalog = Catalog::open(connection)?;
    catalog.read()?;
    let own = std::process::id();
    let windows = catalog
        .windows()
        .filter(|window| owners.get(&window.id) != Some(&own))
        .map(|window| CaptureSource {
            target: CaptureTarget::Window(window.id.clone()),
            name: window.label().to_owned(),
            detail: window.app_id.clone(),
        })
        .collect();
    let screens = catalog
        .screens()
        .into_iter()
        .map(|screen| CaptureSource {
            target: CaptureTarget::Screen(screen.name.clone()),
            name: screen.label().to_owned(),
            detail: screen.name.clone(),
        })
        .collect();
    Ok(CaptureSources { windows, screens })
}

pub async fn run(
    target: &CaptureTarget,
    stopped: watch::Receiver<bool>,
    mut publisher: Publisher,
) -> anyhow::Result<()> {
    let result = match Connection::connect_to_env() {
        Ok(connection) => recording::record(&connection, target, stopped, &mut publisher).await,
        Err(error) => Err(error.into()),
    };
    publisher.end();
    result
}

#[cfg(test)]
mod tests;
