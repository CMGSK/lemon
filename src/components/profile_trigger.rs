use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::*;

use crate::components::chat::Author;

/// Someone was clicked, to show their profile card beside what was clicked.
#[derive(Clone)]
pub struct ProfileRequested {
    pub user: Author,
    /// Where the clicked element is in the window.
    pub beside: Bounds<Pixels>,
}

pub type ProfileHandler = Rc<dyn Fn(ProfileRequested, &mut App)>;

/// Has `view` emit the requests.
pub fn emit_from<T: EventEmitter<ProfileRequested>>(view: WeakEntity<T>) -> ProfileHandler {
    Rc::new(move |request, cx| {
        view.update(cx, |_, cx| cx.emit(request)).ok();
    })
}

/// Makes clicking `element` request `user`'s profile.
pub fn opens_profile(
    element: Stateful<Div>,
    user: Author,
    on_request: ProfileHandler,
) -> Stateful<Div> {
    // A click reports the pointer but not the element, so its place is kept
    // from when it was laid out.
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measured = bounds.clone();
    element
        .cursor_pointer()
        .on_prepaint(move |bounds, _, _| measured.set(bounds))
        .on_click(move |_, _, cx| {
            let request = ProfileRequested {
                user: user.clone(),
                beside: bounds.get(),
            };
            on_request(request, cx);
        })
}
