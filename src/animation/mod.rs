//! Hovered chat animations and their full-size previews.
mod decode;
#[cfg(target_os = "linux")]
mod gpu_frame;

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::AsyncReadExt as _;
use futures::channel::oneshot;
use gpui_kit::http_client::{AsyncBody, Inner};
use gpui_kit::*;
use tokio::sync::mpsc::{self, Receiver};

use crate::runtime::RUNTIME;
use decode::Output;

/// Plays one animation, waking only when its next frame is due rather than
/// redrawing the window on every display refresh.
pub struct Animation {
    playback: Playback,
    window: AnyWindowHandle,
    active: bool,
    resume: Option<oneshot::Sender<()>>,
    _driver: Task<()>,
    #[cfg(test)]
    frames_shown: u64,
}

enum Playback {
    Loading,
    Failed,
    Still(Arc<RenderImage>),
    Stream(Stream),
}

/// Frames shown through one surface: those the decoder sends one at a time,
/// or every frame of a small animation decoded up front.
struct Stream {
    current: Arc<RenderImage>,
    /// The frame of `current` on screen.
    frame: usize,
    /// Where that frame differs from what the surface holds.
    stale: Bounds<DevicePixels>,
    surface: Surface,
}

/// A streamed frame waiting for its turn, and where it differs from the one before.
struct Next {
    image: Arc<RenderImage>,
    dirty: Bounds<DevicePixels>,
}

enum Surface {
    New,
    /// Presents each frame without a redraw.
    #[cfg(target_os = "linux")]
    Gpu(Box<gpu_frame::GpuFrame>),
    /// Takes each frame while the view paints.
    Texture(DynamicTexture),
    Atlas,
}

impl Animation {
    pub fn for_url(
        id: ElementId,
        url: SharedString,
        first_only: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let key = ElementId::NamedChild(Arc::new(id), url.clone());
        let key = ElementId::NamedChild(
            Arc::new(key),
            if first_only { "poster" } else { "play" }.into(),
        );
        window.use_keyed_state(key, cx, |window, cx: &mut Context<Self>| {
            let client = cx.http_client();
            let (sender, frames) = mpsc::channel(1);
            let decoder = cx.background_executor().spawn(async move {
                let response = client.get(&url, AsyncBody::empty(), true).await?;
                anyhow::ensure!(response.status().is_success(), "animation request failed");
                // The client hands over the file whole, so playback shares it
                // instead of keeping a copy beside it.
                let bytes = match response.into_body().0 {
                    Inner::Bytes(cursor) => cursor.into_inner(),
                    inner => {
                        let mut bytes = Vec::new();
                        AsyncBody(inner).read_to_end(&mut bytes).await?;
                        bytes.into()
                    }
                };
                RUNTIME
                    .spawn_blocking(move || {
                        decode::play(&bytes, first_only, |output| {
                            sender.blocking_send(output).is_ok()
                        })
                    })
                    .await?
            });
            let driver = cx.spawn(async move |this, cx| {
                let _decoder = decoder;
                drive(this, frames, cx).await;
            });
            let handle = window.window_handle();
            cx.on_release(move |this, cx| match &this.playback {
                Playback::Still(image) => cx.drop_image(image.clone(), None),
                Playback::Stream(stream) => match stream.surface {
                    Surface::Texture(texture) => cx.defer(move |cx| {
                        handle
                            .update(cx, |_, window, _| window.remove_dynamic_texture(texture))
                            .ok();
                    }),
                    Surface::Atlas => cx.drop_image(stream.current.clone(), None),
                    #[cfg(target_os = "linux")]
                    Surface::Gpu(_) => (),
                    Surface::New => (),
                },
                _ => (),
            })
            .detach();
            cx.observe_window_activation(window, |this, window, _| {
                this.active = window.is_window_active();
                if this.active
                    && let Some(resume) = this.resume.take()
                {
                    resume.send(()).ok();
                }
            })
            .detach();
            Self {
                playback: Playback::Loading,
                window: handle,
                active: window.is_window_active(),
                resume: None,
                _driver: driver,
                #[cfg(test)]
                frames_shown: 0,
            }
        })
    }

