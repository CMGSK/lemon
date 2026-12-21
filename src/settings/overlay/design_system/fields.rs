use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::example::Example;
use super::group::Group;
use lemon_components::card::section_label;
use lemon_components::field::{LockedField, TextArea, TextField};

pub(super) const GROUP: Group = Group {
    title: "Text fields",
    terms: &["input", "search", "text area"],
    examples,
};

struct Inputs {
    name: Entity<InputState>,
    search: Entity<InputState>,
    off: Entity<InputState>,
    long: Entity<TextareaState>,
}

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let inputs = window.use_keyed_state("design-inputs", cx, |window, cx| Inputs {
        name: cx.new(|cx| InputState::new(window, cx).default_value("Lemon")),
        search: cx.new(|cx| InputState::new(window, cx).placeholder("Search")),
        off: cx.new(|cx| InputState::new(window, cx).default_value("Can't change this")),
        long: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 5)
                .placeholder("Several lines of text")
        }),
    });
    let inputs = inputs.read(cx);
    let field = |label: &'static str, field: AnyElement| {
        v_flex()
            .min_w_0()
            .gap(px(6.))
            .child(section_label(label, cx))
            .child(field)
    };
    vec![
        Example::new("Single line")
            .child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(2)
                    .gap(px(16.))
                    .child(field(
                        "Text",
                        TextField::new(&inputs.name)
                            .label("Text")
                            .into_any_element(),
                    ))
                    .child(field(
                        "Search",
                        TextField::search(&inputs.search)
                            .label("Search")
                            .into_any_element(),
                    ))
                    .child(field(
                        "Disabled",
                        TextField::new(&inputs.off)
                            .label("Disabled")
                            .disabled(true)
                            .into_any_element(),
                    ))
                    .child(field(
                        "Read only",
                        LockedField::new("lemon#0001").into_any_element(),
                    )),
            )
            .into_any_element(),
        Example::new("Text area")
            .child(TextArea::new(&inputs.long, "Text area", px(84.)))
            .into_any_element(),
    ]
}
