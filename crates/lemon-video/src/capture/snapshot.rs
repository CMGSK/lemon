use std::time::Duration;

use fluxer_model::ShareLimits;
use image::RgbaImage;
use tokio::sync::watch;

use super::{CaptureTarget, ScreenCapture};
use crate::preview::PreviewConverter;
use crate::settings::{Encoder, FrameRate, Resolution, ShareSettings};

const TIMEOUT: Duration = Duration::from_secs(2);

pub async fn snapshot(target: CaptureTarget, max_side: u32) -> Option<RgbaImage> {
    let (_settings, settings) = watch::channel(ShareSettings {
        resolution: Resolution::P480,
        frame_rate: FrameRate::Fps30,
        encoder: Encoder::H264Cpu,
        limits: ShareLimits {
            height: 480,
            fps: 30,
            bitrate: 0,
        },
    });
    let (capture, _events) = ScreenCapture::start(settings, target);
    let frame = tokio::time::timeout(TIMEOUT, capture.preview_frames().next())
        .await
        .ok()??;
    drop(capture);
    tokio::task::spawn_blocking(move || PreviewConverter::default().bgra(&frame, max_side))
        .await
        .ok()?
}
