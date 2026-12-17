// Goal geometry is estimated only during possession. Keep image detection
// separate from lane selection so another mode can supply its own goal.
use super::{Decision, Frame, Point, Scene, Tick, perception, unit};

#[derive(Clone, Copy)]
struct Mouth {
    center: Point,
    width: f64,
}

// The opponent's goal in the recorded arena has a pale upward chevron
// between two red strips. Sample in units of a 360px-high viewport, from
// the carrier toward the top, so the front row wins over the spawn row.
fn detect(frame: &Frame, player_y: f64) -> Option<Mouth> {
    let h = frame.h;
    let w = frame.w;
    if h < 120 || w < h {
        return None;
    }
    let px = |n: usize| (n * h + 180) / 360;
    // Each search row spans two pixels. The mouth is ten pixels below it.
    let bottom = (player_y * 180. - 5.).ceil() as usize;
    for row in (10..bottom.min(120)).rev() {
        let y = px(row * 2);
        for delta in [
            0isize, -2, 2, -4, 4, -6, 6, -8, 8, -12, 12, -16, 16, -20, 20, -24, 24, -28, 28, -32,
            32, -36, 36, -40, 40, -44, 44, -48, 48,
        ]
        .into_iter()
        .chain((52isize..=216).step_by(4).flat_map(|x| [-x, x]))
        {
            let offset = px(delta.unsigned_abs());
            if offset + px(19) >= w / 2 {
                continue;
            }
            let x = if delta < 0 {
                w / 2 - offset
            } else {
                w / 2 + offset
            };
            let sample = |dx: usize, sy: usize| {
                let i = 3 * (x + px(dx) - px(18));
                let line = frame.row(sy);
                [line[i + 2] as i32, line[i + 1] as i32, line[i] as i32]
            };
            let mut light = 0usize;
            for dx in (0usize..=36).step_by(6) {
                let [r, g, b] = sample(dx, y + px(dx.abs_diff(18) / 3));
                if r >= 142 && g >= 105 && g < b + 100 && b >= 40 && r > b + 25 && r >= g + 10 {
                    light += 1;
                }
            }
            if light < 4 {
                continue;
            }
            let mut red = 0;
            for sy in [y - px(13), y + px(13)] {
                for dx in (0..=36).step_by(9) {
                    let [r, g, b] = sample(dx, sy);
                    if r >= 88 && r >= g + 40 && r >= b + 26 && g <= 105 {
                        red += 1;
                    }
                }
            }
            if red >= 6 && light + red >= 12 + delta.unsigned_abs().div_ceil(4).min(3) {
                return Some(Mouth {
                    center: [x as f64 / w as f64, (y + px(10)) as f64 / h as f64],
                    width: 0.15 * h as f64 / w as f64,
                });
            }
        }
    }
    None
}

fn open(scene: &Scene, goal: Point) -> bool {
    let [dx, dy] = scene.offset(goal);
    let length = dx.hypot(dy);
    if dy >= 0. || !scene.mask.clear(scene.player.point, goal, true) {
        return false;
    }
    !scene.objects.iter().any(|o| {
        if !matches!(o.label, "enemy" | "enemy_spawnable") {
            return false;
        }
        let [x, y] = scene.offset(o.point);
        let along = (x * dx + y * dy) / length;
        along > 0. && along < length + 0.02 && (x * dy - y * dx).abs() < 0.055 * length
    })
}

pub(super) enum Play {
    Carry(Point),
    Shoot(Point),
    Regular,
}

// Allow space on either side of the ball. A carrier needs a wider
// corridor and must not walk through a damaging floor just to score.
fn corridor(scene: &Scene, goal: Point, radius: f64, carry: bool) -> bool {
    let from = scene.player.point;
    let Some([dx, dy]) = unit(scene.offset(goal)) else {
        return false;
    };
    [-radius, 0., radius].into_iter().all(|r| {
        let shift = |[x, y]: Point| [x - dy * r / scene.ratio, y + dx * r];
        let start = shift(from);
        let end = shift(goal);
        end.iter().all(|v| (0.0..1.).contains(v))
            && scene.mask.clear(start, end, true)
            && (!carry
                || (1..=8).all(|i| {
                    let t = i as f64 / 8.;
                    let p = std::array::from_fn(|j| start[j] + (end[j] - start[j]) * t);
                    !super::damage::marked(scene, p)
                }))
    })
}

// Compare a moving keeper with the ball over the entire flight, rather
// than testing only the current line. Speed and horizon are estimates.
fn clearance(scene: &Scene, p: Point, tracks: &[perception::Track], speed: f64) -> f64 {
    use super::motion::Body;
    let travel = (scene.distance(p) / speed).clamp(0.01, 0.5);
    let ball = Body {
        position: [0.; 2],
        velocity: scene.offset(p).map(|x| x / travel),
        radius: 0.,
    };
    tracks
        .iter()
        .filter(|o| o.hits >= 3)
        .map(|o| {
            let keeper = Body {
                position: scene.offset([o.pos[0] / scene.ratio, o.pos[1]]),
                velocity: o.velocity,
                radius: 0.,
            };
            ball.minimum_clearance(keeper, travel)
        })
        .fold(0.13, f64::min)
}

