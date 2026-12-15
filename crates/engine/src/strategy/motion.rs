// Constant velocity bodies in screen heights and seconds, matching the
// geometry in tools/motion_simulation.py without allocating samples per tick.
use super::{Point, norm};

#[derive(Clone, Copy)]
pub(super) struct Body {
    pub position: Point,
    pub velocity: Point,
    pub radius: f64,
}

impl Body {
    pub fn advance(self, dt: f64) -> Self {
        let [x, y] = self.position;
        let [vx, vy] = self.velocity;
        Self {
            position: [x + vx * dt, y + vy * dt],
            ..self
        }
    }

    fn separation(self, other: Self) -> f64 {
        let [x, y] = self.position;
        norm([x - other.position[0], y - other.position[1]]) - self.radius - other.radius
    }

    // Minimize squared separation over the closed interval. This also catches
    // brief crossings between the Python simulator's sample times.
    pub(super) fn minimum_clearance(self, other: Self, duration: f64) -> f64 {
        let [x, y] = self.position;
        let [vx, vy] = self.velocity;
        let dx = x - other.position[0];
        let dy = y - other.position[1];
        let ux = vx - other.velocity[0];
        let uy = vy - other.velocity[1];
        let speed2 = ux * ux + uy * uy;
        let t = if speed2 > 0. {
            (-(dx * ux + dy * uy) / speed2).clamp(0., duration)
        } else {
            0.
        };
        self.advance(t).separation(other.advance(t))
    }
}

// Only anticipate a retreat when two observations agree on a nearby enemy.
// Relative offsets cancel common camera translation. A jump to another actor
// or a long gap in detection must not be interpreted as a charge.
pub(super) fn approaching(previous: Point, current: Point, dt: f64, range: f64) -> bool {
    if !(0.025..=0.2).contains(&dt) || range <= 0. || norm(current) <= range {
        return false;
    }
    let velocity = [
        (current[0] - previous[0]) / dt,
        (current[1] - previous[1]) / dt,
    ];
    if !(0.04..=0.9).contains(&norm(velocity)) {
        return false;
    }
    let player = Body {
        position: [0.; 2],
        velocity: [0.; 2],
        radius: range,
    };
    let enemy = Body {
        position: current,
        velocity,
        radius: 0.,
    };
    player.minimum_clearance(enemy, 0.18) < -0.005
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_reference_motion_and_contact() {
        let a = Body {
            position: [0.; 2],
            velocity: [2., 3.],
            radius: 0.5,
        };
        assert_eq!(a.advance(2.).position, [4., 6.]);
        let b = Body {
            position: [2., 0.],
            velocity: [0.; 2],
            radius: 0.5,
        };
        let walking = Body {
            velocity: [1., 0.],
            ..a
        };
        for i in 0..=4 {
            let t = i as f64 * 0.25;
            assert_eq!(walking.minimum_clearance(b, t), 1. - t);
        }
        assert_eq!(
            a.minimum_clearance(
                Body {
                    velocity: a.velocity,
                    ..b
                },
                1.
            ),
            1.
        );
    }
    #[test]
    fn avoids_false_approaches() {
        assert!(approaching([0.4, 0.], [0.36, 0.], 0.1, 0.33));
        for (p, dt) in [
            ([0.34, 0.], 0.1),
            ([0.36, 0.05], 0.1),
            ([0.4, 0.], 0.3),
            ([0.6, 0.], 0.1),
            ([0.4, 0.], 0.),
        ] {
            assert!(!approaching(p, [0.36, 0.], dt, 0.33));
        }
    }
}
