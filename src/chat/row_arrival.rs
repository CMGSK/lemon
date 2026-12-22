use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::*;

use lemon_theme::motion::{self, Ramp};

struct Coming<K> {
    key: K,
    ramp: Ramp,
    height: Rc<Cell<Pixels>>,
}

pub(super) struct RowArrivals<K>(Vec<Coming<K>>);

pub(super) struct Arrival {
    shown: f32,
    height: Rc<Cell<Pixels>>,
}

impl<K> Default for RowArrivals<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq> RowArrivals<K> {
    pub fn start(&mut self, key: K, cx: &App) {
        if cx.reduce_motion() {
            return;
        }
        let now = cx.background_executor().now();
        self.0.push(Coming {
            key,
            ramp: Ramp::new(0., 1., motion::SLIDE, now).eased(motion::ease_in_out),
            height: Rc::default(),
        });
    }

    pub fn rekey(&mut self, from: &K, to: K) {
        if let Some(coming) = self.0.iter_mut().find(|coming| coming.key == *from) {
            coming.key = to;
        }
    }

    pub fn advance(&mut self, cx: &App, resized: impl Fn(&K)) {
        let now = cx.background_executor().now();
        self.0.retain(|coming| {
            resized(&coming.key);
            coming.ramp.moving(now)
        });
    }

    pub fn of(&self, key: &K, window: &Window, cx: &App) -> Option<Arrival> {
        let coming = self.0.iter().find(|coming| coming.key == *key)?;
        let shown = coming.ramp.sample(window, cx);
        (shown < 1.).then(|| Arrival {
            shown,
            height: coming.height.clone(),
        })
    }
}

impl Arrival {
    pub fn around(self, row: impl IntoElement, foot: Pixels) -> Div {
        let room = (self.height.get() - foot).max(px(0.)) * self.shown + foot;
        let height = self.height;
        v_flex()
            .w_full()
            .h(room)
            .overflow_hidden()
            .opacity(self.shown)
            .on_children_prepainted(move |rows, _, _| {
                if let Some(row) = rows.first() {
                    height.set(row.size.height);
                }
            })
            .child(div().w_full().flex_none().child(row))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
        Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    };

    use super::RowArrivals;
    use lemon_theme::motion;

    const FOOT: Pixels = px(16.);
    const ROW: Pixels = px(76.);

    struct Rows(RowArrivals<u8>);

    impl Render for Rows {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let row = div().h(ROW).w_full().debug_selector(|| "row".into());
            let row = match self.0.of(&1, window, cx) {
                Some(arrival) => arrival.around(row, FOOT),
                None => div().child(row),
            };
            div()
                .size_full()
                .child(div().w_full().debug_selector(|| "room".into()).child(row))
        }
    }

    fn frame(cx: &mut VisualTestContext) -> (Pixels, usize) {
        let asked = cx.update(|window, cx| {
            let asked = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            asked
        });
        assert_eq!(cx.debug_bounds("row").unwrap().size.height, ROW);
        (cx.debug_bounds("room").unwrap().size.height, asked)
    }

    #[gpui_kit::test]
    fn the_room_opens_from_the_foot_to_the_whole_row(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, cx| {
            let mut arrivals = RowArrivals::default();
            arrivals.start(1, cx);
            Rows(arrivals)
        });
        assert_eq!(frame(cx).0, FOOT);
        cx.executor().advance_clock(motion::SLIDE / 4);
        let early = frame(cx).0 - FOOT;
        assert!(early > px(0.) && early < (ROW - FOOT) / 4.);
        cx.executor().advance_clock(motion::SLIDE / 4);
        let half = frame(cx).0 - FOOT;
        assert!((half - (ROW - FOOT) / 2.).abs() < px(1.));
        cx.executor().advance_clock(motion::SLIDE);
        assert_eq!(frame(cx).0, ROW);
        assert_eq!(frame(cx).1, 0);
    }

    #[gpui_kit::test]
    fn without_animations_the_row_is_simply_there(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, cx) = cx.add_window_view(|_, cx| {
            let mut arrivals = RowArrivals::default();
            arrivals.start(1, cx);
            Rows(arrivals)
        });
        assert_eq!(frame(cx), (ROW, 0));
    }
}
