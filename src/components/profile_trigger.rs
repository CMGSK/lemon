use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, Placement};
use gpui_kit::*;

use crate::components::chat::Author;

/// Someone was clicked, to show their profile card beside what was clicked,
/// or pointed at, so it can load before the click.
#[derive(Clone)]
pub struct ProfileRequested {
    pub user: Author,
    /// Where the clicked element is in the window.
    pub beside: Bounds<Pixels>,
    /// Which side of `beside` the card prefers to open on.
    pub placement: Placement,
    pub gesture: Gesture,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gesture {
    Pointed { entered: bool },
    Clicked,
}

pub type ProfileHandler = Rc<dyn Fn(ProfileRequested, &mut App)>;

/// Has `view` emit the requests.
pub fn emit_from<T: EventEmitter<ProfileRequested>>(view: WeakEntity<T>) -> ProfileHandler {
    Rc::new(move |request, cx| {
        view.update(cx, |_, cx| cx.emit(request)).ok();
    })
}

/// Makes clicking `element` request `user`'s profile beside it, and pointing
/// at it say so ahead of the click.
pub fn opens_profile(
    element: Stateful<Div>,
    user: Author,
    on_request: ProfileHandler,
) -> Stateful<Div> {
    opens_profile_at(element, user, Placement::Right, on_request)
}

/// Same as [`opens_profile`], preferring to open the card above `element`
/// (e.g. from the bottom user dock).
pub fn opens_profile_above(
    element: Stateful<Div>,
    user: Author,
    on_request: ProfileHandler,
) -> Stateful<Div> {
    opens_profile_at(element, user, Placement::Top, on_request)
}

fn opens_profile_at(
    element: Stateful<Div>,
    user: Author,
    placement: Placement,
    on_request: ProfileHandler,
) -> Stateful<Div> {
    // A click reports the pointer but not the element, so its place is kept
    // from when it was laid out.
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measured = bounds.clone();
    let request = move |gesture| ProfileRequested {
        user: user.clone(),
        beside: bounds.get(),
        placement,
        gesture,
    };
    let (pointed, clicked) = (Rc::new(request), on_request.clone());
    let request = pointed.clone();
    element
        .cursor_pointer()
        .on_prepaint(move |bounds, _, _| measured.set(bounds))
        .on_hover(move |entered, _, cx| {
            on_request(pointed(Gesture::Pointed { entered: *entered }), cx)
        })
        .on_click(move |_, _, cx| clicked(request(Gesture::Clicked), cx))
}
