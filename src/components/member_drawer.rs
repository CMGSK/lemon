use std::time::Instant;

use gpui_kit::*;

use crate::components::member_list::MemberListView;
use crate::design::tokens::Tokens;

/// The member column's full open width.
pub(crate) const MEMBERS_WIDTH: f32 = 256.;

/// Critically-damped-feel spring so the drawer glides briskly (~190ms) without
/// overshooting width or reflowing member rows.
const STIFFNESS: f32 = 480.;
const DAMPING: f32 = 38.;

/// Isolated leaf view animating the member column's open/close slide
/// and fade. Costs zero frames at rest and keeps the inner column at a fixed
/// width so member rows never squish or re-wrap during the transition.
pub(crate) struct MemberDrawer {
    view: Option<Entity<MemberListView>>,
    target: f32,
    progress: f32,
    velocity: f32,
    last_frame: Option<Instant>,
}

impl MemberDrawer {
    pub(crate) fn new(open: bool) -> Self {
        let initial = if open { 1. } else { 0. };
        Self {
            view: None,
            target: initial,
            progress: initial,
            velocity: 0.,
            last_frame: None,
        }
    }

    pub(crate) fn set_view(
        &mut self,
        view: Option<Entity<MemberListView>>,
        cx: &mut Context<Self>,
    ) {
        let changed = match (&self.view, &view) {
            (Some(a), Some(b)) => a.entity_id() != b.entity_id(),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.view = view;
            cx.notify();
        }
    }

    /// Sets whether the drawer should be open. `instant = true` snaps without
    /// animating (used when switching panes, e.g. entering a voice call).
    pub(crate) fn set_open(&mut self, open: bool, instant: bool, cx: &mut Context<Self>) {
        let next = if open { 1. } else { 0. };
        if instant || cx.reduce_motion() {
            let changed = self.target != next || self.progress != next || self.last_frame.is_some();
            self.target = next;
            self.progress = next;
            self.velocity = 0.;
            self.last_frame = None;
            if changed {
                cx.notify();
            }
            return;
        }
        if self.target == next && self.last_frame.is_none() && (self.progress - next).abs() < 0.001
        {
            return;
        }
        self.target = next;
        if self.last_frame.is_none() {
            self.last_frame = Some(Instant::now());
        }
        cx.notify();
    }

    fn advance(&mut self, window: &mut Window, cx: &App) -> f32 {
        let Some(last) = self.last_frame else {
            return self.progress;
        };
        if cx.reduce_motion() {
            self.progress = self.target;
            self.velocity = 0.;
            self.last_frame = None;
            return self.progress;
        }
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(last)
            .as_secs_f32()
            .min(1. / 30.);
        self.last_frame = Some(now);
        if dt > 0. {
            let acc = (self.target - self.progress) * STIFFNESS - self.velocity * DAMPING;
            self.velocity += acc * dt;
            self.progress = (self.progress + self.velocity * dt).clamp(0., 1.);
        }
        if (self.target - self.progress).abs() < 0.002 && self.velocity.abs() < 0.02 {
            self.progress = self.target;
            self.velocity = 0.;
            self.last_frame = None;
        } else {
            window.request_animation_frame();
        }
        self.progress
    }
}

impl Render for MemberDrawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.advance(window, cx);
        let Some(view) = self.view.clone() else {
            return Empty.into_any_element();
        };
        if p <= 0.001 {
            return Empty.into_any_element();
        }
        let inner = div()
            .flex()
            .flex_col()
            .w(px(MEMBERS_WIDTH))
            .h_full()
            .border_l_1()
            .border_color(Tokens::get(cx).hairline)
            .opacity(p)
            .child(div().flex_1().min_h_0().child(view));
        div()
            .flex_none()
            .h_full()
            .w(px(MEMBERS_WIDTH * p))
            .overflow_hidden()
            .child(inner)
            .into_any_element()
    }
}
