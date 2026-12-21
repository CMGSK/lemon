use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::*;
use tokio::sync::watch;

use crate::components::stream_surface::stream_surface;
#[cfg(target_os = "linux")]
use crate::video_surface::StreamSurface;
use crate::voice::{CallState, StreamFrameChanged, VoiceCall};
#[cfg(target_os = "linux")]
use lemon_components::page_cover::PageCovered;
use lemon_video::Nv12Frame;
use lemon_voice::{Frame, ParticipantIdentity, StreamViewer};

/// Renders the watched screen share via a native composition surface on Linux
/// (falling back to a GPUI dynamic texture / image). Shared between `VoiceView`
/// and `StreamPip` so switching between the call pane and chat moves the live
/// surface without dropping the video subscription or recreating the presenter.
pub(crate) struct StreamVideo {
    call: Entity<VoiceCall>,
    streamer: ParticipantIdentity,
    /// The latest frame size for `streamer`, or `None` while the stream loads.
    frame_size: Option<(u32, u32)>,
    display: Display,
    /// Keeps the stream's video coming while this view is alive.
    _viewer: Option<StreamViewer>,
    _frames: Subscription,
    _covered: Subscription,
}

enum Display {
    /// Frames go straight from the decoder to a surface of their own.
    #[cfg(target_os = "linux")]
    Surface(Rc<StreamSurface>),
    /// Without one, frames upload into a reusable GPU dynamic texture (falling
    /// back to `RenderImage` if dynamic textures are unavailable).
    Images(Images),
}

#[derive(Default)]
enum FallbackScreen {
    #[default]
    Blank,
    Texture {
        texture: DynamicTexture,
        size: (u32, u32),
        window: AnyWindowHandle,
    },
    Image {
        image: Arc<RenderImage>,
        size: (u32, u32),
    },
}

struct FallbackState {
    drawn: Option<Arc<Nv12Frame>>,
    bgra: Vec<u8>,
    screen: FallbackScreen,
}

impl FallbackState {
    fn new() -> Self {
        Self {
            drawn: None,
            bgra: Vec::new(),
            screen: FallbackScreen::Blank,
        }
    }

    fn clear(&mut self, cx: &mut App) {
        match std::mem::take(&mut self.screen) {
            FallbackScreen::Blank => {}
            FallbackScreen::Texture {
                texture, window, ..
            } => cx.defer(move |cx| {
                window
                    .update(cx, |_, window, _| window.remove_dynamic_texture(texture))
                    .ok();
            }),
            FallbackScreen::Image { image, .. } => cx.drop_image(image, None),
        }
    }

