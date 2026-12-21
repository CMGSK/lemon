//! Keeping the preview of our live share current for those not watching it.

use std::time::Duration;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tokio::sync::oneshot;

use super::preview_schedule::PreviewSchedule;
use fluxer_client::Session;
use fluxer_model::{ChannelId, StreamKey};
use lemon_video::PreviewFrames;
use lemon_video::preview_image;

const REFRESH: Duration = Duration::from_secs(60);
const JITTER: Duration = Duration::from_secs(10);

/// Uploads a preview from the share's frames until dropped, then deletes it.
pub struct PreviewUploader {
    _stop: oneshot::Sender<()>,
}

// Reserve a place synchronously so even a stop/start in one UI turn is ordered.
type Pending = HashMap<StreamKey, oneshot::Receiver<()>>;
static CLEANUP: LazyLock<Mutex<Pending>> = LazyLock::new(Default::default);

impl PreviewUploader {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        session: Session,
        stream: StreamKey,
        channel: ChannelId,
        frames: PreviewFrames,
    ) -> Self {
        let (stop, mut stopped) = oneshot::channel();
        let (done, cleanup) = oneshot::channel();
        let previous = CLEANUP.lock().unwrap().insert(stream.clone(), cleanup);
        runtime.spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let mut schedule = PreviewSchedule::new(REFRESH, JITTER);
            loop {
                let jpeg = tokio::select! {
                    biased;
                    _ = &mut stopped => break,
                    jpeg = prepare(&frames) => jpeg,
                };
                // Once sent, finish the request before issuing a delete.
                let uploaded = if let Some(jpeg) = jpeg {
                    session
                        .upload_stream_preview(&stream, &channel, &jpeg)
                        .await
                        .inspect_err(|error| {
                            eprintln!("voice: couldn't upload the stream preview: {error}")
                        })
                        .is_ok()
                } else {
                    false
                };
                tokio::select! {
                    _ = &mut stopped => break,
                    _ = tokio::time::sleep(schedule.next_delay(uploaded)) => {}
                }
            }
            if let Err(error) = session.delete_stream_preview(&stream).await {
                eprintln!("voice: couldn't delete the stream preview: {error}");
            }
            let mut pending = CLEANUP.lock().unwrap();
            let _ = done.send(());
            if pending
                .get_mut(&stream)
                .is_some_and(|rx| rx.try_recv().is_ok())
            {
                pending.remove(&stream);
            }
        });
        Self { _stop: stop }
    }
}

/// Waits for the share's next frame, which on a still screen may be a while.
async fn prepare(frames: &PreviewFrames) -> Option<Vec<u8>> {
    let Some(frame) = frames.next().await else {
        eprintln!("voice: no frame for the stream preview");
        return None;
    };
    let Ok(Some(jpeg)) = tokio::task::spawn_blocking(move || preview_image::encode(&frame)).await
    else {
        eprintln!("voice: couldn't encode the stream preview");
        return None;
    };
    Some(jpeg)
}