// Aim for the receiver's position when the ball arrives. Use a current
// detection as the anchor so an old track cannot invent a receiver.
pub(super) fn pass(scene: &Scene, senses: &perception::Perception) -> Option<Point> {
    let mut best = None;
    let mut best_score = f64::NEG_INFINITY;
    for ally in scene.objects.iter().filter(|o| o.label == "teammate") {
        let pos = [ally.point[0] * scene.ratio, ally.point[1]];
        let velocity = senses
            .allies
            .iter()
            .find(|t| t.hits >= 3 && t.pos == pos)
            .map_or([0.; 2], |t| t.velocity);
        let Some(offset) =
            super::targets::intercept(scene.offset(ally.point), velocity, 0.94, 0.34)
        else {
            continue;
        };
        let p = [
            scene.player.point[0] + offset[0] / scene.ratio,
            scene.player.point[1] + offset[1],
        ];
        if offset[1] > -0.045
            || scene.distance(p) < 0.12
            || !open(scene, p)
            || !corridor(scene, p, 0.011, false)
            || super::damage::marked(scene, p)
            || clearance(scene, p, &senses.enemies, 0.94) < 0.065
        {
            continue;
        }
        let space = scene
            .objects
            .iter()
            .filter(|o| o.label == "enemy")
            .map(|o| ((o.point[0] - p[0]) * scene.ratio).hypot(o.point[1] - p[1]))
            .fold(0.32, f64::min);
        if space < 0.18 {
            continue;
        }
        let score = -offset[1] + space * 0.5;
        if score > best_score {
            best_score = score;
            best = unit(offset);
        }
    }
    best
}

fn choose(scene: &Scene, mouth: Mouth, healthy: bool, tracks: &[perception::Track]) -> Play {
    let [x, y] = mouth.center;
    let mut best = Play::Regular;
    let mut high = f64::NEG_INFINITY;
    for side in [0., -0.16, 0.16, -0.32, 0.32, -0.43, 0.43] {
        let p = [x + mouth.width * side, y];
        if !open(scene, p) || !corridor(scene, p, 0.011, false) {
            continue;
        }
        let d = scene.distance(p);
        let [dx, dy] = scene.offset(p);
        let mut gap = 0.13_f64;
        for o in scene
            .objects
            .iter()
            .filter(|o| matches!(o.label, "enemy" | "enemy_spawnable"))
        {
            let [a, b] = scene.offset(o.point);
            let t = ((a * dx + b * dy) / (d * d)).clamp(0., 1.);
            gap = gap.min((a - t * dx).hypot(b - t * dy));
        }
        gap = gap.min(clearance(scene, p, tracks, 0.94));
        if gap < 0.055 {
            continue;
        }
        let close = d < 0.07 || healthy && d < 0.14;
        let carry = (close || d > 0.32 && (healthy || d < 0.4))
            && gap > 0.085
            && clearance(scene, p, tracks, 0.24) > 0.085
            && corridor(scene, p, 0.032, true);
        let (rank, play) = if close && carry {
            (3., Play::Carry(p))
        } else if d <= 0.32 {
            (2., Play::Shoot(p))
        } else if carry {
            (1., Play::Carry(p))
        } else {
            continue;
        };
        let score = rank + gap - 0.04 * side.abs() - 0.05 * d;
        if score > high {
            best = play;
            high = score;
        }
    }
    best
}

// Hockey requires releasing the puck even at the goal line.
fn hockey(scene: &Scene, mouth: Mouth) -> Play {
    let [x, y] = mouth.center;
    for side in [0., -0.32, 0.32, -0.43, 0.43] {
        let p = [x + side * mouth.width, y];
        if scene.distance(p) <= 0.52 && open(scene, p) {
            return Play::Shoot(p);
        }
    }
    Play::Regular
}

pub(super) fn play(
    scene: &Scene,
    tick: &Tick,
    hockey_mode: bool,
    tracks: &[perception::Track],
) -> Play {
    let [x, y] = scene.player.point;
    let Some(mouth) = detect(tick.frame, y) else {
        return Play::Regular;
    };
    if hockey_mode {
        return hockey(scene, mouth);
    }
    let healthy = tick.settings.read_badges
        && perception::health(tick.frame, [x * scene.ratio, y]).is_some_and(|hp| hp >= 0.65);
    choose(scene, mouth, healthy, tracks)
}

