mod dmabuf;
mod presenter;
mod renderer;

use std::cell::{Cell, RefCell};

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::{
    AnyWindowHandle, App, Bounds, DevicePixels, DispatchEventResult, Window,
    WindowCompositionSurface,
};
use lemon_voice::ParticipantIdentity;
use raw_window_handle::{HasDisplayHandle as _, RawWindowHandle};
use tokio::sync::watch;

use lemon_voice::Frame;
use presenter::Presenter;
use renderer::Target;

pub struct StreamSurface {
    // Declared first so it drops before the surface.
    presenter: RefCell<Option<Presenter>>,
    surface: WindowCompositionSurface,
    window: AnyWindowHandle,
    last_bounds: Cell<Option<Bounds<DevicePixels>>>,
    visible: Cell<bool>,
}

impl StreamSurface {
    pub fn new(
        window: &Window,
        frames: watch::Receiver<Option<Frame>>,
        streamer: ParticipantIdentity,
    ) -> Result<Self> {
        let display = window
            .display_handle()
            .map_err(|error| anyhow!("no display handle: {error:?}"))?
            .as_raw();
        let composition = window.enable_window_composition()?;
        let surface = composition.create_native_surface()?;
        let handle = surface
            .platform_surface()?
            .platform_handle()?
            .downcast::<RawWindowHandle>()
            .ok()
            .context("the native surface has no window handle")?;
        composition.on_input(surface.id(), |_| DispatchEventResult {
            propagate: true,
            default_prevented: false,
        })?;
        surface.platform_surface()?.set_visible(false)?;
        let target = Target {
            display,
            window: *handle,
        };
        Ok(Self {
            presenter: RefCell::new(Some(Presenter::spawn(target, frames, streamer))),
            surface,
            window: window.window_handle(),
            last_bounds: Cell::new(None),
            visible: Cell::new(false),
        })
    }

    pub fn place(&self, bounds: Bounds<DevicePixels>) {
        let bounds_changed = self.last_bounds.get() != Some(bounds);
        let showing = !self.visible.get();
        if !bounds_changed && !showing {
            return;
        }
        let placed = self.surface.platform_surface().and_then(|surface| {
            // On Wayland, showing the surface resets its position, so set the bounds after.
            if showing {
                surface.set_visible(true)?;
            }
            if bounds_changed || showing {
                surface.set_bounds(bounds)?;
            }
            Ok(())
        });
        match placed {
            Ok(()) => {
                let prev_size = self.last_bounds.replace(Some(bounds)).map(|b| b.size);
                self.visible.set(true);
                if let Some(presenter) = &*self.presenter.borrow() {
                    if prev_size == Some(bounds.size) {
                        presenter.moved();
                    } else {
                        presenter.resize((bounds.size.width.0 as u32, bounds.size.height.0 as u32));
                    }
                }
            }
            Err(error) => eprintln!("stream surface: not placed: {error:#}"),
        }
    }

    pub fn hide(&self) {
        if !self.visible.replace(false) {
            return;
        }
        if let Ok(surface) = self.surface.platform_surface() {
            surface.set_visible(false).ok();
        }
    }

    pub fn close(&self, cx: &mut App) {
        drop(self.presenter.take());
        let (surface, window) = (&self.surface, self.window);
        let removed = window.update(cx, |_, window, _| {
            window
                .enable_window_composition()
                .and_then(|composition| composition.remove_surface(surface.id()))
        });
        if !matches!(removed, Ok(Ok(()))) {
            eprintln!("stream surface: left in the window");
            if let Ok(surface) = surface.platform_surface() {
                surface.set_visible(false).ok();
            }
        }
    }
}
