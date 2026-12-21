use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

use crate::call::member_card::ASPECT_RATIO;
use lemon_components::overlay::shield;
use lemon_theme::motion::{self, Ramp};

const TILE_GAP: f32 = 12.;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    x: f32,
    y: f32,
    width: f32,
}

impl Place {
    fn toward(self, to: Self, amount: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * amount;
        Self {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            width: mix(self.width, to.width),
        }
    }
}

fn columns_and_width(count: usize, area: Size<Pixels>) -> (usize, f32) {
    let (width, height) = (f32::from(area.width), f32::from(area.height));
    let mut best = (1, 0.);
    for columns in 1..=count {
        let rows = count.div_ceil(columns);
        let by_width = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
        let by_height = (height - TILE_GAP * (rows - 1) as f32) / rows as f32 * ASPECT_RATIO;
        let tile = by_width.min(by_height).max(0.);
        if tile > best.1 {
            best = (columns, tile);
        }
    }
    best
}

fn places(count: usize, area: Size<Pixels>) -> impl Iterator<Item = Place> {
    let (columns, width) = columns_and_width(count, area);
    let height = width / ASPECT_RATIO;
    let rows = count.div_ceil(columns);
    let across = move |tiles: usize| tiles as f32 * (width + TILE_GAP) - TILE_GAP;
    let top = (f32::from(area.height) - rows as f32 * (height + TILE_GAP) + TILE_GAP) / 2.;
    (0..count).map(move |at| {
        let (row, column) = (at / columns, at % columns);
        let in_row = columns.min(count - row * columns);
        Place {
            x: (f32::from(area.width) - across(in_row)) / 2. + column as f32 * (width + TILE_GAP),
            y: top + row as f32 * (height + TILE_GAP),
            width,
        }
    })
}

struct Leaving<T> {
    tile: T,
    at: Place,
    fade: Ramp,
}

pub(super) struct TileGrid<T> {
    tiles: Vec<(SharedString, T)>,
    leaving: Vec<Leaving<T>>,
    from: HashMap<SharedString, Place>,
    glide: Option<Ramp>,
    placed: Rc<RefCell<HashMap<SharedString, Place>>>,
}

impl<T> Default for TileGrid<T> {
    fn default() -> Self {
        Self {
            tiles: Vec::new(),
            leaving: Vec::new(),
            from: HashMap::new(),
            glide: None,
            placed: Rc::default(),
        }
    }
}

impl<T: Clone + IntoElement + 'static> TileGrid<T> {
    pub fn set(&mut self, tiles: Vec<(SharedString, T)>, cx: &App) {
        let ids = |tiles: &[(SharedString, T)]| -> Vec<SharedString> {
            tiles.iter().map(|(id, _)| id.clone()).collect()
        };
        let (before, after) = (ids(&self.tiles), ids(&tiles));
        let gone = std::mem::replace(&mut self.tiles, tiles);
        if before == after || cx.reduce_motion() {
            return;
        }
        let now = cx.background_executor().now();
        let placed = std::mem::take(&mut *self.placed.borrow_mut());
        if !placed.is_empty() {
            self.from = placed;
        }
        self.glide = Some(Ramp::new(0., 1., motion::EXPRESSIVE, now));
        let fade = Ramp::new(1., 0., motion::leaving(motion::STANDARD), now);
        for (id, tile) in gone {
            if !after.contains(&id)
                && let Some(at) = self.from.get(&id).copied()
            {
                self.leaving.push(Leaving { tile, at, fade });
            }
        }
    }

    pub fn render(&mut self, window: &Window, cx: &App) -> impl IntoElement + use<T> {
        let now = cx.background_executor().now();
        self.leaving
            .retain(|leaving| leaving.fade.moving(now) && !cx.reduce_motion());
        let ghosts: Vec<_> = self
            .leaving
            .iter()
            .map(|leaving| {
                put(leaving.at, leaving.tile.clone())
                    .opacity(leaving.fade.sample(window, cx))
                    .child(shield())
            })
            .collect();
        let glide = self.glide.map_or(1., |glide| glide.sample(window, cx));
        let tiles: Vec<_> = self
            .tiles
            .iter()
            .map(|(id, tile)| (id.clone(), tile.clone(), self.from.get(id).copied()))
            .collect();
        let placed = self.placed.clone();
        container_query(move |area, _, _| {
            let mut placed = placed.borrow_mut();
            placed.clear();
            let places = places(tiles.len(), area);
            let tiles: Vec<_> = tiles
                .into_iter()
                .zip(places)
                .map(|((id, tile, from), to)| {
                    let at = from.map_or(to, |from| from.toward(to, glide));
                    placed.insert(id, at);
                    put(at, tile)
                })
                .collect();
            div()
                .relative()
                .size_full()
                .children(ghosts)
                .children(tiles)
        })
    }
}

