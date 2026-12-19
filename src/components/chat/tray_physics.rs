//! The springs and gravity behind the attachment tray: files fall onto its
//! floor, bounce, shove their neighbours and slide into slots ordered by
//! where they landed. Positions are pixels; `x` runs from the tray's left
//! edge and `y` is the tile's bottom edge measured down from the floor, so a
//! tile in the air has a negative `y`.

pub const TILE: f32 = 72.;
const GAP: f32 = 8.;
const GRAVITY: f32 = 2600.;
const STEP: f32 = 1. / 240.;
const MAX_FRAME: f32 = 0.05;
const FADE: f32 = 2.6;

pub struct Tray {
    bodies: Vec<Body>,
    width: f32,
}

struct Body {
    id: usize,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    squash: f32,
    squash_v: f32,
    /// Set by the first touch of the floor; from then on it seeks `target`.
    landed: bool,
    target: f32,
    /// Opacity while it hops away; `None` while it stays.
    leaving: Option<f32>,
}

/// Where and how to draw one tile this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub id: usize,
    pub left: f32,
    /// The bottom edge, measured down from the floor.
    pub bottom: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
}

impl Tray {
    pub fn new() -> Self {
        Self {
            bodies: Vec::new(),
            width: f32::INFINITY,
        }
    }

    /// Fans the tiles closer together once they no longer fit.
    pub fn set_width(&mut self, width: f32) {
        if (width - self.width).abs() > 0.5 {
            self.width = width;
            self.relayout();
        }
    }

    /// Tosses a tile in from under the cursor, given relative to the floor's
    /// left end.
    pub fn drop_at(&mut self, id: usize, cursor_x: f32, cursor_y: f32) {
        self.spawn(Body {
            x: cursor_x - TILE / 2.,
            y: (cursor_y + TILE / 2.).min(0.),
            vx: (fastrand::f32() * 2. - 1.) * 130.,
            vy: -260. - fastrand::f32() * 200.,
            ..Body::new(id)
        });
    }

    /// Lets a tile fall into the next free slot from just above it.
    pub fn drop_in(&mut self, id: usize) {
        let slot = self.staying().count();
        self.spawn(Body {
            x: slot as f32 * self.spacing(slot + 1),
            y: -(TILE + 40.),
            ..Body::new(id)
        });
    }

    /// Sends a tile hopping off the tray; the rest close the gap.
    pub fn remove(&mut self, id: usize) {
        self.leave(id, -520.);
        self.relayout();
    }

    /// Flings every tile up toward the chat, as a sent message.
    pub fn throw_all(&mut self) {
        let ids: Vec<_> = self.staying().map(|body| body.id).collect();
        for id in ids {
            self.leave(id, -1500.);
        }
    }

    /// Advances by `dt` seconds and returns the tiles that finished leaving.
    pub fn step(&mut self, dt: f32) -> Vec<usize> {
        let mut left = dt.min(MAX_FRAME);
        while left > 0. {
            let dt = left.min(STEP);
            self.substep(dt);
            left -= dt;
        }
        let gone = self
            .bodies
            .iter()
            .filter(|body| body.leaving.is_some_and(|opacity| opacity <= 0.))
            .map(|body| body.id)
            .collect::<Vec<_>>();
        self.bodies.retain(|body| !gone.contains(&body.id));
        self.settle();
        gone
    }

    pub fn is_moving(&self) -> bool {
        self.bodies.iter().any(Body::is_moving)
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Where the next tile would land, for the drop well.
    pub fn next_slot(&self) -> f32 {
        let count = self.staying().count();
        count as f32 * self.spacing(count + 1)
    }

    /// Left-to-right rank of a staying tile, which is the order it sends in.
    pub fn slot(&self, id: usize) -> Option<usize> {
        let at = self.staying().find(|body| body.id == id)?.rest();
        Some(self.staying().filter(|body| body.rest() < at).count())
    }

    pub fn poses(&self) -> impl Iterator<Item = Pose> + '_ {
        self.bodies.iter().map(Body::pose)
    }

    fn spawn(&mut self, body: Body) {
        self.bodies.retain(|other| other.id != body.id);
        self.bodies.push(body);
    }

