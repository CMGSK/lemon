use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::timeline::Row;
use lemon_components::overlay::shield;
use lemon_theme::motion::{self, Ramp};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    Above,
    Below,
}

#[derive(Clone)]
pub(super) struct Gone {
    pub row: Row,
    pub continues_group: bool,
}

struct Gap<K, T> {
    beside: K,
    side: Side,
    gone: T,
    full: Pixels,
    rest: Pixels,
    closing: Ramp,
}

pub(super) struct RowGaps<K, T>(Vec<Gap<K, T>>);

pub(super) struct OpenGap {
    side: Side,
    height: Pixels,
    fade: f32,
}

impl<K, T> Default for RowGaps<K, T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq, T> RowGaps<K, T> {
    pub fn open(
        &mut self,
        (beside, side): (K, Side),
        gone: T,
        (beside_height, gone_height): (Pixels, Pixels),
        cx: &App,
    ) {
        if cx.reduce_motion() {
            return;
        }
        let rest = self
            .0
            .iter()
            .find(|gap| gap.beside == beside)
            .map_or(beside_height, |gap| gap.rest);
        self.0.retain(|gap| gap.beside != beside);
        let now = cx.background_executor().now();
        self.0.push(Gap {
            beside,
            side,
            gone,
            full: beside_height + gone_height,
            rest,
            closing: Ramp::new(0., 1., motion::STANDARD, now),
        });
    }

    pub fn rekey(&mut self, from: &K, to: K) {
        if let Some(gap) = self.0.iter_mut().find(|gap| gap.beside == *from) {
            gap.beside = to;
        }
    }

    pub fn advance(&mut self, cx: &App, mut resized: impl FnMut(&K)) {
        let now = cx.background_executor().now();
        self.0.retain(|gap| {
            resized(&gap.beside);
            gap.closing.moving(now)
        });
    }

    pub fn beside(&self, key: &K, window: &Window, cx: &App) -> Option<(&T, OpenGap)> {
        let gap = self.0.iter().find(|gap| gap.beside == *key)?;
        let closed = gap.closing.sample(window, cx);
        (closed < 1.).then(|| {
            let open = OpenGap {
                side: gap.side,
                height: gap.full + (gap.rest - gap.full) * closed,
                fade: (1. - closed * 1.5).max(0.),
            };
            (&gap.gone, open)
        })
    }
}

impl OpenGap {
    pub fn around(
        &self,
        head: impl IntoElement,
        row: impl IntoElement,
        ghost: impl IntoElement,
    ) -> Div {
        let hole = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .opacity(self.fade)
            .child(div().absolute().top_0().left_0().right_0().child(ghost))
            .child(shield());
        let column = v_flex().w_full().min_h(self.height).child(head);
        match self.side {
            Side::Above => column.child(hole).child(row),
            Side::Below => column.child(row).child(hole),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
        Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    };

    use super::{RowGaps, Side};
    use lemon_theme::motion;

    const ROW: Pixels = px(40.);
    const GONE: Pixels = px(60.);

    struct Rows {
        gaps: RowGaps<u8, ()>,
        row_height: Pixels,
    }

    impl Render for Rows {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let row = div()
                .h(self.row_height)
                .w_full()
                .debug_selector(|| "row".into());
            let list = match self.gaps.beside(&1, window, cx) {
                Some((_, gap)) => gap.around(div(), row, div().h(GONE)),
                None => div().child(row),
            };
            div().size_full().child(
                div()
                    .absolute()
                    .top_0()
                    .w_full()
                    .debug_selector(|| "all".into())
                    .child(list),
            )
        }
    }

    fn rows(
        side: Side,
        row_height: Pixels,
        cx: &mut TestAppContext,
    ) -> (Entity<Rows>, &mut VisualTestContext) {
        let (rows, cx) = cx.add_window_view(move |_, cx| {
            let mut gaps = RowGaps::default();
            gaps.open((1, side), (), (ROW, GONE), cx);
            Rows { gaps, row_height }
        });
        (rows, cx)
    }

    fn measure(cx: &mut VisualTestContext) -> (Pixels, Pixels) {
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        let all = cx.debug_bounds("all").unwrap().size.height;
        (all, cx.debug_bounds("row").unwrap().top())
    }

    #[gpui_kit::test]
    fn the_gap_starts_as_tall_as_the_row_that_left_and_closes(cx: &mut TestAppContext) {
        let (_, cx) = rows(Side::Above, ROW, cx);
        assert_eq!(measure(cx), (ROW + GONE, GONE));
        cx.executor().advance_clock(motion::STANDARD / 3);
        let (all, top) = measure(cx);
        assert!(all < ROW + GONE && all > ROW);
        assert_eq!(all, top + ROW);
        cx.executor().advance_clock(motion::STANDARD);
        assert_eq!(measure(cx), (ROW, px(0.)));
        let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
        assert_eq!(asked, 0);
    }

    #[gpui_kit::test]
    fn a_gap_under_the_last_row_leaves_that_row_in_place(cx: &mut TestAppContext) {
        let (_, cx) = rows(Side::Below, ROW, cx);
        assert_eq!(measure(cx), (ROW + GONE, px(0.)));
    }

    #[gpui_kit::test]
    fn a_row_that_grew_a_header_takes_it_out_of_the_gap(cx: &mut TestAppContext) {
        let (_, cx) = rows(Side::Above, ROW + px(22.), cx);
        assert_eq!(measure(cx), (ROW + GONE, GONE - px(22.)));
    }
}
