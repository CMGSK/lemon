//! The lemons of Lemon mode. Each one typed drops in from above the area,
//! tumbles, knocks into the others and piles up on its floor. Once the pile
//! is full, the oldest lemon is squeezed away to make room for each new one.
//! Lemons that lie still fall asleep, so a quiet pile costs nothing to draw.
//!
//! Lemons collide as circles; positions are pixels from the area's top left,
//! at each lemon's centre.

use std::f32::consts::TAU;

const MAX_LEMONS: usize = 60;
const GRAVITY: f32 = 1800.;
const STEP: f32 = 1. / 240.;
const MAX_FRAME: f32 = 0.05;
/// How much speed survives a bounce.
const BOUNCE: f32 = 0.35;
/// How much sliding a touch turns into spin and drag.
const GRIP: f32 = 0.3;
/// Seconds a squeeze takes.
const SQUEEZE: f32 = 0.35;
/// A lemon that moves less than this many pixels in a frame looks still.
const STILL: f32 = 0.25;
/// A lemon that moves more than this many pixels in a frame wakes the
/// lemons it touches. Smaller jitters settle on their own.
const STIR: f32 = 1.;
/// How much of a lemon's spin survives each touch.
const SPIN_KEPT: f32 = 0.9;
/// Closing speed, in pixels a second, that counts as a knock rather than
/// a lemon resting on another.
const KNOCK: f32 = 60.;
/// How much speed survives each step of lemons merely resting together:
/// the friction that lets a pile hold its slopes instead of flowing flat.
const RESTING_KEPT: f32 = 0.95;
/// Seconds a lemon must lie still before it falls asleep. A sleeping lemon
/// stops moving, so the pile stops redrawing, until something knocks it.
const SETTLE: f32 = 0.5;

pub(super) struct Pile {
    lemons: Vec<Lemon>,
    width: f32,
    height: f32,
    rng: fastrand::Rng,
    /// Reusable per-step scratch buffers so physics ticks perform zero
    /// heap allocations.
    before: Vec<(f32, f32, f32)>,
    moved: Vec<f32>,
    calm: Vec<bool>,
    settled: Vec<bool>,
    stirring: Vec<bool>,
}

struct Lemon {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    angle: f32,
    spin: f32,
    r: f32,
    leaf: bool,
    /// How far through being squeezed away, 0 to 1; `None` while whole.
    squeezed: Option<f32>,
    /// Seconds it has lain still.
    calm: f32,
    asleep: bool,
}

/// Where and how to draw one lemon this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    /// Half its length and half its girth.
    pub long: f32,
    pub wide: f32,
    pub leaf: bool,
}

impl Pile {
    pub(super) fn new() -> Self {
        Self::with_rng(fastrand::Rng::new())
    }

