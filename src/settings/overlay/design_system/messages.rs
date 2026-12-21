use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::example::{Example, says};
use super::group::Group;
use lemon_components::button::Button;
use lemon_components::control::Tone;
use lemon_components::feedback::{EmptyState, Loading, Note, Notice};

pub(super) const GROUP: Group = Group {
    title: "Messages",
    terms: &[
        "notice",
        "error",
        "toast",
        "notification",
        "empty",
        "loading",
    ],
    examples,
};

fn examples(_: &mut Window, _: &mut App) -> Vec<AnyElement> {
    vec![
        Example::new("Notice")
            .note("Something the whole view should know.")
            .stacked()
            .child(Notice::new(Tone::Accent, "Your theme follows the system."))
            .child(Notice::new(Tone::Online, "Theme added."))
            .child(Notice::new(Tone::Idle, "Your connection is unstable."))
            .child(
                Notice::error("Couldn't load your friends.")
                    .title("Something went wrong")
                    .action(
                        Button::new("design-notice-retry", "Retry")
                            .small()
                            .on_click(says("Retry clicked")),
                    ),
            )
            .into_any_element(),
        Example::new("Note")
            .note("One line next to the thing it is about.")
            .stacked()
            .child(Note::new("Names can use letters, numbers and underscores."))
            .child(
                Note::error("Couldn't send.").action(
                    Button::new("design-note-retry", "Retry")
                        .small()
                        .on_click(says("Retry clicked")),
                ),
            )
            .into_any_element(),
        Example::new("Toast")
            .note("The result of something you just did.")
            .child(
                Button::new("design-toast-success", "Success").on_click(|_, window, cx| {
                    window.push_notification(Notification::success("Friend request sent."), cx);
                }),
            )
            .child(
                Button::new("design-toast-error", "Error").on_click(|_, window, cx| {
                    window.push_notification(Notification::error("Couldn't send it."), cx);
                }),
            )
            .into_any_element(),
        Example::new("Loading and empty")
            .stacked()
            .child(Loading::new().label("Joining…"))
            .child(EmptyState::new("No emoji match your search."))
            .into_any_element(),
    ]
}
