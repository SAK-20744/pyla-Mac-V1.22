use super::{Decision, Frame, Point, Scene, Tick, perception, unit};

#[derive(Clone, Copy)]
struct Mouth {
    center: Point,
    width: f64,
}

fn detect(frame: &Frame, player_y: f64) -> Option<Mouth> {
    let h = frame.h;
    let w = frame.w;
    if h < 120 || w < h {
        return None;
    }
    let px = |n: usize| (n * h + 180) / 360;
    let bottom = (player_y * 180. - 5.).ceil() as usize;
    for row in (10..bottom.min(120)).rev() {
        let y = px(row * 2);
        let offsets = (2isize..=8).step_by(2).chain((12..=216).step_by(4));
        for delta in std::iter::once(0).chain(offsets.flat_map(|x| [-x, x])) {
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
                    if r >= 88 && r >= g + 40 && r >= b + 26 && g < 105 {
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
    Pass(Point),
    Regular,
}

fn corridor(scene: &Scene, goal: Point, carry: bool, under_pressure: bool) -> bool {
    let from = scene.player.point;
    let Some([dx, dy]) = unit(scene.offset(goal)) else {
        return false;
    };
    let radius = if carry { 0.032 } else { 0.011 };
    let clear = |r: f64| {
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
    };
    if under_pressure {
        clear(-radius) || clear(radius)
    } else {
        (!carry || clear(0.)) && clear(-radius) && clear(radius)
    }
}

fn clearance(scene: &Scene, p: Point, tracks: &[perception::Track], speed: f64) -> f64 {
    let duration = (scene.distance(p) / speed).clamp(0.01, 0.5);
    let [vx, vy] = scene.offset(p).map(|d| d / duration);
    tracks
        .iter()
        .filter(|o| o.hits >= 3)
        .filter_map(|o| {
            let [x, y] = scene.offset([o.pos[0] / scene.ratio, o.pos[1]]);
            let relative = [o.velocity[0] - vx, o.velocity[1] - vy];
            (x * relative[0] + y * relative[1] < 0.)
                .then(|| super::motion::closest_distance([x, y], relative, duration))
        })
        .fold(0.13, f64::min)
}

fn pass(scene: &Scene, senses: &perception::Perception) -> Option<Point> {
    let mut best = None;
    let mut best_score = f64::NEG_INFINITY;
    let pressure = scene
        .objects
        .iter()
        .filter(|o| o.label == "enemy")
        .map(|o| scene.distance(o.point))
        .fold(f64::INFINITY, f64::min);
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
            || !corridor(scene, p, false, pressure < 0.12)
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
        if !open(scene, p) || !corridor(scene, p, false, false) {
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
            && corridor(scene, p, true, false);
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

pub(super) fn play(scene: &Scene, tick: &Tick, senses: &perception::Perception) -> Play {
    if let Some(mouth) = detect(tick.frame, scene.player.point[1]) {
        let healthy = senses.health.is_some_and(|hp| hp >= 0.65);
        let play = choose(scene, mouth, healthy, &senses.enemies);
        if !matches!(play, Play::Regular) {
            return play;
        }
    }
    pass(scene, senses).map_or(Play::Regular, Play::Pass)
}

impl Play {
    pub fn kick(&self, scene: &Scene) -> Option<Decision> {
        let (reason, ability, target, aim) = match *self {
            Self::Shoot(p) => ("Shooting at goal", "shoot", "goal", unit(scene.offset(p))?),
            Self::Pass(aim) => ("Passing to an ally", "pass", "teammate", aim),
            Self::Carry(_) | Self::Regular => return None,
        };
        Some(Decision {
            reason: reason.into(),
            aim: Some(aim),
            ability: Some(ability),
            target_label: Some(target),
            holding_ball: true,
            ..Default::default()
        })
    }
}

#[derive(Default)]
pub(super) struct Possession {
    last: Option<f64>,
}

impl Possession {
    pub fn active(&self) -> bool {
        self.last.is_some()
    }

    pub fn update(&mut self, scene: &Scene, tick: &Tick) -> bool {
        let ball = tick.mode == super::Mode::Ball;
        let confirmed = ball && super::hud::possession(tick.frame);
        if confirmed {
            self.last = Some(tick.captured_at);
        } else if !ball
            || self
                .last
                .is_none_or(|last| !(0.0..0.24).contains(&(tick.captured_at - last)))
            || scene
                .objects
                .iter()
                .any(|o| o.label == "ball" && scene.distance(o.point) > 0.11)
        {
            self.last = None;
        }
        confirmed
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
        let hazard = Terrain {
            data: Arc::new(vec![12; 10000]),
            ..mask.clone()
        };
        scene.mask = &hazard;
        assert!(matches!(choose(&scene, mouth, true, &[]), Play::Shoot(_)));
        scene.mask = &mask;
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
        senses.enemies[0].pos = [0.5, 0.54];
        senses.enemies[0].velocity = [0., 0.];
        assert!(pass(&scene, &senses).is_some());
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
        assert!(pass(&scene, &perception::Perception::default()).is_none());
        scene.objects = &objects;
        assert_eq!(
            pass(&scene, &perception::Perception::default()),
            Some([0., -1.])
        );
    }
}
