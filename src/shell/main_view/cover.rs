use std::time::Instant;

use gpui_kit::*;

use super::MainView;
use lemon_components::overlay::PageCovered;

impl MainView {
    pub(super) fn app_shown(&mut self, window: &mut Window, cx: &mut App) -> f32 {
        let (now, reduce_motion) = (Instant::now(), cx.reduce_motion());
        if self
            .page_cover
            .as_ref()
            .is_some_and(|cover| cover.lifted(now, reduce_motion))
        {
            self.page_cover = None;
        }
        let shown = match &self.page_cover {
            Some(cover) => {
                if cover.moving(now, reduce_motion) {
                    window.request_animation_frame();
                }
                cover.app_shown(now, reduce_motion)
            }
            None => 1.,
        };
        let covered = shown <= 0.;
        if cx.try_global::<PageCovered>().map(|c| c.0) != Some(covered) {
            cx.set_global(PageCovered(covered));
        }
        shown
    }
}
