use std::time::Instant;

use gpui_kit::*;

use super::MainView;
use lemon_components::overlay::{Appear, OverlayCloseRequested, Popup};

pub(super) struct OpenOverlay {
    pub view: AnyView,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    appear: Option<Appear>,
    _closed: Subscription,
}

impl MainView {
    pub(super) fn show_overlay<T: Render + EventEmitter<OverlayCloseRequested>>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(FocusHandle, &mut Window, &mut Context<T>) -> T,
    ) -> Option<Entity<T>> {
        if self.overlay.is_some() {
            return None;
        }
        let previous_focus = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.new(|cx| build(focus.clone(), window, cx));
        let closed = cx.subscribe_in(
            &view,
            window,
            |this, _, _: &OverlayCloseRequested, window, cx| this.close_overlay(window, cx),
        );
        self.overlay = Some(OpenOverlay {
            view: view.clone().into(),
            focus,
            previous_focus,
            appear: None,
            _closed: closed,
        });
        cx.notify();
        Some(view)
    }

    pub(super) fn show_popup<T: Render + EventEmitter<OverlayCloseRequested>>(
        &mut self,
        appear: Appear,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(Popup, &mut Window, &mut Context<T>) -> T,
    ) -> Option<Entity<T>> {
        let view = self.show_overlay(window, cx, |focus, window, cx| {
            let appear = appear.clone();
            build(Popup { focus, appear }, window, cx)
        })?;
        if let Some(overlay) = &mut self.overlay {
            overlay.appear = Some(appear);
        }
        Some(view)
    }

    pub(super) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        if let Some(cover) = &mut self.page_cover {
            cover.uncover(Instant::now(), cx.reduce_motion());
        }
        if let Some((card, user_id, beside)) = self.active_profile.take()
            && card.read(cx).dismissed_on_trigger()
        {
            self.suppressed_profile = Some((user_id, beside, Instant::now()));
        }
        if let Some((picker, beside)) = self.active_picker.take()
            && picker.read(cx).dismissed_on_trigger()
        {
            self.suppressed_picker = Some((beside, Instant::now()));
        }
        let taken = window
            .focused(cx)
            .is_some_and(|focused| !overlay.focus.contains(&focused, window));
        match &overlay.previous_focus {
            _ if taken => {}
            Some(previous) => previous.focus(window, cx),
            None => window.blur(cx),
        }
        if let Some(appear) = &overlay.appear {
            self.leaving
                .play(overlay.view, appear, |this| &mut this.leaving, cx);
        }
        cx.notify();
    }
}