    fn with_rng(rng: fastrand::Rng) -> Self {
        Self {
            lemons: Vec::new(),
            width: 0.,
            height: 0.,
            rng,
            before: Vec::new(),
            moved: Vec::new(),
            calm: Vec::new(),
            settled: Vec::new(),
            stirring: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lemons.is_empty()
    }

    /// True while at least one lemon is awake or being squeezed away.
    pub(super) fn is_active(&self) -> bool {
        self.lemons
            .iter()
            .any(|lemon| !lemon.asleep || lemon.squeezed.is_some())
    }

    /// Updates the pile's area, waking sleeping lemons if the box resized so
    /// they settle onto the new floor and walls.
    pub(super) fn set_size(&mut self, width: f32, height: f32) -> bool {
        let resized = (self.width - width).abs() > 0.5 || (self.height - height).abs() > 0.5;
        self.width = width;
        self.height = height;
        if resized && !self.lemons.is_empty() {
            for lemon in &mut self.lemons {
                lemon.wake();
            }
            return true;
        }
        false
    }

    /// Advances `dt` seconds. True when anything changed that needs drawing.
    pub(super) fn step(&mut self, dt: f32) -> bool {
        if self.width <= 0. || self.height <= 0. || !self.is_active() {
            return false;
        }
        let dt = dt.min(MAX_FRAME);
        let mut changed = false;
        for lemon in &mut self.lemons {
            if let Some(progress) = &mut lemon.squeezed {
                *progress += dt / SQUEEZE;
                changed = true;
            }
        }
        self.lemons
            .retain(|lemon| lemon.squeezed.is_none_or(|progress| progress < 1.));
        self.before.clear();
        self.before.extend(self.lemons.iter().map(Lemon::place));
        let mut left = dt;
        while left > 0. {
            let h = left.min(STEP);
            self.integrate(h);
            left -= h;
        }
        self.moved.clear();
        self.moved.extend(
            self.lemons
                .iter()
                .zip(&self.before)
                .map(|(lemon, &was)| lemon.moved_since(was)),
        );
        changed |= self.moved.iter().any(|&by| by > STILL);
        for (lemon, &by) in self.lemons.iter_mut().zip(&self.moved) {
            if by > STILL {
                lemon.wake();
            } else {
                lemon.calm += dt;
            }
        }
        self.fall_asleep();
        self.stirring.clear();
        self.stirring.extend(
            self.lemons
                .iter()
                .zip(&self.moved)
                .map(|(lemon, &by)| by > STIR || lemon.squeezed.is_some()),
        );
        self.wake_neighbours();
        changed
    }

    /// Puts to sleep each calm lemon whose neighbours are all calm too.
    /// Touching lemons nod off together: one sleeping alone would stop
    /// giving way and shove the others.
    fn fall_asleep(&mut self) {
        self.calm.clear();
        self.calm
            .extend(self.lemons.iter().map(|l| l.calm >= SETTLE));
        self.settled.clear();
        let lemons = &self.lemons;
        let calm = &self.calm;
        self.settled.extend((0..lemons.len()).map(|i| {
            calm[i]
                && lemons
                    .iter()
                    .zip(calm)
                    .enumerate()
                    .all(|(j, (other, &still))| j == i || still || !lemons[i].touches(other))
        }));
        for (lemon, &settled) in self.lemons.iter_mut().zip(&self.settled) {
            if settled && !lemon.asleep {
                lemon.asleep = true;
                (lemon.vx, lemon.vy, lemon.spin) = (0., 0., 0.);
            }
        }
    }

    /// Wakes every lemon touching one that stirred, so nothing is left
    /// resting on a lemon that has moved or is being squeezed away.
    fn wake_neighbours(&mut self) {
        let stirring = &self.stirring;
        for i in 0..self.lemons.len() {
            let (head, tail) = self.lemons.split_at_mut(i + 1);
            let a = &mut head[i];
            for (b, &b_stirred) in tail.iter_mut().zip(&stirring[i + 1..]) {
                if stirring[i] != b_stirred && a.touches(b) {
                    a.wake();
                    b.wake();
                }
            }
        }
    }

    pub(super) fn poses(&self) -> impl Iterator<Item = Pose> + '_ {
        self.lemons.iter().map(|lemon| {
            let p = lemon.squeezed.unwrap_or(0.);
            let shrink = 1. - p * p;
            Pose {
                x: lemon.x,
                y: lemon.y,
                angle: lemon.angle,
                long: lemon.r * 1.12 * (1. + 0.4 * p) * shrink,
                wide: lemon.r * 0.9 * (1. - p) * shrink,
                leaf: lemon.leaf && p == 0.,
            }
        })
    }