    fn present(&mut self, planes: Option<Arc<Nv12Frame>>, window: &mut Window, cx: &mut App) {
        let same = match (&planes, &self.drawn) {
            (Some(next), Some(prev)) => Arc::ptr_eq(next, prev),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let Some(planes) = planes else {
            self.drawn = None;
            self.clear(cx);
            return;
        };
        let (width, height) = planes.write_bgra_into(&mut self.bgra);
        self.drawn = Some(planes);
        let size = (width, height);
        let stride = width * 4;
        let tex_bounds = Bounds::new(
            point(DevicePixels(0), DevicePixels(0)),
            gpui_kit::size(DevicePixels(width as i32), DevicePixels(height as i32)),
        );
        let current_window = window.window_handle();

        match &self.screen {
            FallbackScreen::Texture {
                texture,
                size: cur_size,
                window: cur_win,
            } if *cur_size == size && *cur_win == current_window => {
                let _ = window.update_dynamic_texture(*texture, tex_bounds, &self.bgra, stride);
                return;
            }
            FallbackScreen::Image { .. } => {}
            FallbackScreen::Blank | FallbackScreen::Texture { .. } => {
                self.clear(cx);
                if let Ok(texture) =
                    window.create_dynamic_texture(tex_bounds.size, &self.bgra, stride)
                {
                    self.screen = FallbackScreen::Texture {
                        texture,
                        size,
                        window: current_window,
                    };
                    return;
                }
            }
        }
        // Fallback if the platform doesn't support dynamic textures.
        if let Some(rgba) = image::RgbaImage::from_raw(width, height, self.bgra.clone()) {
            self.clear(cx);
            self.screen = FallbackScreen::Image {
                image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
                size,
            };
        }
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let frame_size = match &self.screen {
            FallbackScreen::Blank => return,
            FallbackScreen::Texture { size, .. } | FallbackScreen::Image { size, .. } => *size,
        };
        let fitted = contain(bounds, frame_size);
        match &self.screen {
            FallbackScreen::Blank => {}
            FallbackScreen::Texture { texture, .. } => {
                let _ = window.paint_dynamic_texture(fitted, *texture);
            }
            FallbackScreen::Image { image, .. } => {
                let _ =
                    window.paint_image(fitted, fitted, Corners::default(), image.clone(), 0, false);
            }
        }
    }
}

/// Letterboxes a `(width, height)` frame inside `bounds` (`ObjectFit::Contain`).
fn contain(bounds: Bounds<Pixels>, (width, height): (u32, u32)) -> Bounds<Pixels> {
    if width == 0 || height == 0 {
        return bounds;
    }
    let bw = f32::from(bounds.size.width);
    let bh = f32::from(bounds.size.height);
    if bw <= 0. || bh <= 0. {
        return bounds;
    }
    let scale = (bw / width as f32).min(bh / height as f32);
    let w = width as f32 * scale;
    let h = height as f32 * scale;
    Bounds::new(
        point(
            bounds.origin.x + px((bw - w) * 0.5),
            bounds.origin.y + px((bh - h) * 0.5),
        ),
        size(px(w), px(h)),
    )
}

struct Images {
    frames: watch::Receiver<Option<Frame>>,
    state: Rc<RefCell<FallbackState>>,
    _redraw: Task<()>,
}

impl StreamVideo {
    pub(crate) fn new(
        call: Entity<VoiceCall>,
        streamer: ParticipantIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (frames, viewer) = match call.read(cx).state() {
            CallState::Live(live) => (live.frames(), Some(live.view_stream())),
            _ => (watch::channel(None).1, None),
        };
        let display = match Self::surface(frames.clone(), &streamer, window) {
            Some(surface) => surface,
            None => Display::Images(Images::new(frames, cx)),
        };
        cx.on_release(|this, cx| match &mut this.display {
            #[cfg(target_os = "linux")]
            Display::Surface(surface) => surface.close(cx),
            Display::Images(images) => images.state.borrow_mut().clear(cx),
        })
        .detach();
        let frames = cx.subscribe(&call, |this, _, _: &StreamFrameChanged, cx| {
            this.frame_changed(cx)
        });
        let mut this = Self {
            call,
            streamer,
            frame_size: None,
            display,
            _viewer: viewer,
            _frames: frames,
            _covered: cx.observe_global::<PageCovered>(|_, cx| cx.notify()),
        };
        this.frame_size = this.current_size(cx);
        this
    }

    pub(crate) fn streamer(&self) -> &ParticipantIdentity {
        &self.streamer
    }

    pub(crate) fn frame_size(&self) -> Option<(u32, u32)> {
        self.frame_size
    }

    #[cfg(target_os = "linux")]
    fn surface(
        frames: watch::Receiver<Option<Frame>>,
        streamer: &ParticipantIdentity,
        window: &mut Window,
    ) -> Option<Display> {
        match StreamSurface::new(window, frames, streamer.clone()) {
            Ok(surface) => Some(Display::Surface(Rc::new(surface))),
            Err(error) => {
                eprintln!("stream surface: unavailable, drawing frames as images: {error:#}");
                None
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn surface(
        _: watch::Receiver<Option<Frame>>,
        _: &ParticipantIdentity,
        _: &mut Window,
    ) -> Option<Display> {
        None
    }

    fn current_size(&self, cx: &App) -> Option<(u32, u32)> {
        match self.call.read(cx).state() {
            CallState::Live(live) => live.frame_size(),
            _ => None,
        }
    }

    /// The surface draws frames on its own, so it only needs a new layout
    /// when the stream appears, goes, or changes size.
    fn frame_changed(&mut self, cx: &mut Context<Self>) {
        let size = self.current_size(cx);
        if size == self.frame_size {
            return;
        }
        #[cfg(target_os = "linux")]
        if let (Display::Surface(surface), None) = (&self.display, size) {
            surface.hide();
        }
        self.frame_size = size;
        cx.notify();
    }
}

impl Images {
    /// Redraws on every frame, uploading into the reusable dynamic texture.
    fn new(frames: watch::Receiver<Option<Frame>>, cx: &mut Context<StreamVideo>) -> Self {
        let mut changes = frames.clone();
        let redraw = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            frames,
            state: Rc::new(RefCell::new(FallbackState::new())),
            _redraw: redraw,
        }
    }

    fn render_planes(&mut self, planes: Option<Arc<Nv12Frame>>) -> AnyElement {
        if planes.is_none() && self.state.borrow().drawn.is_none() {
            return Spinner::new().into_any_element();
        }
        let state = self.state.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let mut state = state.borrow_mut();
                state.present(planes, window, cx);
                state.paint(bounds, window);
            },
        )
        .size_full()
        .into_any_element()
    }

