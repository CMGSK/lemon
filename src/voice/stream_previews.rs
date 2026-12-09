//! The latest preview of each share in the call, shown to those not watching
//! it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, RenderImage, Task};
use image::ImageFormat;

use crate::api::{self, Session, StreamKey};
use crate::runtime::RUNTIME;

const RETRY: Duration = Duration::from_secs(1);
const FIRST_ATTEMPTS: u32 = 10;
const REFRESH: Duration = Duration::from_secs(60);

pub struct StreamPreviews {
    session: Session,
    /// By the streamer's voice connection.
    previews: HashMap<String, Preview>,
}

struct Preview {
    stream: StreamKey,
    image: Option<Arc<RenderImage>>,
    _poll: Task<()>,
}

impl StreamPreviews {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for image in this.previews.drain().filter_map(|(_, preview)| preview.image) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            session,
            previews: HashMap::new(),
        }
    }

    /// The preview of the share on voice connection `connection_id`.
    pub fn preview(&self, connection_id: &str) -> Option<Arc<RenderImage>> {
        self.previews.get(connection_id)?.image.clone()
    }

    /// Polls the previews of `streams`, by their streamer's voice connection,
    /// and lets go of the rest.
    pub fn sync(
        &mut self,
        streams: impl IntoIterator<Item = (String, StreamKey)>,
        cx: &mut Context<Self>,
    ) {
        let mut streams: HashMap<String, StreamKey> = streams.into_iter().collect();
        let mut gone = Vec::new();
        self.previews.retain(|connection_id, preview| {
            let kept = streams.remove(connection_id).as_ref() == Some(&preview.stream);
            if !kept {
                gone.extend(preview.image.take());
            }
            kept
        });
        for (connection_id, stream) in streams {
            let poll = self.poll(connection_id.clone(), stream.clone(), cx);
            let preview = Preview {
                stream,
                image: None,
                _poll: poll,
            };
            self.previews.insert(connection_id, preview);
        }
        if !gone.is_empty() {
            for image in gone {
                cx.drop_image(image, None);
            }
            cx.notify();
        }
    }

    fn poll(&self, connection_id: String, stream: StreamKey, cx: &mut Context<Self>) -> Task<()> {
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let mut schedule = Schedule::default();
            loop {
                let fetched = RUNTIME
                    .spawn(fetch(session.clone(), stream.clone()))
                    .await
                    .unwrap_or_else(|error| Err(error.into()));
                // A failed fetch keeps the preview shown.
                let found = match fetched {
                    Ok(image) => {
                        let found = image.is_some();
                        this.update(cx, |this, cx| this.show(&connection_id, image, cx))
                            .ok();
                        found
                    }
                    Err(error) => {
                        eprintln!("voice: couldn't fetch a stream preview: {error}");
                        false
                    }
                };
                cx.background_executor()
                    .timer(schedule.next_delay(found))
                    .await;
            }
        })
    }

    fn show(&mut self, connection_id: &str, image: Option<RenderImage>, cx: &mut Context<Self>) {
        let Some(preview) = self.previews.get_mut(connection_id) else {
            return;
        };
        if image.is_none() && preview.image.is_none() {
            return;
        }
        if let Some(previous) = std::mem::replace(&mut preview.image, image.map(Arc::new)) {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }
}

/// `None` while the streamer has yet to upload one.
async fn fetch(session: Session, stream: StreamKey) -> api::Result<Option<RenderImage>> {
    let Some(jpeg) = session.stream_preview(&stream).await? else {
        return Ok(None);
    };
    let image = RUNTIME.spawn_blocking(move || decode(&jpeg)).await?;
    if image.is_none() {
        eprintln!("voice: couldn't decode a stream preview");
    }
    Ok(image)
}

fn decode(jpeg: &[u8]) -> Option<RenderImage> {
    let mut pixels = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    // GPUI render images use BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(RenderImage::new([image::Frame::new(pixels)]))
}

/// When to fetch next: every second while the streamer's first upload is on
/// its way, giving up on that after ten tries, then every minute.
#[derive(Debug, PartialEq)]
enum Schedule {
    Waiting { misses: u32 },
    Refreshing,
}

impl Default for Schedule {
    fn default() -> Self {
        Self::Waiting { misses: 0 }
    }
}

impl Schedule {
    fn next_delay(&mut self, found: bool) -> Duration {
        if let Self::Waiting { misses } = self
            && !found
            && *misses + 1 < FIRST_ATTEMPTS
        {
            *misses += 1;
            return RETRY;
        }
        *self = Self::Refreshing;
        REFRESH
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::preview_image;

    #[test]
    fn retries_every_second_until_the_first_preview() {
        let mut schedule = Schedule::default();
        assert_eq!(schedule.next_delay(false), RETRY);
        assert_eq!(schedule.next_delay(false), RETRY);
        assert_eq!(schedule.next_delay(true), REFRESH);
        assert_eq!(schedule, Schedule::Refreshing);
    }

    #[test]
    fn gives_up_retrying_after_ten_attempts() {
        let mut schedule = Schedule::default();
        let delays: Vec<Duration> = (0..FIRST_ATTEMPTS)
            .map(|_| schedule.next_delay(false))
            .collect();
        assert_eq!(delays[..9], [RETRY; 9]);
        assert_eq!(delays[9], REFRESH);
    }

    #[test]
    fn refreshes_every_minute_found_or_not() {
        let mut schedule = Schedule::Refreshing;
        assert_eq!(schedule.next_delay(false), REFRESH);
        assert_eq!(schedule.next_delay(true), REFRESH);
        assert_eq!(schedule, Schedule::Refreshing);
    }

    #[test]
    fn decodes_an_uploaded_preview_as_bgra() {
        let mut frame = preview_image::tests::frame(320, 200, [220, 30, 30]);
        let jpeg = preview_image::encode(&mut frame).expect("jpeg");
        let image = decode(&jpeg).expect("decodes");
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (320, 200));
        let bytes = image.as_bytes(0).expect("one frame");
        let center = (100 * 320 + 160) * 4;
        let [b, g, r, _] = bytes[center..center + 4] else {
            unreachable!()
        };
        assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");
    }

    #[test]
    fn refuses_what_is_not_a_jpeg() {
        assert!(decode(b"not a jpeg").is_none());
    }
}
