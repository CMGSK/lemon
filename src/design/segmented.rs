//! A segmented pill selector (`Light | Dark`): a recessed track with a lit
//! capsule that glides to the active choice.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::glide::Glide;
use crate::design::surface::Tip as _;
use crate::design::tokens::{Radius, Tokens};

pub struct Segmented<T: 'static> {
    id: &'static str,
    options: Vec<(T, SharedString)>,
    selected: T,
    blocked: Option<Box<dyn Fn(T) -> Option<&'static str>>>,
    stretch: bool,
}

pub fn segmented<T: Copy + PartialEq + 'static, L: Into<SharedString>>(
    id: &'static str,
    options: impl IntoIterator<Item = (T, L)>,
    selected: T,
) -> Segmented<T> {
    Segmented {
        id,
        options: options.into_iter().map(|(v, l)| (v, l.into())).collect(),
        selected,
        blocked: None,
        stretch: false,
    }
}

impl<T: Copy + PartialEq + 'static> Segmented<T> {
    /// Dims the choices it gives a reason for, which then can't be picked.
    pub fn blocked(mut self, reason: impl Fn(T) -> Option<&'static str> + 'static) -> Self {
        self.blocked = Some(Box::new(reason));
        self
    }

    /// Fills its parent's width, sharing it out evenly.
    pub fn stretch(mut self) -> Self {
        self.stretch = true;
        self
    }

    pub fn build(
        self,
        cx: &App,
        on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
    ) -> Div {
        let t = Tokens::get(cx);
        let (ink, muted, faint) = (t.ink, t.ink_muted, t.ink_faint);
        let seg_r = t.radius(Radius::Control);
        let Self {
            id,
            options,
            selected,
            blocked,
            stretch,
        } = self;
        let glide = Glide::new();
        let chosen = options.iter().position(|(value, _)| *value == selected);
        let track = h_flex()
            .p(px(3.))
            .gap(px(2.))
            .rounded(t.radius_around(Radius::Control, 3.))
            .bg(t.well)
            .shadow(vec![t.edge()])
            .when(stretch, |track| track.w_full());
        let segments: Vec<AnyElement> = options
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let active = value == selected;
                let reason = blocked.as_deref().and_then(|f| f(value));
                let on_select = on_select.clone();
                div()
                    .id((id, index))
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(seg_r)
                    .text_size(px(13.))
                    .whitespace_nowrap()
                    .when(stretch, |seg| seg.flex_1().px(px(6.)))
                    .relative()
                    .map(|seg| match reason {
                        _ if active => seg
                            .text_color(ink)
                            .font_weight(FontWeight::MEDIUM)
                            .child(glide.mark()),
                        Some(reason) => seg.text_color(faint).opacity(0.55).tip(reason),
                        None => seg
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(ink)),
                    })
                    .when(reason.is_none(), |seg| {
                        seg.on_click(move |_, window, cx| on_select(value, window, cx))
                    })
                    .child(label)
                    .into_any_element()
            })
            .collect();
        glide.track(track, (id, usize::MAX), chosen, seg_r, cx, segments)
    }
}
