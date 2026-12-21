use gpui_kit::*;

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
