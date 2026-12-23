use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::react_actions::ReactActions;
use crate::context_menu::DeleteHandler;
use crate::emoji::picker::recents;
use crate::widgets::HoverHandler;
use fluxer_model::ReactionEmoji;
use lemon_components::button::IconButton;
use lemon_components::control::Tone;
use lemon_components::emoji::EmojiGlyph;
use lemon_theme::surface::press_guard;
use lemon_theme::tokens::{ControlSize, Radius, Tokens};

const QUICK: usize = 3;
const GLYPH: Pixels = px(20.);
const PAD: f32 = 3.;
const RISE: Pixels = px(24.);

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

    pub fn on_delete(mut self, on_delete: Option<DeleteHandler>) -> Self {
        self.on_delete = on_delete;
        self
    }
}

impl RenderOnce for HoverToolbar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, button_radius) = (t.hover, t.radius(Radius::Control));
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measured = bounds.clone();
        let picker = self.actions.clone();
        let mut bar = div()
            .id("hover-toolbar")
            .absolute()
            .top(-RISE)
            .right(px(16.))
            .p(px(PAD))
            .bg(t.raised)
            .shadow(vec![t.control_bevel(), t.edge()])
            .rounded(t.radius_around(Radius::Control, PAD))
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
                                .size(ControlSize::Medium.height())
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(button_radius)
                                .cursor_pointer()
                                .hover(move |el| el.bg(hover))
                                .on_click(move |_, window, cx| {
                                    actions.toggle(reaction.clone(), window, cx);
                                })
                                .child(EmojiGlyph::new(emoji, GLYPH)),
                        )
                    },
                ))
                .child(div().w(px(1.)).h(px(18.)).mx(px(3.)).bg(t.hairline))
                .child(
                    div()
                        .on_prepaint(move |bounds, _, _| measured.set(bounds))
                        .child(
                            IconButton::new(
                                "toolbar-add-reaction",
                                IconName::FaceSlightlySmilingPlus,
                                "Add reaction",
                            )
                            .on_click(move |_, window, cx| picker.pick(bounds.get(), window, cx)),
                        ),
                )
                .when_some(self.on_delete, |bar, on_delete| {
                    bar.child(
                        IconButton::new("toolbar-delete", IconName::Trash, "Delete")
                            .tone(Tone::Danger)
                            .on_click(move |event, window, cx| {
                                on_delete(event.modifiers().shift, window, cx);
                            }),
                    )
                }),
        )
    }
}
