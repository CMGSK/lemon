use std::rc::Rc;

use gpui_kit::*;

use fluxer_model::ReactionEmoji;

type Toggle = Rc<dyn Fn(ReactionEmoji, &mut Window, &mut App)>;
type Pick = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

#[derive(Clone)]
pub struct ReactActions {
    toggle: Toggle,
    pick: Pick,
}

impl ReactActions {
    pub fn new(
        toggle: impl Fn(ReactionEmoji, &mut Window, &mut App) + 'static,
        pick: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            toggle: Rc::new(toggle),
            pick: Rc::new(pick),
        }
    }

    pub fn toggle(&self, emoji: ReactionEmoji, window: &mut Window, cx: &mut App) {
        (self.toggle)(emoji, window, cx);
    }

    pub fn pick(&self, beside: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        (self.pick)(beside, window, cx);
    }
}
