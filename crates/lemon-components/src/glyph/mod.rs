use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use lemon_theme::motion;

const SMALLEST: f32 = 0.25;

#[derive(IntoElement)]
pub struct IconSwap {
    from: IconName,
    to: IconName,
    amount: f32,
    size: Pixels,
}

impl IconSwap {
    pub fn new(from: IconName, to: IconName, amount: f32, size: Pixels) -> Self {
        Self {
            from,
            to,
            amount,
            size,
        }
    }
}

impl RenderOnce for IconSwap {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let still = cx.reduce_motion();
        let glyph = |icon: IconName, amount: f32| {
            let scale = match still {
                true => 1.,
                false => SMALLEST + (1. - SMALLEST) * amount,
            };
            (amount > 0.).then(|| {
                div().absolute().inset_0().opacity(amount).child(
                    Icon::new(icon).size(self.size).when(scale < 1., |icon| {
                        icon.transform(Transformation::scale(size(scale, scale)))
                    }),
                )
            })
        };
        div()
            .relative()
            .flex_none()
            .size(self.size)
            .children(glyph(self.from, 1. - self.amount))
            .children(glyph(self.to, self.amount))
    }
}

#[derive(IntoElement)]
pub struct Chevron {
    id: ElementId,
    open: bool,
    size: Pixels,
}

impl Chevron {
    pub fn new(id: impl Into<ElementId>, open: bool, size: Pixels) -> Self {
        Self {
            id: id.into(),
            open,
            size,
        }
    }
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let folded = motion::ease(self.id, !self.open, motion::STANDARD, window, cx);
        Icon::new(IconName::ChevronDown)
            .size(self.size)
            .flex_none()
            .rotate(radians(-std::f32::consts::FRAC_PI_2 * folded))
    }
}
