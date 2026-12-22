use std::io::ErrorKind;
use std::os::fd::{AsFd as _, OwnedFd};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;
use wayland_client::Connection;
use wayland_client::backend::{ReadEventsGuard, WaylandError};

use super::picture::Painter;
use super::session::{Outcome, Session};
use crate::capture::frame_gate::FrameGate;
use crate::capture::publisher::Publisher;
use crate::capture::target::CaptureTarget;

const FIRST_PICTURE: Duration = Duration::from_millis(500);
const RETRY_AFTER: Duration = Duration::from_millis(100);
const FAILURES_ALLOWED: u32 = 5;

pub async fn record(
    connection: &Connection,
    target: &CaptureTarget,
    mut stopped: watch::Receiver<bool>,
    publisher: &mut Publisher,
) -> anyhow::Result<()> {
    let mut painter = Painter::new();
    let mut session = Session::open(connection, target)?;
    let socket = connection.as_fd().try_clone_to_owned()?;
    // SAFETY: `AsyncFd` owns this descriptor and nothing closes or replaces it.
    let socket = unsafe { AsyncFd::register(socket) }?;
    let mut gate = FrameGate::default();
    let mut failures = 0;
    let mut seen = false;
    let mut opened = Instant::now();
    let mut retry_at: Option<Instant> = None;
    while !publisher.finished() {
        let mut painted = true;
        match session.advance()? {
            Outcome::Waiting => {}
            Outcome::Ready => {
                (failures, seen) = (0, true);
                gate.record(Instant::now(), publisher.settings().frame_rate.fps());
                painted = painter.publish(&session, publisher);
            }
            Outcome::Failed => {
                failures += 1;
                retry_at = Some(Instant::now() + RETRY_AFTER);
                painted = failures < FAILURES_ALLOWED;
            }
            Outcome::Ended => return Ok(()),
        }
        // A still window sends no picture to a session opened while another one was watching it.
        let missed = !seen && opened.elapsed() >= FIRST_PICTURE;
        if !painted {
            anyhow::ensure!(
                painter.give_up_gpu(),
                "the desktop couldn't copy the picture"
            );
            eprintln!("voice: the GPU could not take the picture; using the CPU");
            (failures, retry_at) = (0, None);
        }
        if !painted || missed {
            drop(session);
            session = Session::open(connection, target)?;
            opened = Instant::now();
            gate.reset();
        }

        let now = Instant::now();
        let wait = retry_at.map_or_else(
            || gate.wait_to_ask(now, publisher.settings().frame_rate.fps()),
            |at| at.saturating_duration_since(now),
        );
        if wait.is_zero() && session.can_ask() {
            retry_at = None;
            session.ask(painter.layouts())?;
        }
        let asking_later = session.can_ask();
        let Some(events) = session.prepare_read()? else {
            continue;
        };
        tokio::select! {
            biased;
            _ = stopped.changed() => return Ok(()),
            changed = publisher.settings_changed() => {
                if !changed {
                    return Ok(());
                }
                painter.publish(&session, publisher);
            }
            read = read(&socket, events) => read?,
            () = tokio::time::sleep(wait), if asking_later => {}
            () = tokio::time::sleep(FIRST_PICTURE), if !seen => {}
        }
    }
    Ok(())
}

async fn read(socket: &AsyncFd<OwnedFd>, events: ReadEventsGuard) -> anyhow::Result<()> {
    let mut ready = socket.readable().await?;
    match events.read() {
        Ok(0) => ready.clear_ready(),
        Ok(_) => ready.retain_ready(),
        Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
            ready.clear_ready();
        }
        Err(error) => return Err(error).context("lost the connection to the desktop"),
    }
    Ok(())
}
