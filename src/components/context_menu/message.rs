use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{card, row};
use crate::api::ReactionEmoji;
use crate::components::emoji_glyph::EmojiGlyph;
use crate::components::emoji_picker::recents;
use crate::components::react_actions::ReactActions;
use crate::design::tokens::{Radius, Tokens};

/// Emoji the menu offers in its top row.
const QUICK: usize = 4;
const QUICK_TILE: Pixels = px(36.);
const QUICK_GLYPH: Pixels = px(22.);

pub type ActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type DeleteHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// What a message's menu can do, for the message and every picture in it.
#[derive(Clone, Default)]
pub struct MessageActions {
    pub text: SharedString,
    pub on_reply: Option<ActionHandler>,
    pub on_edit: Option<ActionHandler>,
    pub on_delete: Option<DeleteHandler>,
}

pub(in crate::components) fn message_menu(
    element: Stateful<Div>,
    actions: MessageActions,
    react: Option<ReactActions>,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, window, cx| {
        let menu = card(menu);
        let menu = match &react {
            Some(react) => reaction_items(menu, react, window, cx),
            None => menu,
        };
        message_items(menu, &actions)
    })
}

pub(super) fn message_items(menu: PopupMenu, actions: &MessageActions) -> PopupMenu {
    let reply = row("Reply", IconName::Reply);
    let reply = match actions.on_reply.clone() {
        Some(on_reply) => reply.on_click(move |_, window, cx| on_reply(window, cx)),
        None => reply.disabled(),
    };
    let delete = row("Delete message", IconName::Trash).danger();
    let delete = match actions.on_delete.clone() {
        Some(on_delete) => {
            delete.on_click(move |event, window, cx| on_delete(event.modifiers().shift, window, cx))
        }
        None => delete.disabled(),
    };
    let menu = menu.when_some(actions.on_edit.clone(), |menu, on_edit| {
        menu.item(
            row("Edit message", IconName::Pencil)
                .on_click(move |_, window, cx| on_edit(window, cx)),
        )
    });
    menu.item(reply)
        .item(row("Forward", IconName::Forward).disabled())
        .separator()
        .when(!actions.text.is_empty(), |menu| {
            let text = actions.text.clone();
            menu.item(row("Copy text", IconName::Copy).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            }))
        })
        .item(row("Pin message", IconName::Pin).disabled())
        .when(actions.on_delete.is_some(), |menu| {
            menu.separator().item(delete)
        })
}

/// The latest emoji in a row, then the picker, opened where the menu was.
fn reaction_items(menu: PopupMenu, react: &ReactActions, window: &Window, cx: &App) -> PopupMenu {
    let quick = recents::quick(QUICK, cx);
    let at = Bounds::new(window.mouse_position(), size(px(1.), px(1.)));
    let row_react = react.clone();
    let picker = react.clone();
    menu.item(PopupMenuItem::element(move |_, cx| {
        let t = Tokens::get(cx);
        let hover = t.hover;
        h_flex()
            .w_full()
            .justify_between()
            .children(quick.iter().enumerate().map(|(index, emoji)| {
                let react = row_react.clone();
                let reaction = ReactionEmoji::unicode(emoji.clone());
                div()
                    .id(("menu-react", index))
                    .size(QUICK_TILE)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius(Radius::Control))
                    .bg(t.well)
                    .hover(move |el| el.bg(hover))
                    .on_click(move |_, window, cx| react.toggle(reaction.clone(), window, cx))
                    .child(EmojiGlyph::new(emoji.clone(), QUICK_GLYPH))
            }))
    }))
    .item(
        row("Add reaction", IconName::FaceSlightlySmilingPlus).on_click(move |_, window, cx| {
            // After the menu closes, so it doesn't take focus back from the picker.
            let picker = picker.clone();
            window.defer(cx, move |window, cx| picker.pick(at, window, cx));
        }),
    )
    .separator()
}