    fn render_stream(&mut self, streamer: &ParticipantIdentity) -> AnyElement {
        let frame = self
            .frames
            .borrow()
            .clone()
            .filter(|frame| frame.streamer == *streamer);
        let same = match (&frame, &self.state.borrow().drawn) {
            (Some(frame), Some(prev)) => Arc::ptr_eq(&frame.planes, prev),
            (None, None) => true,
            _ => false,
        };
        if !same && let Some(frame) = &frame {
            frame.request_next();
        }
        self.render_planes(frame.map(|frame| frame.planes))
    }
}

impl Render for StreamVideo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match (&mut self.display, self.frame_size) {
            #[cfg(target_os = "linux")]
            (Display::Surface(surface), Some(size)) => {
                // The surface sits outside GPUI's painting, so a page over the app
                // would show it through its glass.
                if cx
                    .try_global::<PageCovered>()
                    .is_some_and(|covered| covered.0)
                {
                    surface.hide();
                    return div().into_any_element();
                }
                stream_surface(surface.clone(), size).into_any_element()
            }
            #[cfg(target_os = "linux")]
            (Display::Surface(_), None) => Spinner::new().into_any_element(),
            (Display::Images(images), _) => images.render_stream(&self.streamer),
        }
    }
}

#[cfg(test)]
mod bench {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, HeadlessAppContext, IntoElement, Render, Task, Window, assets,
        init, platform, px, size,
    };
    use tokio::sync::watch;

    use super::{Display, FallbackState, Images};
    use lemon_video::Nv12Frame;

    struct FallbackBenchView {
        current: Option<Arc<Nv12Frame>>,
        display: Display,
    }

    impl Render for FallbackBenchView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            match &mut self.display {
                Display::Images(images) => images.render_planes(self.current.clone()),
                #[cfg(target_os = "linux")]
                Display::Surface(_) => unreachable!(),
            }
        }
    }

    #[test]
    #[ignore]
    fn stream_video_fallback_benchmark() {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(assets::AllAssets),
            platform::current_headless_renderer,
        );
        cx.update(|cx| {
            init(cx);
            crate::settings::AppSettings::default().install(cx);
        });
        let (_tx, rx) = watch::channel(None);
        let mut view_slot = None;
        let handle: gpui_kit::AnyWindowHandle = cx
            .open_window(size(px(1920.), px(1080.)), |window, cx| {
                let view = cx.new(|_| FallbackBenchView {
                    current: None,
                    display: Display::Images(Images {
                        frames: rx,
                        state: Rc::new(RefCell::new(FallbackState::new())),
                        _redraw: Task::ready(()),
                    }),
                });
                view_slot = Some(view.clone());
                cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
            })
            .expect("open headless window")
            .into();
        let view = view_slot.unwrap();

        let (w, h) = (1920u32, 1080u32);
        let pool: Vec<Arc<Nv12Frame>> = (0..4)
            .map(|i| {
                let y = vec![(32 + i * 40) as u8; (w * h) as usize];
                let uv = vec![128u8; (w * h / 2) as usize];
                Arc::new(Nv12Frame::from_cpu_nv12(w, h, y, w, uv, w))
            })
            .collect();

        for i in 0..5 {
            view.update(&mut cx, |v, cx| {
                v.current = Some(pool[i % pool.len()].clone());
                cx.notify();
            });
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("warmup");
        }

        let frames = 60usize;
        let t0 = Instant::now();
        for i in 0..frames {
            view.update(&mut cx, |v, cx| {
                v.current = Some(pool[i % pool.len()].clone());
                cx.notify();
            });
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("frame");
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        let per_frame_ms = elapsed_ms / frames as f64;
        println!(
            "BENCH {{\"frames\":{frames},\"total_ms\":{:.3},\"per_frame_ms\":{:.3}}}",
            elapsed_ms, per_frame_ms
        );
    }
}
