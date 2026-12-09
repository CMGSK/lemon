use gpui_kit::*;

/// Generic event for closing an overlayed window
pub(super) struct OverlayCloseRequested;

pub(super) fn dismiss_listener<E: ?Sized, T: EventEmitter<OverlayCloseRequested>>(
    cx: &Context<T>,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    cx.listener(|_, _, _, cx| cx.emit(OverlayCloseRequested))
}

pub(super) fn close_on_escape<T: EventEmitter<OverlayCloseRequested>>(
    cx: &Context<T>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(|_, event: &KeyDownEvent, _, cx| {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            cx.emit(OverlayCloseRequested);
        }
    })
}

pub(super) fn backdrop<T: EventEmitter<OverlayCloseRequested>>(
    id: &'static str,
    cx: &Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(rgba(0x000000cc))
        .occlude()
        .on_click(dismiss_listener(cx))
}

pub(super) fn render<T: EventEmitter<OverlayCloseRequested>>(
    frame: Stateful<Div>,
    backdrop: Stateful<Div>,
    content: impl IntoElement,
    cx: &Context<T>,
) -> impl IntoElement {
    deferred(
        frame
            .on_key_down(close_on_escape(cx))
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(backdrop)
            .child(content),
    )
    .with_priority(1)
}