    /// Drops a fresh lemon in from above, squeezing the oldest away when
    /// the pile is full. Nothing drops before the area has a size.
    pub(super) fn drop_lemon(&mut self) {
        if self.width <= 0. || self.height <= 0. {
            return;
        }
        let mut whole = self.lemons.iter_mut().filter(|l| l.squeezed.is_none());
        if let Some(oldest) = whole.next()
            && whole.count() + 1 >= MAX_LEMONS
        {
            oldest.squeezed = Some(0.);
        }
        let rng = &mut self.rng;
        let r = 12. + rng.f32() * 5.;
        self.lemons.push(Lemon {
            x: r + rng.f32() * (self.width - 2. * r).max(0.),
            y: -r - 10.,
            vx: (rng.f32() - 0.5) * 160.,
            vy: rng.f32() * 100.,
            angle: rng.f32() * TAU,
            spin: (rng.f32() - 0.5) * 6.,
            r,
            leaf: rng.bool(),
            squeezed: None,
            calm: 0.,
            asleep: false,
        });
    }

    fn integrate(&mut self, h: f32) {
        for lemon in self.lemons.iter_mut().filter(|l| !l.asleep()) {
            lemon.vy += GRAVITY * h;
            lemon.x += lemon.vx * h;
            lemon.y += lemon.vy * h;
            lemon.angle += lemon.spin * h;
            lemon.spin *= 1. - 0.6 * h;
        }
        for i in 0..self.lemons.len() {
            let (head, tail) = self.lemons.split_at_mut(i + 1);
            let a = &mut head[i];
            for b in tail {
                collide(a, b);
            }
        }
        let (width, height) = (self.width, self.height);
        for lemon in self.lemons.iter_mut().filter(|l| !l.asleep()) {
            walls(lemon, width, height, h);
        }
    }
}

fn walls(lemon: &mut Lemon, width: f32, height: f32, h: f32) {
    let r = lemon.radius();
    if lemon.y + r > height {
        lemon.y = height - r;
        if lemon.vy > 0. {
            lemon.vy = -lemon.vy * BOUNCE;
        }
        // Rolls along the floor, slowing as it goes.
        lemon.vx *= 1. - 3. * h;
        lemon.spin = lemon.vx / r;
    }
    if lemon.x - r < 0. {
        lemon.x = r;
        lemon.vx = lemon.vx.abs() * BOUNCE;
    }
    if lemon.x + r > width {
        lemon.x = width - r;
        lemon.vx = -lemon.vx.abs() * BOUNCE;
    }
}

impl Lemon {
    /// Shrinks as it is squeezed away, so the pile settles into the gap.
    fn radius(&self) -> f32 {
        self.r * (1. - self.squeezed.unwrap_or(0.))
    }

    fn asleep(&self) -> bool {
        self.asleep
    }

    fn wake(&mut self) {
        self.calm = 0.;
        self.asleep = false;
    }

    /// How much of a touch it takes: none while asleep.
    fn give(&self) -> f32 {
        if self.asleep() { 0. } else { 1. }
    }

    fn touches(&self, other: &Lemon) -> bool {
        let (dx, dy) = (other.x - self.x, other.y - self.y);
        let reach = self.radius() + other.radius() + 1.;
        dx * dx + dy * dy < reach * reach
    }

    fn place(&self) -> (f32, f32, f32) {
        (self.x, self.y, self.angle)
    }

    /// How many pixels it moved since `was`, counting the turn at its rim.
    fn moved_since(&self, (x, y, angle): (f32, f32, f32)) -> f32 {
        (self.x - x)
            .hypot(self.y - y)
            .max((self.angle - angle).abs() * self.r)
    }
}

