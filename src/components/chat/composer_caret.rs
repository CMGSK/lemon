//! The composer's caret, drawn by us so it can glide: the text field's own
//! caret is painted clear, and this paints a [`CaretGlide`] where it would
//! have been.
//!
//! A leaf view, so the frames it asks for while gliding don't re-render the
//! composer. It goes after the text field, so it prepaints after it and reads
//! the caret the field laid out in the same frame, scroll included.

use std::time::Instant;

use gpui_kit::base::Theme;
use gpui_kit::base::input::InputEditorStyle;
use gpui_kit::component::input::TextareaState;
use gpui_kit::*;

use crate::design::caret_glide::{CaretFrame, CaretGlide};
use crate::design::tokens::Tokens;

/// The field's own caret. The field takes a fully clear color to mean "use
/// the text color", so this is the faintest one that is not.
const HIDDEN: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.,
    a: f32::MIN_POSITIVE,
};
/// Wider than the field's hairline caret, so it reads while moving.
const WIDTH: Pixels = px(2.);

pub struct ComposerCaret {
    input: Entity<TextareaState>,
    glide: CaretGlide,
    /// Repaints when the resting caret's blink next flips.
    blink: Task<()>,
    _input_changed: Subscription,
}

impl ComposerCaret {
    pub fn new(input: Entity<TextareaState>, cx: &mut Context<Self>) -> Self {
        input.update(cx, |input, _| {
            input.set_editor_style(InputEditorStyle {
                caret: HIDDEN,
                ..InputEditorStyle::default()
            })
        });
        Self {
            _input_changed: cx.observe(&input, |_, _, cx| cx.notify()),
            input,
            glide: CaretGlide::default(),
            blink: Task::ready(()),
        }
    }

    /// Where to draw the caret this frame and the field to clip it to, or
    /// `None` when the field shows no caret.
    fn frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(CaretFrame, Bounds<Pixels>)> {
        let input = self.input.read(cx);
        let geometry = input.prepaint_caret_geometry();
        let scroll = input.scroll_offset();
        let focused = input.focus_handle(cx).is_focused(window) && window.is_window_active();
        let Some(geometry) = geometry.filter(|_| focused) else {
            self.glide.reset();
            self.blink = Task::ready(());
            return None;
        };
        let mut target = geometry.cursor_bounds();
        target.size.width = target.size.width.max(WIDTH);
        let blink = Theme::global(cx).cursor_blink;
        let frame = self
            .glide
            .step(target, scroll, Instant::now(), cx.reduce_motion(), blink);
        if frame.animating {
            window.request_animation_frame();
        }
        self.blink = match frame.next_blink {
            Some(wait) => cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            }),
            None => Task::ready(()),
        };
        Some((frame, geometry.input_bounds()))
    }
}

impl Render for ComposerCaret {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = Tokens::get(cx).ink;
        let this = cx.entity();
        canvas(
            move |_, window, cx| this.update(cx, |this, cx| this.frame(window, cx)),
            move |_, frame, window, _| {
                if let Some((frame, field)) = frame {
                    paint(&frame, field, color, window);
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

fn paint(frame: &CaretFrame, field: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let corners = Corners::all(WIDTH / 2.);
    window.with_content_mask(Some(ContentMask { bounds: field }), |window| {
        for &(piece, opacity) in &frame.trail {
            window.paint_quad(fill(piece, color.opacity(opacity)).corner_radii(corners));
        }
        if frame.visible {
            // Moving, it keeps its fractional place so the glide stays
            // smooth; at rest it snaps to whole device pixels to stay crisp.
            let caret = if frame.animating {
                frame.caret
            } else {
                snap(frame.caret, window.scale_factor())
            };
            window.paint_quad(fill(caret, color).corner_radii(corners));
        }
    });
}

fn snap(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let x = (bounds.origin.x * scale).round() / scale;
    Bounds::new(point(x, bounds.origin.y), bounds.size)
}
