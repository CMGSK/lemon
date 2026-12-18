//! The two-factor code as six boxes. One hidden input takes the typing,
//! so pasting a whole code works; the boxes only show what it holds.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::surface::capsule;
use crate::design::tokens::{CONTROL_RADIUS, Tokens};

pub(super) const DIGITS: usize = 6;
const BOX_WIDTH: f32 = 44.;
const BOX_HEIGHT: f32 = 52.;

/// The code's digits so far, without the spaces or dashes some apps show.
pub(super) fn digits(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_digit)
        .take(DIGITS)
        .collect()
}

/// Whether `text` could still be a code being typed or pasted: at most six
/// digits, with only spaces or dashes between them.
pub(super) fn plausible(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
        && text.chars().filter(char::is_ascii_digit).count() <= DIGITS
}

pub(super) fn boxes(state: &Entity<InputState>, input: Input, window: &Window, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let held = digits(&state.read(cx).value());
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let mono = cx.theme().mono_font_family.clone();
    let cells = (0..DIGITS).map(|index| {
        let digit = held.chars().nth(index);
        let current = focused && index == held.len().min(DIGITS - 1);
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(BOX_WIDTH))
            .h(px(BOX_HEIGHT))
            // A wider gap splits the code into two threes.
            .when(index == DIGITS / 2, |cell| cell.ml(px(8.)))
            .rounded(px(CONTROL_RADIUS + 2.))
            // The box the next digit goes in is lit like a picked segment.
            .map(|cell| {
                if current {
                    capsule(cell, cx)
                } else {
                    cell.bg(t.well).shadow(vec![t.edge()])
                }
            })
            .font_family(mono.clone())
            .text_xl()
            .font_semibold()
            .children(digit.map(String::from))
    });
    div().relative().flex().gap(px(8.)).children(cells).child(
        div()
            .absolute()
            .inset_0()
            .opacity(0.)
            .child(input.appearance(false).h_full()),
    )
}

#[cfg(test)]
mod tests {
    use super::{digits, plausible};

    #[test]
    fn pasted_codes_keep_only_their_digits() {
        assert_eq!(digits("123 456"), "123456");
        assert_eq!(digits("12-34"), "1234");
        assert_eq!(digits("1234567"), "123456");
    }

    #[test]
    fn only_digit_runs_pass_as_a_code_in_progress() {
        assert!(plausible(""));
        assert!(plausible("123 456"));
        assert!(!plausible("12a"));
        assert!(!plausible("1234567"));
    }
}