fn collide(a: &mut Lemon, b: &mut Lemon) {
    if a.asleep() && b.asleep() {
        return;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let reach = a.radius() + b.radius();
    let dist_sq = dx * dx + dy * dy;
    if dist_sq >= reach * reach || dist_sq == 0. {
        return;
    }
    let dist = dist_sq.sqrt();
    let (nx, ny) = (dx / dist, dy / dist);
    let (rx, ry) = (b.vx - a.vx, b.vy - a.vy);
    let closing = rx * nx + ry * ny;
    let knocked = closing < -KNOCK;
    if knocked {
        a.wake();
        b.wake();
    }
    // A sleeping lemon holds still, so the waking one takes the whole push.
    let (wa, wb) = (a.give(), b.give());
    let share = wa + wb;
    let push = (reach - dist) / share;
    a.x -= nx * push * wa;
    a.y -= ny * push * wa;
    b.x += nx * push * wb;
    b.y += ny * push * wb;
    if closing >= 0. {
        return;
    }
    let j = -(1. + BOUNCE) * closing / share;
    // Sliding past each other drags them together and sets them spinning.
    let (tx, ty) = (-ny, nx);
    let slide = rx * tx + ry * ty;
    let drag = slide * GRIP / share;
    a.vx += (tx * drag - nx * j) * wa;
    a.vy += (ty * drag - ny * j) * wa;
    b.vx -= (tx * drag - nx * j) * wb;
    b.vy -= (ty * drag - ny * j) * wb;
    if !knocked {
        for lemon in [&mut *a, &mut *b] {
            lemon.vx *= RESTING_KEPT;
            lemon.vy *= RESTING_KEPT;
        }
    }
    // Only a real knock sets them spinning; resting touches just steady them.
    let kick = if knocked { slide * GRIP } else { 0. };
    a.spin = (a.spin * SPIN_KEPT + kick / a.r) * wa;
    b.spin = (b.spin * SPIN_KEPT + kick / b.r) * wb;
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 300.;
    const HEIGHT: f32 = 700.;

    fn pile() -> Pile {
        let mut pile = Pile::with_rng(fastrand::Rng::with_seed(7));
        pile.set_size(WIDTH, HEIGHT);
        pile
    }

    /// Types `lemons` keys, a few a second, then waits `seconds`.
    fn type_then_wait(pile: &mut Pile, lemons: usize, seconds: f32) {
        for _ in 0..lemons {
            pile.drop_lemon();
            for _ in 0..6 {
                pile.step(1. / 30.);
            }
        }
        for _ in 0..(seconds * 30.) as usize {
            pile.step(1. / 30.);
        }
    }

    fn whole(pile: &Pile) -> usize {
        pile.lemons.iter().filter(|l| l.squeezed.is_none()).count()
    }

    #[test]
    fn nothing_falls_before_the_area_has_a_size() {
        let mut pile = Pile::with_rng(fastrand::Rng::with_seed(7));
        pile.drop_lemon();
        assert!(!pile.step(1.));
        assert_eq!(pile.poses().count(), 0);
    }

    #[test]
    fn typed_lemons_pile_up_inside_the_area_without_overlapping() {
        let mut pile = pile();
        type_then_wait(&mut pile, 40, 5.);
        assert_eq!(pile.poses().count(), 40);
        for lemon in &pile.lemons {
            let r = lemon.radius();
            assert!(lemon.x >= r - 0.5 && lemon.x <= WIDTH - r + 0.5);
            assert!(lemon.y >= HEIGHT / 2. && lemon.y <= HEIGHT - r + 0.5);
        }
        for (i, a) in pile.lemons.iter().enumerate() {
            for b in &pile.lemons[i + 1..] {
                let gap = (b.x - a.x).hypot(b.y - a.y) - a.radius() - b.radius();
                assert!(gap > -3., "lemons overlap by {}", -gap);
            }
        }
    }

    #[test]
    fn a_full_pile_squeezes_its_oldest_to_make_room() {
        let mut pile = pile();
        type_then_wait(&mut pile, MAX_LEMONS + 10, 2.);
        assert_eq!(whole(&pile), MAX_LEMONS);
        assert_eq!(pile.lemons.len(), MAX_LEMONS);
    }

    #[test]
    fn the_pile_comes_to_rest_once_typing_stops() {
        let mut pile = pile();
        type_then_wait(&mut pile, MAX_LEMONS + 5, 8.);
        assert!(
            (0..30).all(|_| !pile.step(1. / 30.)),
            "the pile kept moving"
        );
        pile.drop_lemon();
        assert!(pile.step(1. / 30.), "a new lemon didn't stir it");
    }
}
