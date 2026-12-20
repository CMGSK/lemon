//! The watched stream's own window surface: a native subsurface the GPUI
//! window composites, drawn by a presenter thread with its own GPU device.

mod dmabuf;
mod presenter;
mod renderer;

use std::cell::{Cell, RefCell};

use crate::voice::ParticipantIdentity;
use anyhow::{Context as _, Result, anyhow};
use gpui_kit::{
    AnyWindowHandle, App, Bounds, DevicePixels, DispatchEventResult, Window,
    WindowCompositionSurface,
};
use raw_window_handle::{HasDisplayHandle as _, RawWindowHandle};
use tokio::sync::watch;

use crate::voice::Frame;
use presenter::Presenter;
use renderer::Target;

pub struct StreamSurface {
    // Declared first so the presenter lets go of the surface before it goes.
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
        // GPUI keeps handling clicks over the video.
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

    /// Shows the stream at `bounds`, in window device pixels. Call while
    /// prepainting, so GPUI stacks the surface with its element.
    pub fn place(&self, bounds: Bounds<DevicePixels>) {
        let bounds_changed = self.last_bounds.get() != Some(bounds);
        let showing = !self.visible.get();
        if !bounds_changed && !showing {
            return;
        }
        let placed = self.surface.platform_surface().and_then(|surface| {
            // Re-map before setting bounds: on Wayland, `set_visible(true)`
            // re-attaches the subsurface via `apply_order()`, which resets
            // geometry to the composition layer's initial origin until
            // `set_bounds` runs afterward.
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
            Err(error) => tracing::warn!("stream surface: not placed: {error:#}"),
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

    /// Stops presenting and takes the surface out of the window.
    pub fn close(&self, cx: &mut App) {
        drop(self.presenter.take());
        let (surface, window) = (&self.surface, self.window);
        let removed = window.update(cx, |_, window, _| {
            window
                .enable_window_composition()
                .and_then(|composition| composition.remove_surface(surface.id()))
        });
        if !matches!(removed, Ok(Ok(()))) {
            tracing::warn!("stream surface: left in the window");
            if let Ok(surface) = surface.platform_surface() {
                surface.set_visible(false).ok();
            }
        }
    }
}