fn put(at: Place, tile: impl IntoElement) -> Div {
    div()
        .absolute()
        .left(px(at.x))
        .top(px(at.y))
        .w(px(at.width))
        .child(tile)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        Context, Entity, IntoElement, ParentElement as _, Pixels, Render, SharedString, Size,
        Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    };

    use super::{ASPECT_RATIO, Place, TILE_GAP, TileGrid, columns_and_width, places};
    use lemon_theme::motion;

    fn area(width: f32, height: f32) -> Size<Pixels> {
        Size::new(px(width), px(height))
    }

    fn columns(count: usize, width: f32, height: f32) -> usize {
        columns_and_width(count, area(width, height)).0
    }

    #[test]
    fn tall_panes_stack_tiles() {
        assert_eq!(columns(3, 330., 600.), 1);
    }

    #[test]
    fn wide_panes_line_tiles_up() {
        assert_eq!(columns(3, 1040., 200.), 3);
    }

    #[test]
    fn square_panes_wrap_tiles() {
        assert_eq!(columns(3, 640., 380.), 2);
        assert_eq!(columns(4, 1000., 600.), 2);
    }

    #[test]
    fn tiles_stay_inside_and_apart() {
        let placed: Vec<Place> = places(5, area(800., 300.)).collect();
        for tile in &placed {
            assert!(tile.x >= 0. && tile.x + tile.width <= 800.01);
            assert!(tile.y >= 0. && tile.y + tile.width / ASPECT_RATIO <= 300.01);
        }
        let step = placed[1].x - placed[0].x;
        assert!((step - placed[0].width - TILE_GAP).abs() < 0.01);
    }

    #[test]
    fn a_short_last_row_is_centred() {
        let placed: Vec<Place> = places(3, area(640., 380.)).collect();
        assert_eq!(placed[2].x + placed[2].width / 2., 320.);
        assert!(places(0, area(640., 380.)).next().is_none());
    }

    #[derive(Clone, gpui_kit::IntoElement)]
    struct Card(&'static str);

    impl gpui_kit::RenderOnce for Card {
        fn render(self, _: &mut Window, _: &mut gpui_kit::App) -> impl IntoElement {
            use gpui_kit::InteractiveElement as _;
            div()
                .w_full()
                .aspect_ratio(ASPECT_RATIO)
                .debug_selector(|| self.0.into())
        }
    }

    struct Pane(TileGrid<Card>);

    impl Render for Pane {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(640.))
                .h(px(380.))
                .child(self.0.render(window, cx))
        }
    }

    fn cards(names: &[&'static str]) -> Vec<(SharedString, Card)> {
        names
            .iter()
            .map(|name| (SharedString::from(*name), Card(name)))
            .collect()
    }

    fn set(pane: &Entity<Pane>, names: &[&'static str], cx: &mut VisualTestContext) {
        pane.update(cx, |pane, cx| {
            pane.0.set(cards(names), cx);
            cx.notify();
        });
        frame(cx);
    }

    fn frame(cx: &mut VisualTestContext) -> usize {
        cx.update(|window, cx| {
            let asked = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            asked
        })
    }

    fn spot(name: &'static str, cx: &mut VisualTestContext) -> Option<(Pixels, Pixels)> {
        let bounds = cx.debug_bounds(name)?;
        Some((bounds.left(), bounds.size.width))
    }

    fn pane(cx: &mut TestAppContext) -> (Entity<Pane>, &mut VisualTestContext) {
        cx.add_window_view(|_, _| Pane(TileGrid::default()))
    }

    #[gpui_kit::test]
    fn someone_leaving_fades_in_place_while_the_rest_glide(cx: &mut TestAppContext) {
        let (pane, cx) = pane(cx);
        set(&pane, &["a", "b"], cx);
        let (a, b) = (spot("a", cx), spot("b", cx));

        set(&pane, &["b"], cx);
        assert_eq!(spot("a", cx), a);
        assert_eq!(spot("b", cx), b);
        cx.executor().advance_clock(motion::STANDARD / 3);
        frame(cx);
        assert_eq!(spot("a", cx), a);
        let halfway = spot("b", cx).unwrap();
        cx.executor().advance_clock(motion::EXPRESSIVE);
        frame(cx);
        frame(cx);
        assert_eq!(spot("a", cx), None);
        let alone = spot("b", cx).unwrap();
        assert!(alone.0 < halfway.0 && halfway.0 < b.unwrap().0);
        assert!(alone.1 > halfway.1 && halfway.1 > b.unwrap().1);
        assert_eq!(frame(cx), 0);
    }

    #[gpui_kit::test]
    fn two_people_leaving_in_one_frame_both_fade(cx: &mut TestAppContext) {
        let (pane, cx) = pane(cx);
        set(&pane, &["a", "b", "c"], cx);
        let before = (spot("a", cx), spot("b", cx));
        pane.update(cx, |pane, cx| {
            pane.0.set(cards(&["b", "c"]), cx);
            pane.0.set(cards(&["c"]), cx);
            cx.notify();
        });
        frame(cx);
        assert_eq!((spot("a", cx), spot("b", cx)), before);
    }

    #[gpui_kit::test]
    fn without_animations_the_grid_jumps_to_its_new_shape(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (pane, cx) = pane(cx);
        set(&pane, &["a", "b"], cx);
        let paired = spot("b", cx).unwrap();
        set(&pane, &["b"], cx);
        assert_eq!(spot("a", cx), None);
        assert!(spot("b", cx).unwrap().1 > paired.1);
        assert_eq!(frame(cx), 0);
    }
}
