use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{FocusTrapElement as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::button::{Button, IconButton};
use crate::overlay::shield;
use crate::smooth_scroll::SmoothScroll;
use lemon_theme::surface::raised;
use lemon_theme::tokens::{TextSize, Tokens};

#[cfg(test)]
mod tests;

const PAD: Pixels = px(20.);
const MARGIN: Pixels = px(24.);

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;
type OnFiles = Rc<dyn Fn(Vec<PathBuf>, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Dialog {
    id: &'static str,
    title: SharedString,
    description: Option<SharedString>,
    width: Pixels,
    focus: FocusHandle,
    shown: f32,
    closing: bool,
    scroll: Option<ScrollHandle>,
    children: Vec<AnyElement>,
    actions: Vec<Button>,
    on_dismiss: Handler,
    on_confirm: Option<Handler>,
    on_files: Option<OnFiles>,
}

impl Dialog {
    pub fn new(
        id: &'static str,
        title: impl Into<SharedString>,
        focus: &FocusHandle,
        shown: f32,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            description: None,
            width: px(440.),
            focus: focus.clone(),
            shown,
            closing: false,
            scroll: None,
            children: Vec::new(),
            actions: Vec::new(),
            on_dismiss: Rc::new(on_dismiss),
            on_confirm: None,
            on_files: None,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn closing(mut self, closing: bool) -> Self {
        self.closing = closing;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    pub fn action(mut self, action: Button) -> Self {
        self.actions.push(action);
        self
    }

    pub fn on_confirm(mut self, on_confirm: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(on_confirm));
        self
    }

    pub fn on_files(
        mut self,
        on_files: impl Fn(Vec<PathBuf>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_files = Some(Rc::new(on_files));
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let t = Tokens::get(cx);
        let scrim = black().opacity(self.shown * if t.is_dark() { 0.56 } else { 0.30 });
        let (close, dismiss, escape) = (
            self.on_dismiss.clone(),
            self.on_dismiss.clone(),
            self.on_dismiss,
        );
        let header = h_flex()
            .flex_none()
            .w_full()
            .px(PAD)
            .pt(PAD)
            .gap(px(12.))
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(TextSize::Heading)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .children(self.description.map(|description| {
                        div()
                            .text_size(TextSize::Label)
                            .text_color(t.ink_muted)
                            .child(description)
                    })),
            )
            .child(
                div().flex_none().mt(px(-4.)).mr(px(-6.)).child(
                    IconButton::new((self.id, 0usize), IconName::Close, "Close")
                        .on_click(move |_, window, cx| close(window, cx)),
                ),
            );
        let body = v_flex()
            .w_full()
            .px(PAD)
            .py(px(14.))
            .gap(px(14.))
            .children(self.children);
        let body = match self.scroll {
            Some(scroll) => SmoothScroll::new(
                (self.id, 1usize),
                &scroll,
                div()
                    .id((self.id, 2usize))
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(body),
            )
            .into_any_element(),
            None => body.into_any_element(),
        };
        let footer = (!self.actions.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .w_full()
                .px(PAD)
                .pb(PAD)
                .gap(px(8.))
                .justify_end()
                .children(self.actions)
        });
        let card = raised(cx)
            .id((self.id, 3usize))
            .role(Role::Dialog)
            .flex()
            .flex_col()
            .flex_none()
            .w(self.width)
            .max_w(viewport.width - MARGIN * 2.)
            .max_h(viewport.height - MARGIN * 2.)
            .mt(px((1. - self.shown) * 10.))
            .opacity(self.shown)
            .overflow_hidden()
            .text_color(t.ink)
            .occlude()
            .when_some(self.on_files, |card, on_files| {
                card.on_drop(move |dropped: &ExternalPaths, window, cx| {
                    on_files(dropped.paths().to_vec(), window, cx);
                })
            })
            .child(header)
            .child(body)
            .children(footer)
            .children(self.closing.then(shield))
            .focus_trap((self.id, 4usize), &self.focus);
        let (focus, on_confirm) = (self.focus.clone(), self.on_confirm);
        div()
            .id(self.id)
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(
                move |event, window, cx| match event.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        escape(window, cx);
                    }
                    "enter" if focus.is_focused(window) => {
                        if let Some(on_confirm) = &on_confirm {
                            cx.stop_propagation();
                            on_confirm(window, cx);
                        }
                    }
                    _ => {}
                },
            )
            .child(
                div()
                    .id((self.id, 5usize))
                    .absolute()
                    .inset_0()
                    .bg(scrim)
                    .when(!self.closing, |scrim| {
                        scrim
                            .occlude()
                            .on_click(move |_, window, cx| dismiss(window, cx))
                    }),
            )
            .child(card)
    }
}
