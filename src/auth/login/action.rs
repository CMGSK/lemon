use gpui_kit::*;

use lemon_components::button::Button;

pub(super) fn submit(id: &'static str, label: &'static str, busy: bool) -> Button {
    Button::new(id, label)
        .primary()
        .large()
        .full_width()
        .busy(busy)
}

pub(super) fn below(link: Button) -> AnyElement {
    div().child(link.ghost()).into_any_element()
}