    pub fn size(&self) -> Option<Size<DevicePixels>> {
        match &self.playback {
            Playback::Still(image) => Some(image.size(0)),
            Playback::Stream(stream) => Some(stream.current.size(0)),
            _ => None,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.playback, Playback::Failed)
    }

    /// How long the frame on screen stays, or `None` for a still.
    fn delay(&self) -> Option<Duration> {
        match &self.playback {
            Playback::Stream(stream) => Some(stream.current.delay(stream.frame).into()),
            _ => None,
        }
    }

    /// Shows the next frame: `next` from the decoder, else the following one
    /// decoded up front. Returns whether any pixel changed.
    fn advance(&mut self, next: Option<Next>, cx: &mut App) -> bool {
        match (&mut self.playback, next) {
            (Playback::Stream(stream), None) => {
                let count = stream.current.frame_count();
                stream.frame = (stream.frame + 1) % count;
                stream.stale = Bounds::new(Point::default(), stream.current.size(0));
                count > 1
            }
            (Playback::Stream(stream), Some(Next { image, dirty })) => {
                let previous = std::mem::replace(&mut stream.current, image);
                if matches!(stream.surface, Surface::Atlas) {
                    cx.drop_image(previous, None);
                }
                stream.stale = stream.stale.join(&dirty);
                !dirty.is_empty()
            }
            _ => false,
        }
    }

    /// Writes a streamed frame straight into the GPU texture the window
    /// already shows, which presents it without laying out or painting the
    /// view. Returns false when the frame still has to be painted.
    fn upload(&mut self, cx: &mut App) -> bool {
        let Playback::Stream(stream) = &mut self.playback else {
            return false;
        };
        stream.on_gpu()
            && self
                .window
                .update(cx, |_, window, _| stream.flush(window))
                .is_ok()
            && stream.on_gpu()
    }

    /// Resolves once the window is active again, or at once if it is.
    fn paused(&mut self) -> Option<oneshot::Receiver<()>> {
        (!self.active).then(|| {
            let (resume, resumed) = oneshot::channel();
            self.resume = Some(resume);
            resumed
        })
    }
}

/// Waits for the first output, then shows each frame when the one before it
/// has been on screen for its delay. Ends with the entity or the decoder.
async fn drive(this: WeakEntity<Animation>, mut frames: Receiver<Output>, cx: &mut AsyncApp) {
    let first = frames.recv().await;
    let streaming = matches!(first, Some(Output::Frame { .. }));
    let playback = match first {
        Some(Output::Cached(image)) if image.frame_count() == 1 => Playback::Still(image),
        Some(Output::Cached(image) | Output::Frame { image, .. }) => Playback::Stream(Stream {
            current: image,
            frame: 0,
            stale: Bounds::default(),
            surface: Surface::New,
        }),
        None => Playback::Failed,
    };
    let set = this.update(cx, |this, cx| {
        this.playback = playback;
        cx.notify();
    });
    if set.is_err() {
        return;
    }
    let mut due = Instant::now();
    while let Ok(Some(delay)) = this.read_with(cx, |this, _| this.delay()) {
        due = (due + delay).max(Instant::now());
        let next = match streaming {
            true => match frames.recv().await {
                Some(Output::Frame { image, dirty }) => Some(Next { image, dirty }),
                _ => return,
            },
            false => None,
        };
        cx.background_executor()
            .timer(due.saturating_duration_since(Instant::now()))
            .await;
        while let Ok(Some(resumed)) = this.update(cx, |this, _| this.paused()) {
            if resumed.await.is_err() {
                return;
            }
            due = Instant::now();
        }
        let shown = this.update(cx, |this, cx| {
            if !this.advance(next, cx) {
                return;
            }
            #[cfg(test)]
            {
                this.frames_shown += 1;
            }
            if !this.upload(cx) {
                cx.notify();
            }
        });
        if shown.is_err() {
            return;
        }
    }
}