    fn leave(&mut self, id: usize, lift: f32) {
        if let Some(body) = self
            .bodies
            .iter_mut()
            .find(|body| body.id == id && body.leaving.is_none())
        {
            body.leaving = Some(1.);
            body.vy = lift;
            body.vx = (fastrand::f32() * 2. - 1.) * 120.;
            body.squash_v -= 0.6;
        }
    }

    fn staying(&self) -> impl Iterator<Item = &Body> {
        self.bodies.iter().filter(|body| body.leaving.is_none())
    }

    /// Room per tile: a full tile and gap, or less once `count` would
    /// overflow the tray.
    fn spacing(&self, count: usize) -> f32 {
        let full = TILE + GAP;
        if count < 2 {
            return full;
        }
        full.min((self.width - TILE) / (count - 1) as f32)
            .max(TILE / 4.)
    }

    /// Gives each landed tile a slot by where it sits now.
    fn relayout(&mut self) {
        let count = self
            .bodies
            .iter()
            .filter(|body| body.landed && body.leaving.is_none())
            .count();
        let spacing = self.spacing(count);
        let mut landed: Vec<_> = self
            .bodies
            .iter_mut()
            .filter(|body| body.landed && body.leaving.is_none())
            .collect();
        landed.sort_by(|a, b| a.x.total_cmp(&b.x));
        for (slot, body) in landed.into_iter().enumerate() {
            body.target = slot as f32 * spacing;
        }
    }

    fn substep(&mut self, dt: f32) {
        let mut landings = Vec::new();
        for (index, body) in self.bodies.iter_mut().enumerate() {
            if body.advance(dt) {
                landings.push(index);
            }
        }
        for index in landings {
            self.relayout();
            let (x, id) = (self.bodies[index].x, self.bodies[index].id);
            for other in self.bodies.iter_mut() {
                if other.id != id && other.landed && other.leaving.is_none() {
                    let distance = other.x - x;
                    if distance.abs() < TILE * 2. {
                        other.vx += distance.signum() * 200.;
                        other.squash_v += 0.25;
                    }
                }
            }
        }
        self.collide();
    }

    /// Keeps landed tiles from passing through each other on the floor.
    fn collide(&mut self) {
        let mut landed: Vec<_> = self
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| body.landed && body.leaving.is_none() && body.y >= -1.)
            .map(|(index, _)| index)
            .collect();
        landed.sort_by(|&a, &b| self.bodies[a].x.total_cmp(&self.bodies[b].x));
        let reach = (TILE + 2.).min(self.spacing(landed.len()) - 0.5);
        for pair in landed.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let overlap = self.bodies[a].x + reach - self.bodies[b].x;
            if overlap <= 0. {
                continue;
            }
            self.bodies[a].x -= overlap / 2.;
            self.bodies[b].x += overlap / 2.;
            let closing = self.bodies[a].vx - self.bodies[b].vx;
            if closing > 0. {
                let trade = closing * 0.55;
                self.bodies[a].vx -= trade;
                self.bodies[b].vx += trade;
            }
        }
    }

    /// Snaps tiles that have stopped exactly into place.
    fn settle(&mut self) {
        for body in &mut self.bodies {
            if !body.is_moving() {
                body.x = body.target;
                body.vx = 0.;
                body.squash = 0.;
                body.squash_v = 0.;
            }
        }
    }
}

impl Body {
    fn new(id: usize) -> Self {
        Self {
            id,
            x: 0.,
            y: 0.,
            vx: 0.,
            vy: 0.,
            squash: 0.,
            squash_v: 0.,
            landed: false,
            target: 0.,
            leaving: None,
        }
    }

    /// Moves one substep; true on the tile's first touch of the floor.
    fn advance(&mut self, dt: f32) -> bool {
        self.vy += GRAVITY * dt;
        self.y += self.vy * dt;
        let mut first_landing = false;
        if let Some(opacity) = &mut self.leaving {
            *opacity -= FADE * dt;
        } else if self.y >= 0. {
            self.y = 0.;
            let impact = self.vy;
            if impact > 160. {
                self.vy = -impact * 0.32;
                self.squash_v += impact * 0.0011;
            } else {
                self.vy = 0.;
            }
            first_landing = !self.landed;
            self.landed = true;
        }

        if self.landed && self.leaving.is_none() {
            let pull = 220. * (self.target - self.x) - 20. * self.vx;
            self.vx += pull * dt;
        } else {
            self.vx *= 1. - dt * 0.8;
        }
        self.x += self.vx * dt;

        self.squash_v += (-900. * self.squash - 26. * self.squash_v) * dt;
        self.squash = (self.squash + self.squash_v * dt).clamp(-0.25, 0.3);
        first_landing
    }

