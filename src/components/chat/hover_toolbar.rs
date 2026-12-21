//! The bar over a hovered message's top right corner: the latest emoji to
//! react with in one click, the picker for any other, and deleting.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::HoverHandler;
use crate::components::context_menu::DeleteHandler;
use crate::components::emoji_glyph::EmojiGlyph;
use crate::components::emoji_picker::recents;
use crate::components::react_actions::ReactActions;
use crate::design::surface::{
    Tip as _, icon_button_sized, plain_button_sized, press_guard, raised,
};
use crate::design::tokens::{Radius, Tokens};
use fluxer_client::ReactionEmoji;

/// Emoji the bar offers before the picker.
const QUICK: usize = 3;
const BUTTON: Pixels = px(30.);
const GLYPH: Pixels = px(20.);
const PAD: f32 = 3.;
/// How far the bar rises over the row above.
const RISE: Pixels = px(16.);

/// Splits a row's hover handler in two, one for the row and one for its bar,
/// that report hovered while the pointer is over either. The bar rises out
/// of the row's bounds, so pointing at it leaves the row's own hitbox.
pub fn share_hover(
    key: ElementId,
    on_hover: HoverHandler,
    window: &mut Window,
    cx: &mut App,
) -> (HoverHandler, HoverHandler) {
    let over = window.use_keyed_state(key, cx, |_, _| [false; 2]);
    let on_hover = Rc::new(on_hover);
    let part = move |which: usize| -> HoverHandler {
        let (over, on_hover) = (over.clone(), on_hover.clone());
        Box::new(move |hovered: &bool, window: &mut Window, cx: &mut App| {
            let either = over.update(cx, |over, _| {
                over[which] = *hovered;
                over[0] || over[1]
            });
            on_hover(&either, window, cx);
        })
    };
    (part(0), part(1))
}

#[derive(IntoElement)]
pub struct HoverToolbar {
    actions: ReactActions,
    on_hover: Option<HoverHandler>,
    on_delete: Option<DeleteHandler>,
}

impl HoverToolbar {
    pub fn new(actions: ReactActions) -> Self {
        Self {
            actions,
            on_hover: None,
            on_delete: None,
        }
    }

    pub fn on_hover(mut self, on_hover: Option<HoverHandler>) -> Self {
        self.on_hover = on_hover;
        self
    }

    /// Offers deleting it, as the menu does: Shift skips the confirmation.
    pub fn on_delete(mut self, on_delete: Option<DeleteHandler>) -> Self {
        self.on_delete = on_delete;
        self
    }
}

impl RenderOnce for HoverToolbar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, button_radius, danger) = (t.hover, t.radius(Radius::Control), t.danger);
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measured = bounds.clone();
        let picker = self.actions.clone();
        let mut bar = raised(cx)
            .id("hover-toolbar")
            .absolute()
            .top(-RISE)
            .right(px(16.))
            .p(px(PAD))
            .rounded(t.radius_around(Radius::Control, PAD))
            // Keeps the row above from taking the hover under the bar.
            .occlude();
        if let Some(on_hover) = self.on_hover {
            bar = bar.on_hover(on_hover);
        }
        bar.child(
            h_flex()
                .gap(px(2.))
                .items_center()
                .children(recents::quick(QUICK, cx).into_iter().enumerate().map(
                    |(index, emoji)| {
                        let actions = self.actions.clone();
                        let reaction = ReactionEmoji::unicode(emoji.clone());
                        press_guard(
                            div()
                                .id(("quick-react", index))
                                .size(BUTTON)
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(button_radius)
                                .cursor_pointer()
                                .hover(move |el| el.bg(hover))
                                .on_click(move |_, window, cx| {
                                    actions.toggle(reaction.clone(), window, cx)
                                })
                                .child(EmojiGlyph::new(emoji, GLYPH)),
                        )
                    },
                ))
                .child(div().w(px(1.)).h(px(18.)).mx(px(3.)).bg(t.hairline))
                .child(
                    icon_button_sized(
                        "toolbar-add-reaction",
                        IconName::FaceSlightlySmilingPlus,
                        18.,
                        cx,
                    )
                    .size(BUTTON)
                    .tip("Add reaction")
                    .on_prepaint(move |bounds, _, _| measured.set(bounds))
                    .on_click(move |_, window, cx| picker.pick(bounds.get(), window, cx)),
                )
                .when_some(self.on_delete, |bar, on_delete| {
                    bar.child(
                        plain_button_sized("toolbar-delete", IconName::Trash, 18., cx)
                            .size(BUTTON)
                            .hover(move |s| s.bg(hover).text_color(danger))
                            .tip("Delete")
                            .on_click(move |event, window, cx| {
                                on_delete(event.modifiers().shift, window, cx)
                            }),
                    )
                }),
        )
    }
}
