use super::{Point, norm};

pub(super) struct Approach {
    position: Point,
    at: f64,
    pub retreating: bool,
}

impl Approach {
    pub fn update(previous: Option<Self>, position: Point, at: f64, range: f64) -> Self {
        let distance = norm(position);
        let mut current = Self {
            position,
            at,
            retreating: distance < range,
        };
        let Some(last) = previous else { return current };
        let dt = at - last.at;
        let delta = [
            position[0] - last.position[0],
            position[1] - last.position[1],
        ];
        if !(0.0..=0.2).contains(&dt) || norm(delta) > 0.9 * dt + 0.005 {
            return current;
        }
        if last.retreating && distance < range + 0.02 {
            current.retreating = true;
        }
        if dt < 0.025 && current.retreating == last.retreating {
            return last;
        }
        if dt >= 0.025 && !current.retreating {
            current.retreating = approaching(position, [delta[0] / dt, delta[1] / dt], range);
        }
        current
    }
}

fn approaching([x, y]: Point, [vx, vy]: Point, range: f64) -> bool {
    let speed2 = vx * vx + vy * vy;
    if !(0.04_f64.powi(2)..=0.9_f64.powi(2)).contains(&speed2) {
        return false;
    }
    let closest = (-(x * vx + y * vy) / speed2).clamp(0., 0.18);
    (x + vx * closest).hypot(y + vy * closest) < range - 0.005
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avoids_false_approaches() {
        let retreat = |start, dt| {
            let first = Approach::update(None, start, 0., 0.33);
            Approach::update(Some(first), [0.36, 0.], dt, 0.33).retreating
        };
        assert!(retreat([0.4, 0.], 0.1));
        for (p, dt) in [
            ([0.34, 0.], 0.1),
            ([0.36, 0.05], 0.1),
            ([0.4, 0.], 0.3),
            ([0.6, 0.], 0.1),
            ([0.4, 0.], 0.),
        ] {
            assert!(!retreat(p, dt));
        }
    }

    #[test]
    fn retreat_resists_range_jitter_but_drops_a_replaced_actor() {
        let mut last = None;
        for i in 0..30 {
            let x = if i % 2 == 0 { 0.327 } else { 0.333 };
            let next = Approach::update(last, [x, 0.], i as f64 / 60., 0.33);
            assert!(next.retreating);
            last = Some(next);
        }
        assert!(!Approach::update(last, [-0.34, 0.], 0.5, 0.33).retreating);
    }
}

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