pub(super) fn shot(scene: &Scene, p: Point) -> Decision {
    Decision {
        reason: "Shooting at goal".into(),
        aim: unit(scene.offset(p)),
        ability: Some("shoot"),
        target_label: Some("goal"),
        holding_ball: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};
    use std::sync::Arc;

    fn actor(label: &'static str, x: f64, y: f64) -> Detection {
        Detection {
            label,
            point: [x, y],
            score: 1.,
            bounds: [0.; 4],
        }
    }

    #[test]
    fn distinguish_goal_from_a_red_wall_and_scoreboard() -> anyhow::Result<()> {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in [87, 113] {
            for x in 300..=340 {
                pixels[(y * 640 + x) * 3 + 2] = 200;
            }
        }
        let wall = Frame::bgr(640, 360, pixels.clone())?;
        assert!(detect(&wall, 0.5).is_none());
        for x in 302usize..=338 {
            let y = 100 + x.abs_diff(320) / 3;
            let i = (y * 640 + x) * 3;
            pixels[i..i + 3].copy_from_slice(&[70, 135, 180]);
        }
        let frame = Frame::bgr(640, 360, pixels)?;
        assert!(detect(&frame, 0.2).is_none());
        let goal = detect(&frame, 0.5).unwrap();
        assert_eq!(goal.center, [0.5, 110. / 360.]);
        Ok(())
    }

    #[test]
    fn walk_close_with_health_shoot_early_and_avoid_a_keeper() {
        let mask = Terrain {
            w: 100,
            h: 100,
            data: Arc::new(vec![0; 10000]),
        };
        let player = actor("player", 0.5, 0.5);
        let mut scene = Scene {
            objects: &[],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        let mut mouth = Mouth {
            center: [0.5, 0.38],
            width: 0.36,
        };
        assert!(matches!(choose(&scene, mouth, true, &[]), Play::Carry(_)));
        assert!(matches!(choose(&scene, mouth, false, &[]), Play::Shoot(_)));
        assert!(matches!(hockey(&scene, mouth), Play::Shoot(_)));
        let hazard = Terrain {
            data: Arc::new(vec![12; 10000]),
            ..mask.clone()
        };
        scene.mask = &hazard;
        assert!(matches!(choose(&scene, mouth, true, &[]), Play::Shoot(_)));
        scene.mask = &mask;
        mouth.center[1] = 0.04;
        assert!(matches!(hockey(&scene, mouth), Play::Shoot(_)));
        mouth.center[1] = 0.25;
        let crossing = [perception::Track {
            id: 1,
            hits: 3,
            pos: [0.57, 0.36],
            velocity: [-0.47, 0.],
        }];
        assert!(clearance(&scene, mouth.center, &crossing, 0.94) < 0.01);
        assert!(matches!(choose(&scene,mouth,false,&crossing),Play::Shoot([x,_]) if x<0.5));
        let keeper = [actor("enemy", 0.5, 0.3)];
        scene.objects = &keeper;
        assert!(matches!(choose(&scene, mouth, true,&[]), Play::Shoot([x, _]) if x < 0.5));
        let wall = Terrain {
            data: Arc::new(vec![1; 10000]),
            ..mask.clone()
        };
        scene.mask = &wall;
        assert!(matches!(hockey(&scene, mouth), Play::Regular));
        assert!(matches!(choose(&scene, mouth, true, &[]), Play::Regular));
    }

    #[test]
    fn lead_a_forward_receiver_and_reject_a_crossing_interceptor() {
        let mask = Terrain {
            w: 100,
            h: 100,
            data: Arc::new(vec![0; 10000]),
        };
        let player = actor("player", 0.5, 0.5);
        let objects = [actor("teammate", 0.5, 0.25)];
        let scene = Scene {
            objects: &objects,
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        let mut senses = perception::Perception::default();
        senses.allies.push(perception::Track {
            id: 1,
            hits: 3,
            pos: objects[0].point,
            velocity: [0.2, 0.],
        });
        let aim = pass(&scene, &senses).unwrap();
        assert!(aim[0] > 0.1 && aim[1] < -0.9);
        senses.enemies.push(perception::Track {
            id: 2,
            hits: 3,
            pos: [0.56, 0.38],
            velocity: [-0.3, 0.],
        });
        assert!(pass(&scene, &senses).is_none());
    }

    #[test]
    fn pass_requires_forward_progress_even_when_the_rear_ally_is_safer() {
        let mask = Terrain {
            w: 100,
            h: 100,
            data: Arc::new(vec![0; 10000]),
        };
        let player = actor("player", 0.5, 0.5);
        let objects = [
            actor("enemy", 0.6, 0.48),
            actor("teammate", 0.5, 0.8),
            actor("teammate", 0.5, 0.27),
        ];
        let mut scene = Scene {
            objects: &objects[..2],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        assert!(scene.pass().is_none());
        scene.objects = &objects;
        assert_eq!(scene.pass(), Some([0., -1.]));
    }
}
