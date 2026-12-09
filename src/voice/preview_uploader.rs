//! Keeping the preview of our live share current for those not watching it.

use std::time::Duration;

use tokio::task::JoinHandle;

use super::preview_image;
use super::preview_schedule::Schedule;
use super::screen_capture::PreviewFrames;
use crate::api::{ChannelId, Session, StreamKey};
use crate::runtime::RUNTIME;

const REFRESH: Duration = Duration::from_secs(60);
const JITTER: Duration = Duration::from_secs(10);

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
    let mut schedule = Schedule::new(REFRESH, JITTER);
    loop {
        let uploaded = upload(&session, &stream, &channel, &frames).await;
        tokio::time::sleep(schedule.next_delay(uploaded)).await;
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
