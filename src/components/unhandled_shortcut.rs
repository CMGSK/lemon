//! Shortcuts pressed while no focused element binds them, such as Copy or
//! Paste with nothing focused after a click in the chat blurred the composer.

use gpui_kit::*;

/// Whether `event`, in `window`, pressed `action`'s shortcut and nothing
/// focused handled it.
pub fn pressed_unhandled(
    action: &dyn Action,
    event: &KeystrokeEvent,
    window: &Window,
    owner: AnyWindowHandle,
    cx: &App,
) -> bool {
    let modifiers = event.keystroke.modifiers;
    event.action.is_none()
        && (modifiers.control || modifiers.platform)
        && window.window_handle() == owner
        && cx
            .key_bindings()
            .borrow()
            .bindings_for_action(action)
            .any(|binding| {
                binding.match_keystrokes(std::slice::from_ref(&event.keystroke)) == Some(false)
            })
}
