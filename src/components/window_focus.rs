//! Whether the window is in front, slow to say it left so a quick look at
//! another window changes nothing.

use std::time::Duration;

use gpui_kit::{Context, Subscription, Task, Window};

/// Fluxer's.
const LEAVE_DELAY: Duration = Duration::from_millis(800);

pub struct WindowFocus {
    focused: bool,
    _leaving: Option<Task<()>>,
    _activation: Subscription,
}

impl WindowFocus {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focused: window.is_window_active(),
            _leaving: None,
            _activation: cx.observe_window_activation(window, |this, window, cx| {
                this.set_active(window.is_window_active(), cx);
            }),
        }
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active {
            self._leaving = None;
            self.set_focused(true, cx);
        } else if self.focused && self._leaving.is_none() {
            self._leaving = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LEAVE_DELAY).await;
                this.update(cx, |this, cx| this.set_focused(false, cx)).ok();
            }));
        }
    }

    fn set_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.focused != focused {
            self.focused = focused;
            cx.notify();
        }
    }
}
