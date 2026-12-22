use gpui_kit::*;

use super::MainView;
use crate::chat::LemonWish;
use crate::lemonade::flood::{Drained, LemonFlood};
use crate::lemonade::juice::LemonJuice;

const WELCOME_LEMONS: usize = 8;

impl MainView {
    pub(super) fn sync_juice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lemon = LemonJuice::wanted(cx);
        if lemon != self.juice.is_some() {
            self.juice = lemon.then(|| cx.new(|cx| LemonJuice::new(window, cx)));
            cx.notify();
        }
    }

    pub(super) fn pour(&mut self, wish: &LemonWish, window: &mut Window, cx: &mut Context<Self>) {
        if self.flood.is_some() {
            return;
        }
        let lemon = wish.lemon;
        let flood = cx.new(|cx| LemonFlood::new(lemon, window, cx));
        let drained = cx.subscribe(&flood, move |this, _, _: &Drained, cx| {
            this.flood = None;
            if lemon {
                for _ in 0..WELCOME_LEMONS {
                    this.drop_lemon(cx);
                }
            }
            cx.notify();
        });
        self.flood = Some((flood, drained));
        cx.notify();
    }

    pub(super) fn drop_lemon(&mut self, cx: &mut Context<Self>) {
        if let Some(juice) = &self.juice {
            juice.update(cx, |juice, cx| juice.drop_lemon(cx));
        }
    }
}
