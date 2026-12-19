//! Lemon mode's pile: a lemon drops for each bit of typing, tumbling down
//! behind the rail and channels and piling up above the dock. It is there
//! only while Lemon mode is on, redraws only while a lemon moves, and stands
//! still while the window isn't focused.

mod pile;
mod sprite;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::design::tokens::{Palette, Tokens};

use pile::{Pile, Pose};

const FRAME: Duration = Duration::from_millis(33);

pub(crate) struct LemonJuice {
    pile: Pile,
    /// The area's size, measured as the pile paints.
    area: Rc<Cell<Option<Size<Pixels>>>>,
    last_tick: Option<Instant>,
    window: AnyWindowHandle,
    /// Runs only while lemons are awake or squeezing; stopped while at rest so
    /// an idle Lemon mode pile causes zero timer wakeups.
    ticker: Option<Task<()>>,
}

impl LemonJuice {
    /// Whether the look calls for a pile: only in Lemon mode.
    pub(crate) fn wanted(cx: &App) -> bool {
        Tokens::get(cx).look.palette == Palette::Lemon
    }

    pub(crate) fn drop_lemon(&mut self, cx: &mut Context<Self>) {
        self.sync_area();
        self.pile.drop_lemon();
        self.ensure_ticking(cx);
    }

    pub(crate) fn new(window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            pile: Pile::new(),
            area: Rc::default(),
            last_tick: None,
            window: window.window_handle(),
            ticker: None,
        }
    }

    fn sync_area(&mut self) -> bool {
        self.area.get().is_some_and(|area| {
            self.pile
                .set_size(f32::from(area.width), f32::from(area.height))
        })
    }

    fn ensure_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() || !self.pile.is_active() {
            return;
        }
        let window_handle = self.window;
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let keep = window_handle
                    .update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.tick(window, cx))
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !keep {
                    let _ = this.update(cx, |this, _| {
                        this.ticker = None;
                        this.last_tick = None;
                    });
                    break;
                }
            }
        }));
    }

    fn tick(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.sync_area();
        if !self.pile.is_active() {
            self.last_tick = None;
            return false;
        }
        if !window.is_window_active() {
            self.last_tick = None;
            return true;
        }
        let now = Instant::now();
        let dt = self.last_tick.map_or(FRAME, |last| now - last);
        self.last_tick = Some(now);
        if self.pile.step(dt.as_secs_f32()) {
            cx.notify();
        }
        self.pile.is_active()
    }
}

impl Render for LemonJuice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sync_area() {
            self.ensure_ticking(cx);
        }
        let poses: Vec<Pose> = self.pile.poses().collect();
        let area = self.area.clone();
        let view = cx.weak_entity();
        let has_lemons = !self.pile.is_empty();
        div().absolute().inset_0().overflow_hidden().child(
            canvas(
                move |bounds, _, cx| {
                    let prev = area.replace(Some(bounds.size));
                    if has_lemons && prev != Some(bounds.size) {
                        let view = view.clone();
                        cx.defer(move |cx| {
                            let _ = view.update(cx, |this, cx| {
                                if this.sync_area() {
                                    this.ensure_ticking(cx);
                                }
                            });
                        });
                    }
                },
                move |bounds, _, window, cx| {
                    for pose in &poses {
                        sprite::paint(pose, bounds.origin, window, cx);
                    }
                },
            )
            .size_full(),
        )
    }
}