impl Render for Animation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.playback, Playback::Loading | Playback::Failed) {
            return Empty.into_any_element();
        }
        let this = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                this.update(cx, |this, _| this.playback.paint(bounds, window));
            },
        )
        .size_full()
        .into_any_element()
    }
}

impl Playback {
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        match self {
            Playback::Still(image) => {
                let target = ObjectFit::Cover.get_bounds(bounds, image.size(0));
                window
                    .paint_image(bounds, target, Corners::default(), image.clone(), 0, false)
                    .ok();
            }
            Playback::Stream(stream) => stream.paint(bounds, window),
            Playback::Loading | Playback::Failed => (),
        }
    }
}

impl Stream {
    fn on_gpu(&self) -> bool {
        #[cfg(target_os = "linux")]
        return matches!(self.surface, Surface::Gpu(_));
        #[cfg(not(target_os = "linux"))]
        return false;
    }

    /// Brings the surface up to date with `current`, creating it first if
    /// needed, and falls back to the atlas when the GPU refuses a frame.
    fn flush(&mut self, window: &mut Window) {
        let size = self.current.size(0);
        let pixels = self.current.as_bytes(self.frame).expect("a decoded frame");
        let stride = size.width.0 as u32 * 4;
        let region = std::mem::take(&mut self.stale);
        match &self.surface {
            Surface::New => self.surface = create(size, pixels, window),
            _ if region.is_empty() => (),
            #[cfg(target_os = "linux")]
            Surface::Gpu(frame) => {
                if frame.write(region, pixels, window).is_err() {
                    self.surface = Surface::Atlas;
                }
            }
            &Surface::Texture(texture) => {
                let start =
                    region.origin.y.0 as usize * stride as usize + region.origin.x.0 as usize * 4;
                if window
                    .update_dynamic_texture(texture, region, &pixels[start..], stride)
                    .is_err()
                {
                    window.remove_dynamic_texture(texture);
                    self.surface = Surface::Atlas;
                }
            }
            Surface::Atlas => (),
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        self.flush(window);
        let target = ObjectFit::Cover.get_bounds(bounds, self.current.size(0));
        match &self.surface {
            #[cfg(target_os = "linux")]
            Surface::Gpu(frame) => {
                frame.paint(target, window).ok();
            }
            &Surface::Texture(texture) => {
                window.paint_dynamic_texture(target, texture).ok();
            }
            Surface::Atlas => {
                window
                    .paint_image(
                        bounds,
                        target,
                        Corners::default(),
                        self.current.clone(),
                        self.frame,
                        false,
                    )
                    .ok();
            }
            Surface::New => (),
        }
    }
}

/// Puts the first frame on the GPU, preferring a surface that presents
/// later frames without a redraw.
fn create(size: Size<DevicePixels>, pixels: &[u8], window: &mut Window) -> Surface {
    #[cfg(target_os = "linux")]
    if let Ok(frame) = gpu_frame::GpuFrame::new(size, pixels, window) {
        return Surface::Gpu(Box::new(frame));
    }
    match window.create_dynamic_texture(size, pixels, size.width.0 as u32 * 4) {
        Ok(texture) => Surface::Texture(texture),
        Err(_) => Surface::Atlas,
    }
}

/// What an animation shows, for live tests that check it played.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    Loading,
    Failed,
    /// One frame, such as the poster shown while not hovered.
    Still,
    /// Every frame decoded up front.
    Cached,
    /// The frame a streamed animation shows now.
    Stream(ImageId),
}

#[cfg(test)]
impl Animation {
    pub fn shown_for_test(&self) -> Shown {
        match &self.playback {
            Playback::Loading => Shown::Loading,
            Playback::Failed => Shown::Failed,
            Playback::Still(_) => Shown::Still,
            Playback::Stream(stream) if stream.current.frame_count() > 1 => Shown::Cached,
            Playback::Stream(stream) => Shown::Stream(stream.current.id),
        }
    }

    /// Frames shown after the first, whether painted or presented.
    pub fn frames_shown_for_test(&self) -> u64 {
        self.frames_shown
    }
}

#[cfg(test)]
mod smoke;
