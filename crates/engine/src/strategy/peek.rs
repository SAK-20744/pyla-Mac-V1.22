// Distances here are fractions of the viewport height, including x.
use super::{Grid, Point, Scene, Tick, norm, steering, unit};

pub(super) fn margin(age: f64) -> f64 {
    // Allow more space at a corner on an older capture. This is a bounded
    // uncertainty allowance, not a measurement of the emulator's input delay.
    0.009 + age.clamp(0., 0.125) * 0.12
}

pub(super) fn lane(scene: &Scene, from: Point, to: Point, radius: f64) -> bool {
    let ratio = scene.ratio;
    let Some([x, y]) = unit(super::relative(to, from, ratio)) else {
        return false;
    };
    if !scene.mask.clear(from, to, false) {
        return false;
    }
    for scale in [-1., -0.5, 0.5, 1.] {
        let shift = |[a, b]: Point| [a - y * scale * radius / ratio, b + x * scale * radius];
        if !scene.mask.clear(shift(from), shift(to), false) {
            return false;
        }
    }
    true
}

// Return a firing direction or a reachable lateral position. A peek never
// fires speculatively. The next captured frame has to confirm the new lane.
pub(super) fn check(
    scene: &Scene,
    grid: &Grid,
    tick: &Tick,
    target: Point,
    aim: Option<Point>,
    can_step: bool,
) -> (Option<Point>, Option<Point>) {
    let from = scene.player.point;
    let d = scene.distance(target);
    let delay = tick.settings.aim_delay_ms as f64 / 1000.;
    let radius = margin(tick.now - tick.captured_at + delay);
    if let Some([dx, dy]) = aim {
        let end = [from[0] + dx * d / scene.ratio, from[1] + dy * d];
        if lane(scene, from, end, radius) {
            return (aim, None);
        }
        if lane(scene, from, target, radius) {
            return (unit(scene.offset(target)), None);
        }
    }
    if !can_step || d > tick.entry.reach {
        return (None, None);
    }
    let Some([x, y]) = unit(scene.offset(target)) else {
        return (None, None);
    };
    let mut best = None;
    let mut cost = f64::INFINITY;
    for offset in [0.035, -0.035, 0.065, -0.065, 0.095, -0.095, 0.125, -0.125] {
        let p = [from[0] - y * offset / scene.ratio, from[1] + x * offset];
        if p.iter().all(|v| (0.0..1.0).contains(v))
            && norm(super::relative(target, p, scene.ratio)) <= tick.entry.reach
            && steering::open(grid, from, p)
            && !super::damage::marked(scene, p)
            && scene.mask.clear(from, p, true)
            && lane(scene, p, target, radius)
        {
            let mut risk = offset.abs();
            for other in scene
                .objects
                .iter()
                .filter(|o| o.label == "enemy" && o.point != target)
            {
                let dist = norm(super::relative(other.point, p, scene.ratio));
                if dist < 0.55 && scene.mask.clear(other.point, p, false) {
                    risk += 0.55 - dist;
                }
            }
            // Avoid stepping out into a second close opponent.
            if risk - offset.abs() > 0.28 {
                continue;
            }
            if risk < cost {
                cost = risk;
                best = Some(p);
            }
            if cost <= 0.035 {
                break;
            }
        }
    }
    (None, best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};
    use std::sync::Arc;

    #[test]
    fn an_older_frame_needs_more_room_to_clear_the_same_corner() {
        let player = Detection {
            point: [0.25, 0.5],
            label: "player",
            bounds: [0.; 4],
            score: 1.,
        };
        let mut data = vec![0; 400 * 400];
        for row in data.chunks_mut(400).take(195) {
            row[200] = 1;
        }
        let mask = Terrain {
            w: 400,
            h: 400,
            data: Arc::new(data),
        };
        let scene = Scene {
            player: &player,
            mask: &mask,
            objects: &[],
            ratio: 1.,
        };
        let end = [0.75, 0.5];
        assert!(lane(&scene, player.point, end, margin(0.)));
        assert!(!lane(&scene, player.point, end, margin(0.1)));
        assert!(lane(&scene, [0.25, 0.57], end, margin(0.1)));
        assert_eq!(margin(0.125), margin(2.));
    }
}
