use super::{Decision, Point, Scene, Tick, norm, perception::Track, player, support, unit};
use crate::settings::GadgetMode;

// Intercept the earliest confirmed shot that will pass close to our feet.
// Reject projectiles too close for the gesture to complete.
pub(super) fn cover_point(scene: &Scene, shots: &[Track], age: f64, range: f64) -> Option<Point> {
    let [px, py] = scene.player.point;
    let mut best = None;
    let mut earliest = 0.55;
    for shot in shots.iter().filter(|s| s.confirmed()) {
        let [vx, vy] = shot.velocity;
        let x = shot.pos[0] - px * scene.ratio;
        let y = shot.pos[1] - py;
        let speed = norm(shot.velocity);
        let time = -(x * vx + y * vy) / (speed * speed);
        let remaining = time - age.max(0.) - 0.10;
        if remaining <= 0. || time >= earliest || (x + vx * time).hypot(y + vy * time) > 0.035 {
            continue;
        }
        let lead = (0.075_f64.min(range * 0.8) / speed).min(remaining * 0.7);
        if lead * speed < 0.04 {
            continue;
        }
        let point = [x + vx * (time - lead), y + vy * (time - lead)];
        if norm(point) <= range
            && scene
                .mask
                .clear([px, py], [shot.pos[0] / scene.ratio, shot.pos[1]], false)
        {
            best = Some(point);
            earliest = time;
        }
    }
    best
}

// Offset in fractions of the gadget joystick radius. None means keep the
// gadget available. An aimed cast must never degrade to an auto-aim tap.
pub(crate) fn gadget_aim(t: &Tick, d: &Decision, script: Option<usize>) -> Option<Point> {
    use GadgetMode::*;
    let mode = t.entry.gadget_mode;
    if d.holding_ball || matches!(mode, Legacy | Tap) {
        return None;
    }
    let scene = Scene {
        player: player(t.objects)?,
        objects: t.objects,
        mask: t.terrain?,
        ratio: t.frame.ratio(),
    };
    let from = scene.player.point;
    let range = t.entry.gadget_range;
    let explicit = script.and_then(|i| d.script_aims.get(i).copied().flatten());
    let (dir, distance) = if let Some(vector) = explicit {
        let length = script
            .and_then(|i| d.script_lengths.get(i).copied().flatten())
            .filter(|&v| v > 1.)
            .map_or(range, |v| v / 1080.);
        (unit(vector)?, length)
    } else {
        if d.target_label != Some("enemy") {
            return None;
        }
        let offset = scene.offset(d.enemy_point?);
        if mode == Cover
            && let Some(block) = d.cover_offset
        {
            (unit(block)?, norm(block))
        } else {
            // Cover belongs between the player and the current threat. For
            // other modes use the controller's latency-corrected attack lead.
            let aim = if mode == Cover { offset } else { d.aim? };
            (unit(aim)?, norm(offset))
        }
    };
    let end = |r: f64| [from[0] + dir[0] * r / scene.ratio, from[1] + dir[1] * r];
    let visible = |p: Point| p.iter().all(|v| (0.0..1.).contains(v));
    if mode == Direction {
        if explicit.is_none() && distance > range {
            return None;
        }
        let p = end(distance.min(range));
        return (visible(p) && scene.mask.clear(from, p, false)).then_some(dir);
    }

    // Scripts with a concrete point get that point or no cast. Otherwise
    // place a barrier on the approach, or deploy cover close to the player.
    let desired = match mode {
        Cover if explicit.is_none() && d.cover_offset.is_none() => (distance * 0.45).min(0.085),
        Deny if explicit.is_none() => distance * 0.70,
        _ => distance,
    }
    .min(range);
    for fraction in [1., 0.85, 0.7] {
        let r = desired * fraction;
        let p = end(r);
        if r >= 0.15 * range
            && visible(p)
            && support::deployable(&scene, p)
            && scene.mask.clear(from, p, true)
        {
            return Some(dir.map(|v| v * r / range));
        }
        if explicit.is_some() || mode == Place {
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};
    #[test]
    fn cover_tracks_an_incoming_shot_but_ignores_late_or_departing_shots() {
        let actor = Detection {
            point: [0.5, 0.5],
            label: "player",
            score: 1.,
            bounds: [0.; 4],
        };
        let mask = Terrain {
            w: 100,
            h: 100,
            data: vec![0; 10000].into(),
        };
        let scene = Scene {
            objects: &[],
            player: &actor,
            mask: &mask,
            ratio: 1.,
        };
        let mut shots = [Track {
            id: 1,
            pos: [0.5, 0.2],
            velocity: [0., 1.],
            hits: 3,
        }];
        let [x, y] = cover_point(&scene, &shots, 0., 0.24).unwrap();
        assert!(x.abs() < 1e-6 && (y + 0.075).abs() < 1e-6);
        assert!(cover_point(&scene, &shots, 0.24, 0.24).is_none());
        shots[0].velocity[1] = -1.;
        assert!(cover_point(&scene, &shots, 0., 0.24).is_none());
    }
}
