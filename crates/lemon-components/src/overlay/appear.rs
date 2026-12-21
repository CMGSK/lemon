use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use lemon_theme::motion::{self, Ramp};

#[derive(Clone)]
pub struct Appear {
    ramp: Rc<Cell<Ramp>>,
    leaving: Rc<Cell<bool>>,
    duration: Duration,
}

impl Appear {
    pub fn new(duration: Duration, cx: &App) -> Self {
        Self::from(0., duration, cx)
    }

    pub fn shown(duration: Duration, cx: &App) -> Self {
        Self::from(1., duration, cx)
    }

    fn from(from: f32, duration: Duration, cx: &App) -> Self {
        let now = cx.background_executor().now();
        Self {
            ramp: Rc::new(Cell::new(Ramp::new(from, 1., duration, now))),
            leaving: Rc::default(),
            duration,
        }
    }

    pub fn progress(&self, window: &Window, cx: &App) -> f32 {
        self.ramp.get().sample(window, cx)
    }

    pub fn leaving(&self) -> bool {
        self.leaving.get()
    }

    pub fn shield(&self) -> Option<Div> {
        self.leaving().then(super::shield)
    }

    fn leave(&self, cx: &App) -> Duration {
        let duration = motion::leaving(self.duration);
        let mut ramp = self.ramp.get();
        ramp.turn(0., duration, cx.background_executor().now());
        self.ramp.set(ramp);
        self.leaving.set(true);
        duration
    }
}

pub struct Popup {
    pub focus: FocusHandle,
    pub appear: Appear,
}

#[derive(Default)]
pub struct Leaving(Option<(AnyView, Task<()>)>);

impl Leaving {
    pub fn play<T: 'static>(
        &mut self,
        view: AnyView,
        appear: &Appear,
        slot: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) {
        if cx.reduce_motion() {
            self.0 = None;
            return;
        }
        let gone = cx.background_executor().timer(appear.leave(cx));
        App::notify(cx, view.entity_id());
        let finish = cx.spawn(async move |this, cx| {
            gone.await;
            this.update(cx, |this, cx| {
                slot(this).0 = None;
                cx.notify();
            })
            .ok();
        });
        self.0 = Some((view, finish));
    }

    pub fn view(&self) -> Option<AnyView> {
        self.0.as_ref().map(|(view, _)| view.clone())
    }
}
