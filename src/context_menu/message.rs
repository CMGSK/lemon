use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{card, row};
use crate::chat::react_actions::ReactActions;
use crate::emoji::picker::recents;
use fluxer_model::ReactionEmoji;
use lemon_components::control::clickable;
use lemon_components::emoji::EmojiGlyph;
use lemon_theme::tokens::{Radius, Tokens};

const QUICK: usize = 4;
const QUICK_TILE: Pixels = px(36.);
const QUICK_GLYPH: Pixels = px(22.);

pub type ReplyHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type DeleteHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(Clone, Default)]
pub struct MessageActions {
    pub text: SharedString,
    pub on_reply: Option<ReplyHandler>,
    pub on_delete: Option<DeleteHandler>,
}

pub(crate) fn message_menu(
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
    menu.item(row("Edit message", IconName::Pencil).disabled())
        .item(reply)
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

fn reaction_items(menu: PopupMenu, react: &ReactActions, window: &Window, cx: &App) -> PopupMenu {
    let quick = recents::quick(QUICK, cx);
    let at = Bounds::new(window.mouse_position(), size(px(1.), px(1.)));
    let menu_focus = menu.focus_handle(cx);
    let row_react = react.clone();
    let picker = react.clone();
    // The emoji buttons handle interaction for the strip.
    let shortcuts = PopupMenuItem::element(move |_, cx| {
        let t = Tokens::get(cx);
        let hover = t.hover;
        h_flex()
            .w_full()
            .justify_between()
            .children(quick.iter().enumerate().map(|(index, emoji)| {
                let react = row_react.clone();
                let menu_focus = menu_focus.clone();
                let reaction = ReactionEmoji::unicode(emoji.clone());
                clickable(
                    div()
                        .id(("menu-react", index))
                        .size(QUICK_TILE)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius(Radius::Control))
                        .bg(t.well)
                        .hover(move |el| el.bg(hover))
                        .child(EmojiGlyph::new(emoji.clone(), QUICK_GLYPH)),
                    emoji.clone(),
                    cx,
                    move |_, window, cx| {
                        react.toggle(reaction.clone(), window, cx);
                        menu_focus.dispatch_action(&Cancel, window, cx);
                    },
                )
            }))
    })
    .disabled(true);
    menu.item(shortcuts)
        .item(
            row("Add reaction", IconName::FaceSlightlySmilingPlus).on_click(
                move |_, window, cx| {
                    let picker = picker.clone();
                    window.defer(cx, move |window, cx| picker.pick(at, window, cx));
                },
            ),
        )
        .separator()
}
