use std::rc::Rc;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::button::DISABLED;
use crate::control::{OnSelect, focusable, pressable};
use crate::field;
use lemon_theme::motion::Glide;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{ControlSize, Radius, Tokens};

type Say<T> = Box<dyn Fn(T) -> Option<&'static str>>;

#[derive(IntoElement)]
pub struct Segmented<T: Copy + PartialEq + 'static> {
    id: ElementId,
    options: Vec<(T, SharedString)>,
    selected: Option<T>,
    blocked: Option<Say<T>>,
    tips: Option<Say<T>>,
    full_width: bool,
    on_select: Option<OnSelect<T>>,
}

impl<T: Copy + PartialEq + 'static> Segmented<T> {
    pub fn new<L: Into<SharedString>>(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = (T, L)>,
        selected: impl Into<Option<T>>,
    ) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(|(v, l)| (v, l.into())).collect(),
            selected: selected.into(),
            blocked: None,
            tips: None,
            full_width: false,
            on_select: None,
        }
    }

    pub fn blocked(mut self, reason: impl Fn(T) -> Option<&'static str> + 'static) -> Self {
        self.blocked = Some(Box::new(reason));
        self
    }

    pub fn tips(mut self, tip: impl Fn(T) -> Option<&'static str> + 'static) -> Self {
        self.tips = Some(Box::new(tip));
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn on_select(mut self, on_select: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }
}

impl<T: Copy + PartialEq + 'static> RenderOnce for Segmented<T> {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, muted, ring) = (t.ink, t.ink_muted, t.accent_text);
        let size = ControlSize::Medium;
        let radius = t.radius_within(Radius::Control, field::PAD);
        let full_width = self.full_width;
        let chosen = self
            .options
            .iter()
            .position(|(value, _)| Some(*value) == self.selected);
        let glide = Glide::new();
        let segments: Vec<AnyElement> = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let active = chosen == Some(index);
                let reason = match active {
                    true => None,
                    false => self.blocked.as_deref().and_then(|reason| reason(value)),
                };
                let tip = reason.or_else(|| self.tips.as_deref().and_then(|tip| tip(value)));
                let selector = format!("{}-{index}", self.id);
                let segment = div()
                    .id((self.id.clone(), SharedString::from(index.to_string())))
                    .debug_selector(move || selector)
                    .role(Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .aria_disabled(reason.is_some())
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(size.height() - px(2. * field::PAD))
                    .px(px(size.padding()))
                    .rounded(radius)
                    .whitespace_nowrap()
                    .when(full_width, |segment| segment.flex_1().px(px(6.)))
                    .map(|segment| match (active, reason) {
                        (true, _) => segment
                            .text_color(ink)
                            .font_weight(FontWeight::MEDIUM)
                            .child(glide.mark()),
                        (_, Some(_)) => segment
                            .text_color(muted)
                            .opacity(DISABLED)
                            .cursor_not_allowed(),
                        _ => segment
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(ink)),
                    })
                    .when_some(tip, |segment, tip| segment.tip(tip))
                    .child(label);
                if reason.is_some() {
                    return segment.into_any_element();
                }
                let on_click = self.on_select.clone().map(|on_select| {
                    Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        on_select(value, window, cx);
                    }) as _
                });
                pressable(focusable(segment, Vec::new(), ring), on_click).into_any_element()
            })
            .collect();
        let track = h_flex()
            .flex_none()
            .h(size.height())
            .p(px(field::PAD))
            .gap(px(2.))
            .rounded(t.radius(Radius::Control))
            .bg(t.well)
            .shadow(vec![t.edge()])
            .text_size(size.text())
            .when(full_width, |track| track.w_full());
        glide.track(track, (self.id, "mark"), chosen, radius, cx, segments)
    }
}
