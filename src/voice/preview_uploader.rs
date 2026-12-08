//! Keeping the preview of our live share current for those not watching it.

use std::time::Duration;

use tokio::task::JoinHandle;

use super::preview_image;
use super::screen_capture::PreviewFrames;
use crate::api::{ChannelId, Session, StreamKey};
use crate::runtime::RUNTIME;

const RETRY: Duration = Duration::from_secs(1);
const FIRST_ATTEMPTS: u32 = 10;
const REFRESH: Duration = Duration::from_secs(4 * 60);
const JITTER: Duration = Duration::from_secs(60);

/// Uploads a preview from the share's frames until dropped, then deletes it.
pub struct PreviewUploader {
    task: JoinHandle<()>,
    session: Session,
    stream: StreamKey,
}

impl PreviewUploader {
    pub fn start(
        session: Session,
        stream: StreamKey,
        channel: ChannelId,
        frames: PreviewFrames,
    ) -> Self {
        let task = RUNTIME.spawn(run(session.clone(), stream.clone(), channel, frames));
        Self {
            task,
            session,
            stream,
        }
    }
}

impl Drop for PreviewUploader {
    fn drop(&mut self) {
        self.task.abort();
        let (session, stream) = (self.session.clone(), self.stream.clone());
        RUNTIME.spawn(async move {
            if let Err(error) = session.delete_stream_preview(&stream).await {
                eprintln!("voice: couldn't delete the stream preview: {error}");
            }
        });
    }
}

async fn run(session: Session, stream: StreamKey, channel: ChannelId, frames: PreviewFrames) {
    let mut schedule = Schedule::default();
    loop {
        let uploaded = upload(&session, &stream, &channel, &frames).await;
        let delay = schedule.next_delay(uploaded, fastrand::f64() * 2.0 - 1.0);
        tokio::time::sleep(delay).await;
    }
}

/// Waits for the share's next frame, which on a still screen may be a while.
async fn upload(
    session: &Session,
    stream: &StreamKey,
    channel: &ChannelId,
    frames: &PreviewFrames,
) -> bool {
    let Some(mut frame) = frames.next().await else {
        eprintln!("voice: no frame for the stream preview");
        return false;
    };
    let Ok(Some(jpeg)) = RUNTIME
        .spawn_blocking(move || preview_image::encode(&mut frame))
        .await
    else {
        eprintln!("voice: couldn't encode the stream preview");
        return false;
    };
    match session.upload_stream_preview(stream, channel, &jpeg).await {
        Ok(()) => true,
        Err(error) => {
            eprintln!("voice: couldn't upload the stream preview: {error}");
            false
        }
    }
}

/// When to upload next: every second until the first upload lands, giving up
/// on that after ten tries, then every four minutes give or take one.
#[derive(Debug, PartialEq)]
enum Schedule {
    Starting { failures: u32 },
    Refreshing,
}

impl Default for Schedule {
    fn default() -> Self {
        Self::Starting { failures: 0 }
    }
}

impl Schedule {
    /// `jitter`, from -1 to 1, spreads the refreshes of many sharers.
    fn next_delay(&mut self, uploaded: bool, jitter: f64) -> Duration {
        if let Self::Starting { failures } = self
            && !uploaded
            && *failures + 1 < FIRST_ATTEMPTS
        {
            *failures += 1;
            return RETRY;
        }
        *self = Self::Refreshing;
        Duration::from_secs_f64(REFRESH.as_secs_f64() + JITTER.as_secs_f64() * jitter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_every_second_until_the_first_upload() {
        let mut schedule = Schedule::default();
        assert_eq!(schedule.next_delay(false, 0.0), RETRY);
        assert_eq!(schedule.next_delay(false, 0.0), RETRY);
        assert_eq!(schedule.next_delay(true, 0.0), REFRESH);
        assert_eq!(schedule, Schedule::Refreshing);
    }

    #[test]
    fn gives_up_retrying_after_ten_attempts() {
        let mut schedule = Schedule::default();
        let delays: Vec<Duration> = (0..FIRST_ATTEMPTS)
            .map(|_| schedule.next_delay(false, 0.0))
            .collect();
        assert_eq!(delays[..9], [RETRY; 9]);
        assert_eq!(delays[9], REFRESH);
    }

    #[test]
    fn refreshes_every_four_minutes_give_or_take_one() {
        let mut schedule = Schedule::Refreshing;
        assert_eq!(schedule.next_delay(true, -1.0), Duration::from_secs(180));
        assert_eq!(schedule.next_delay(false, 1.0), Duration::from_secs(300));
        assert_eq!(schedule.next_delay(true, 0.5), Duration::from_secs(270));
        assert_eq!(schedule, Schedule::Refreshing);
    }
}
