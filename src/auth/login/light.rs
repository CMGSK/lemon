use std::time::Instant;

use super::shading::Point;

const STIFFNESS: f32 = 165.;
const DAMPING: f32 = 19.;
const NEAR: f32 = 0.5;
const STILL_SPEED: f32 = 8.;
pub(super) const TRAIL_LEN: usize = 8;
const TRAIL_STEP: f32 = 14.;
const TRAIL_DECAY: f32 = 3.2;
pub(super) const MAX_RIPPLES: usize = 3;
pub(super) const RIPPLE_LIFE: f32 = 0.85;
const POKE_LIFE: f32 = 0.75;

#[derive(Clone, Copy, Default)]
pub(super) struct TrailKnot {
    pub at: Point,
    pub energy: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Ripple {
    pub origin: Point,
    pub age: f32,
    pub active: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct PointerState {
    pub at: Option<Point>,
    pub vel: Point,
    pub trail: [TrailKnot; TRAIL_LEN],
    pub ripples: [Ripple; MAX_RIPPLES],
    pub wobble: f32,
}

#[derive(Default)]
pub(super) struct Light {
    at: Option<Point>,
    aim: Option<Point>,
    vel: Point,
    trail: [TrailKnot; TRAIL_LEN],
    trail_head: usize,
    last_knot: Option<Point>,
    ripples: [Ripple; MAX_RIPPLES],
    ripple_head: usize,
    poke_age: Option<f32>,
    poke_dir: f32,
    last_step: Option<Instant>,
}

impl Light {
    #[cfg(test)]
    pub(super) fn at(&self) -> Option<Point> {
        self.at
    }

    pub(super) fn snapshot(&self) -> PointerState {
        let wobble = self.poke_age.map_or(0., |age| {
            if age >= POKE_LIFE {
                0.
            } else {
                (age * 24.).sin() * (-age * 5.2).exp() * self.poke_dir
            }
        });
        PointerState {
            at: self.at,
            vel: self.vel,
            trail: self.trail,
            ripples: self.ripples,
            wobble,
        }
    }

    pub(super) fn aim(&mut self, target: Point, glide: bool) -> bool {
        let was_still = !self.moving();
        self.aim = Some(target);
        if !glide || self.at.is_none() {
            self.at = Some(target);
            self.vel = (0., 0.);
            self.last_knot = Some(target);
        }
        was_still && self.moving()
    }

    pub(super) fn pulse(&mut self, origin: Point, glide: bool) -> bool {
        if !glide {
            return false;
        }
        let was_still = !self.moving();
        self.ripples[self.ripple_head] = Ripple {
            origin,
            age: 0.,
            active: true,
        };
        self.ripple_head = (self.ripple_head + 1) % MAX_RIPPLES;
        self.poke_age = Some(0.);
        self.poke_dir = if self.ripple_head.is_multiple_of(2) {
            1.
        } else {
            -1.
        };
        was_still && self.moving()
    }

    pub(super) fn step(&mut self, now: Instant) -> bool {
        let dt = self
            .last_step
            .map_or(1. / 60., |last| (now - last).as_secs_f32().min(0.05));
        self.last_step = Some(now);

        if let (Some(at), Some(aim)) = (self.at, self.aim) {
            let ax = (aim.0 - at.0) * STIFFNESS - self.vel.0 * DAMPING;
            let ay = (aim.1 - at.1) * STIFFNESS - self.vel.1 * DAMPING;
            self.vel.0 += ax * dt;
            self.vel.1 += ay * dt;
            let next = (at.0 + self.vel.0 * dt, at.1 + self.vel.1 * dt);
            let speed = self.vel.0.hypot(self.vel.1);
            if gap(next, aim) < NEAR && speed < STILL_SPEED {
                self.at = Some(aim);
                self.vel = (0., 0.);
            } else {
                self.at = Some(next);
                let should_drop = self
                    .last_knot
                    .is_none_or(|prev| gap(prev, next) >= TRAIL_STEP);
                if should_drop {
                    let energy = (speed / 950.).clamp(0.28, 1.);
                    self.trail[self.trail_head] = TrailKnot { at: next, energy };
                    self.trail_head = (self.trail_head + 1) % TRAIL_LEN;
                    self.last_knot = Some(next);
                }
            }
        }

        let decay = TRAIL_DECAY * dt;
        for knot in &mut self.trail {
            if knot.energy > 0. {
                knot.energy = (knot.energy - decay).max(0.);
            }
        }

        for ripple in &mut self.ripples {
            if ripple.active {
                ripple.age += dt;
                if ripple.age >= RIPPLE_LIFE {
                    ripple.active = false;
                }
            }
        }

        if let Some(age) = self.poke_age {
            let next = age + dt;
            self.poke_age = (next < POKE_LIFE).then_some(next);
        }

        let moving = self.moving();
        if !moving {
            self.last_step = None;
        }
        moving
    }

    fn moving(&self) -> bool {
        let spring_active = matches!(
            (self.at, self.aim),
            (Some(at), Some(aim))
                if gap(at, aim) >= NEAR || self.vel.0.hypot(self.vel.1) >= STILL_SPEED
        );
        let trail_active = self.trail.iter().any(|k| k.energy > 0.01);
        let ripples_active = self.ripples.iter().any(|r| r.active);
        spring_active || trail_active || ripples_active || self.poke_age.is_some()
    }
}

fn gap(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_first_aim_lands_at_once() {
        let mut light = Light::default();
        assert!(!light.aim((100., 50.), true));
        assert_eq!(light.at(), Some((100., 50.)));
    }

    #[test]
    fn later_aims_glide_there_and_stop() {
        let mut light = Light::default();
        light.aim((0., 0.), true);
        assert!(light.aim((100., 0.), true), "should ask to start stepping");
        let start = Instant::now();
        light.step(start);
        assert!(light.step(start + Duration::from_millis(16)));
        let x = light.at().unwrap().0;
        assert!(x > 0. && x < 100., "light jumped to {x}");
        let mut now = start;
        for _ in 0..180 {
            now += Duration::from_millis(16);
            if !light.step(now) {
                break;
            }
        }
        assert_eq!(light.at(), Some((100., 0.)));
    }

    #[test]
    fn without_glide_it_snaps() {
        let mut light = Light::default();
        light.aim((0., 0.), false);
        assert!(!light.aim((100., 0.), false));
        assert_eq!(light.at(), Some((100., 0.)));
    }

    #[test]
    fn pulse_launches_ripple_and_poke_wobble() {
        let mut light = Light::default();
        assert!(light.pulse((400., 300.), true));
        let start = Instant::now();
        light.step(start);
        assert!(light.step(start + Duration::from_millis(16)));
        let snap = light.snapshot();
        assert!(snap.ripples.iter().any(|r| r.active));
        assert!(snap.wobble.abs() > 0.);
    }
}
