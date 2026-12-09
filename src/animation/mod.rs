//! Hovered chat animations and their full-size previews.
mod decode;

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::AsyncReadExt as _;
use gpui_kit::http_client::AsyncBody;
use gpui_kit::*;
use tokio::sync::mpsc::{self, Receiver};

use crate::runtime::RUNTIME;
use decode::Output;

pub struct Animation {
    playback: Playback,
    _load: Task<()>,
}

enum Playback {
    Loading,
    Failed,
    Cached(Arc<RenderImage>),
    Stream(Stream),
}

struct Stream {
    frames: Receiver<Output>,
    current: Arc<RenderImage>,
    next: Option<Instant>,
    surface: Surface,
}

enum Surface {
    New,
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
            let load = cx.spawn(async move |this, cx| {
                let (sender, mut frames) = mpsc::channel(1);
                let worker = cx.background_executor().spawn(async move {
                    let mut response = client.get(&url, AsyncBody::empty(), true).await?;
                    anyhow::ensure!(response.status().is_success(), "animation request failed");
                    let mut bytes = Vec::new();
                    response.body_mut().read_to_end(&mut bytes).await?;
                    RUNTIME
                        .spawn_blocking(move || {
                            decode::play(&bytes, first_only, |output| {
                                sender.blocking_send(output).is_ok()
                            })
                        })
                        .await?
                });
                let playback = match frames.recv().await {
                    Some(Output::Cached(image)) => Playback::Cached(image),
                    Some(Output::Frame(current)) => Playback::Stream(Stream {
                        frames,
                        current,
                        next: None,
                        surface: Surface::New,
                    }),
                    None => Playback::Failed,
                };
                this.update(cx, |this, cx| {
                    this.playback = playback;
                    cx.notify();
                })
                .ok();
                let _ = worker.await;
            });
            let handle = window.window_handle();
            cx.on_release(move |this, cx| match &this.playback {
                Playback::Cached(image) => cx.drop_image(image.clone(), None),
                Playback::Stream(stream) => match stream.surface {
                    Surface::Texture(texture) => cx.defer(move |cx| {
                        handle
                            .update(cx, |_, window, _| window.remove_dynamic_texture(texture))
                            .ok();
                    }),
                    Surface::Atlas => cx.drop_image(stream.current.clone(), None),
                    Surface::New => (),
                },
                _ => (),
            })
            .detach();
            cx.observe_window_activation(window, |this, _, cx| {
                if let Playback::Stream(stream) = &mut this.playback {
                    stream.next = None;
                    cx.notify();
                }
            })
            .detach();
            Self {
                playback: Playback::Loading,
                _load: load,
            }
        })
    }

    pub fn size(&self) -> Option<Size<DevicePixels>> {
        match &self.playback {
            Playback::Cached(image) => Some(image.size(0)),
            Playback::Stream(stream) => Some(stream.current.size(0)),
            _ => None,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.playback, Playback::Failed)
    }
}

impl Render for Animation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.playback {
            Playback::Cached(image) => img(image.clone())
                .id("animation")
                .object_fit(ObjectFit::Cover)
                .size_full()
                .into_any_element(),
            Playback::Stream(_) => {
                let this = cx.entity();
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        this.update(cx, |this, cx| {
                            if let Playback::Stream(stream) = &mut this.playback {
                                stream.paint(bounds, window, cx);
                            }
                        });
                    },
                )
                .size_full()
                .into_any_element()
            }
            _ => Empty.into_any_element(),
        }
    }
}

impl Stream {
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let now = Instant::now();
        let playing = window.is_window_active() && !cx.reduce_motion();
        let mut upload = matches!(self.surface, Surface::New);
        let delay =
            |image: &RenderImage| Duration::from(image.delay(0)).max(Duration::from_millis(10));
        if playing {
            let next = self.next.get_or_insert_with(|| now + delay(&self.current));
            if now >= *next
                && let Ok(Output::Frame(image)) = self.frames.try_recv()
            {
                if matches!(self.surface, Surface::Atlas) {
                    cx.drop_image(self.current.clone(), Some(window));
                }
                self.current = image;
                let duration = delay(&self.current);
                *next = (*next + duration).max(now);
                upload = true;
            }
            if !self.frames.is_closed() || !self.frames.is_empty() {
                window.request_animation_frame();
            }
        } else {
            self.next = None;
        }
        let size = self.current.size(0);
        let target = ObjectFit::Cover.get_bounds(bounds, size);
        if upload {
            let pixels = self.current.as_bytes(0).expect("a decoded frame");
            let stride = size.width.0 as u32 * 4;
            match self.surface {
                Surface::New => {
                    self.surface = match window.create_dynamic_texture(size, pixels, stride) {
                        Ok(texture) => Surface::Texture(texture),
                        Err(_) => Surface::Atlas,
                    };
                }
                Surface::Texture(texture) => {
                    if window
                        .update_dynamic_texture(
                            texture,
                            Bounds::new(Point::default(), size),
                            pixels,
                            stride,
                        )
                        .is_err()
                    {
                        window.remove_dynamic_texture(texture);
                        self.surface = Surface::Atlas;
                    }
                }
                Surface::Atlas => (),
            }
        }
        match self.surface {
            Surface::Texture(texture) => {
                window.paint_dynamic_texture(target, texture).ok();
            }
            Surface::Atlas => {
                window
                    .paint_image(
                        bounds,
                        target,
                        Corners::default(),
                        self.current.clone(),
                        0,
                        false,
                    )
                    .ok();
            }
            Surface::New => (),
        }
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
    /// Every frame decoded up front, which GPUI's `img` steps through.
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
            Playback::Cached(image) if image.frame_count() > 1 => Shown::Cached,
            Playback::Cached(_) => Shown::Still,
            Playback::Stream(stream) => Shown::Stream(stream.current.id),
        }
    }
}

#[cfg(test)]
mod smoke;
