use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, RenderImage, Task};
use tokio::sync::Notify;

use lemon_video::PreviewConverter;
use lemon_video::{PreviewFrame, PreviewFrames};

const MAX_SIDE: u32 = 960;
const FRAME_INTERVAL: Duration = Duration::from_millis(1000 / 30);

#[derive(Default)]
pub struct SelfView {
    image: Option<Arc<RenderImage>>,
    wanted: Arc<Notify>,
    _frames: Option<Task<()>>,
}

impl SelfView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self::default()
    }

    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.image.clone()
    }

    pub fn want_next(&self) {
        self.wanted.notify_one();
    }

    pub fn start(&mut self, mut frames: PreviewFrames, cx: &mut Context<Self>) {
        let wanted = self.wanted.clone();
        let converter = Arc::new(Mutex::new(PreviewConverter::default()));
        self._frames = Some(cx.spawn(async move |this, cx| {
            loop {
                wanted.notified().await;
                let Some(frame) = frames.next().await else {
                    return;
                };
                let conv = converter.clone();
                let image = cx
                    .background_spawn(async move { render_image(&conv, &frame) })
                    .await;
                if let Some(image) = image
                    && this.update(cx, |this, cx| this.show(image, cx)).is_err()
                {
                    return;
                }
                cx.background_executor().timer(FRAME_INTERVAL).await;
            }
        }));
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self._frames = None;
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
            cx.notify();
        }
    }

    fn show(&mut self, image: RenderImage, cx: &mut Context<Self>) {
        if let Some(previous) = self.image.replace(Arc::new(image)) {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }
}

fn render_image(converter: &Mutex<PreviewConverter>, frame: &PreviewFrame) -> Option<RenderImage> {
    let pixels = converter.lock().ok()?.bgra(frame, MAX_SIDE)?;
    Some(RenderImage::new([image::Frame::new(pixels)]))
}