    fn is_moving(&self) -> bool {
        self.leaving.is_some()
            || !self.landed
            || self.y < 0.
            || self.vy != 0.
            || (self.x - self.target).abs() > 0.3
            || self.vx.abs() > 1.
            || self.squash.abs() > 0.002
            || self.squash_v.abs() > 0.05
    }

    /// Where it will come to rest, which orders tiles still in the air.
    fn rest(&self) -> f32 {
        if self.landed { self.target } else { self.x }
    }

    fn pose(&self) -> Pose {
        // A fast fall reads as a stretch, since a tile can't tilt.
        let stretch = if self.y < 0. {
            (self.vy.abs() / 4000.).min(0.12)
        } else {
            0.
        };
        let squash = self.squash - stretch;
        let width = TILE * (1. + squash * 0.55);
        Pose {
            id: self.id,
            left: self.x + (TILE - width) / 2.,
            bottom: self.y,
            width,
            height: TILE * (1. - squash),
            opacity: self.leaving.unwrap_or(1.).clamp(0., 1.),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TILE, Tray};

    fn run(tray: &mut Tray, seconds: f32) -> Vec<usize> {
        let mut gone = Vec::new();
        let mut elapsed = 0.;
        while elapsed < seconds {
            gone.extend(tray.step(1. / 60.));
            elapsed += 1. / 60.;
        }
        gone
    }

    fn rest(tray: &Tray, id: usize) -> f32 {
        tray.poses().find(|pose| pose.id == id).unwrap().left
    }

    #[test]
    fn a_dropped_tile_falls_and_comes_to_rest_in_the_first_slot() {
        let mut tray = Tray::new();
        tray.drop_at(0, 300., -400.);
        assert!(tray.is_moving());
        run(&mut tray, 4.);
        assert!(!tray.is_moving());
        let pose = tray.poses().next().unwrap();
        assert_eq!((pose.left, pose.bottom), (0., 0.));
        assert_eq!((pose.width, pose.height), (TILE, TILE));
    }

    #[test]
    fn tiles_send_in_the_order_they_were_dropped_left_to_right() {
        let mut tray = Tray::new();
        tray.drop_at(7, 600., -300.);
        tray.drop_at(8, 0., -300.);
        tray.drop_at(9, 300., -300.);
        run(&mut tray, 5.);
        assert!(!tray.is_moving());
        assert_eq!(
            [tray.slot(8), tray.slot(9), tray.slot(7)],
            [Some(0), Some(1), Some(2)]
        );
        assert!(rest(&tray, 8) < rest(&tray, 9) && rest(&tray, 9) < rest(&tray, 7));
    }

    #[test]
    fn a_removed_tile_fades_away_and_the_rest_close_the_gap() {
        let mut tray = Tray::new();
        for id in 0..3 {
            tray.drop_in(id);
            run(&mut tray, 1.);
        }
        run(&mut tray, 3.);
        tray.remove(1);
        assert_eq!(tray.slot(1), None);
        let gone = run(&mut tray, 3.);
        assert_eq!(gone, [1]);
        assert!(!tray.is_moving());
        assert_eq!(rest(&tray, 2), TILE + 8.);
    }

    #[test]
    fn tiles_fan_out_to_fit_a_narrow_tray() {
        let mut tray = Tray::new();
        tray.set_width(300.);
        for id in 0..6 {
            tray.drop_in(id);
            run(&mut tray, 0.5);
        }
        run(&mut tray, 4.);
        let right = tray.poses().map(|pose| pose.left).fold(0., f32::max);
        assert!((right + TILE - 300.).abs() < 0.5, "{right}");
    }

    #[test]
    fn a_thrown_tray_empties() {
        let mut tray = Tray::new();
        tray.drop_in(0);
        tray.drop_in(1);
        run(&mut tray, 2.);
        tray.throw_all();
        let mut gone = run(&mut tray, 2.);
        gone.sort();
        assert_eq!(gone, [0, 1]);
        assert!(tray.is_empty());
    }
}
