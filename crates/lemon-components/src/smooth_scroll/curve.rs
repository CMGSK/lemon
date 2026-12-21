const MIN_DURATION: f32 = 0.12;
const MAX_DURATION: f32 = 0.22;
const BASE_DURATION: f32 = 0.10;
const DURATION_PER_PX: f32 = 0.0007;

#[derive(Clone, Copy, Debug)]
pub(super) struct Curve {
    start: f32,
    target: f32,
    velocity: f32,
    duration: f32,
    elapsed: f32,
}

impl Curve {
    pub(super) fn new(start: f32, target: f32) -> Self {
        let duration = duration_for(target - start);
        Self {
            start,
            target,
            velocity: 3. * (target - start) / duration,
            duration,
            elapsed: 0.,
        }
    }

    pub(super) fn retarget(&self, target: f32) -> Self {
        let start = self.position();
        let distance = target - start;
        let velocity = self.velocity();
        if distance == 0. || velocity * distance <= 0. {
            return Self::new(start, target);
        }
        let duration = duration_for(distance)
            .min(3. * distance / velocity)
            .max(MIN_DURATION);
        Self {
            start,
            target,
            velocity: 3. * distance / duration,
            duration,
            elapsed: 0.,
        }
    }

    pub(super) fn shift(&mut self, by: f32) {
        self.start += by;
        self.target += by;
    }

    pub(super) fn advance(&mut self, dt: f32) -> bool {
        self.elapsed = (self.elapsed + dt.max(0.)).min(self.duration);
        self.elapsed < self.duration
    }

    pub(super) fn target(&self) -> f32 {
        self.target
    }

    pub(super) fn position(&self) -> f32 {
        let u = self.progress();
        let (u2, u3) = (u * u, u * u * u);
        let from_start = 2. * u3 - 3. * u2 + 1.;
        let from_velocity = u3 - 2. * u2 + u;
        let to_target = -2. * u3 + 3. * u2;
        self.start * from_start
            + self.velocity * self.duration * from_velocity
            + self.target * to_target
    }

    pub(super) fn velocity(&self) -> f32 {
        let u = self.progress();
        let u2 = u * u;
        let from_start = 6. * u2 - 6. * u;
        let from_velocity = 3. * u2 - 4. * u + 1.;
        let to_target = -6. * u2 + 6. * u;
        (self.start * from_start + self.target * to_target) / self.duration
            + self.velocity * from_velocity
    }

    fn progress(&self) -> f32 {
        (self.elapsed / self.duration).clamp(0., 1.)
    }
}

fn duration_for(distance: f32) -> f32 {
    (BASE_DURATION + distance.abs() * DURATION_PER_PX).clamp(MIN_DURATION, MAX_DURATION)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1. / 144.;

    fn run(curve: &mut Curve) -> Vec<f32> {
        let mut path = vec![curve.position()];
        while curve.advance(FRAME) {
            path.push(curve.position());
        }
        path.push(curve.position());
        path
    }

    #[test]
    fn lands_exactly_on_target_within_its_duration() {
        let mut curve = Curve::new(0., 144.);
        let path = run(&mut curve);
        assert_eq!(*path.last().unwrap(), 144.);
        assert!(path.len() as f32 * FRAME <= MAX_DURATION + 2. * FRAME);
        assert!(path.windows(2).all(|pair| pair[1] >= pair[0]));
    }

    #[test]
    fn moves_most_of_the_way_on_the_first_frames() {
        let mut curve = Curve::new(0., 144.);
        curve.advance(FRAME);
        assert!(
            curve.position() > 144. * 0.1,
            "first frame should be decisive"
        );
        assert_eq!(curve.velocity().signum(), 1.);
    }

    #[test]
    fn another_notch_pushes_without_ever_slowing() {
        let mut curve = Curve::new(0., 144.);
        curve.advance(0.1);
        let before = curve.velocity();
        let next = curve.retarget(curve.target() + 144.);
        assert!(
            next.velocity() > before * 1.5,
            "{before} vs {}",
            next.velocity()
        );
        assert!((next.position() - curve.position()).abs() < 1e-3);

        let mut fast = Curve::new(0., 600.);
        fast.advance(0.01);
        let before = fast.velocity();
        let next = fast.retarget(fast.target() + 10.);
        assert!(
            next.velocity() >= before - 1e-2,
            "{before} vs {}",
            next.velocity()
        );
    }

    #[test]
    fn rapid_notches_never_overshoot() {
        let mut curve = Curve::new(0., 48.);
        for _ in 0..12 {
            curve.advance(FRAME);
            curve = curve.retarget(curve.target() + 48.);
        }
        let target = curve.target();
        let path = run(&mut curve);
        assert!(path.iter().all(|&p| p <= target + 1e-3));
        assert!(path.windows(2).all(|pair| pair[1] >= pair[0] - 1e-3));
    }

    #[test]
    fn a_near_target_at_speed_lands_without_overshoot() {
        let mut curve = Curve::new(0., 600.);
        curve.advance(0.02);
        let target = curve.position() + 4.;
        let mut near = curve.retarget(target);
        let path = run(&mut near);
        assert!(path.iter().all(|&p| p <= target + 1e-3));
        assert_eq!(*path.last().unwrap(), target);
    }

    #[test]
    fn reversing_turns_around_at_once() {
        let mut curve = Curve::new(0., 144.);
        curve.advance(0.05);
        let from = curve.position();
        let mut back = curve.retarget(0.);
        back.advance(FRAME);
        assert!(back.position() < from);
    }
}
