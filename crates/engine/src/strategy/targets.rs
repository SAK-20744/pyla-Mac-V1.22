use super::{Tick, motion::Approach, norm, relative, unit};
use crate::{
    settings::{Entry, Point},
    vision::{Detection, Terrain},
};

pub fn player(objects: &[Detection]) -> Option<&Detection> {
    objects
        .iter()
        .filter(|o| o.label == "player")
        .min_by(|a, b| b.score.total_cmp(&a.score))
}

pub(super) fn intercept(offset: Point, velocity: Point, speed: f64, reach: f64) -> Option<Point> {
    let [x, y] = offset;
    let distance = norm(offset);
    if distance == 0. || speed <= 0. {
        return None;
    }
    let scale = speed.max(norm(velocity));
    let vx = velocity[0] / scale;
    let vy = velocity[1] / scale;
    let radial = (x * vx + y * vy) / distance;
    let lateral = (x * vy - y * vx) / distance;
    let speed = speed / scale;
    let squared = speed * speed - lateral * lateral;
    if squared < -1e-12 {
        return None;
    }
    let closing = squared.max(0.).sqrt() - radial;
    if closing <= 0. {
        return None;
    }
    let flight = distance / closing;
    if flight * speed > reach + 1e-9 {
        return None;
    }
    Some([x + vx * flight, y + vy * flight])
}

pub(super) struct Scene<'a> {
    pub objects: &'a [Detection],
    pub player: &'a Detection,
    pub mask: &'a Terrain,
    pub ratio: f64,
}

pub(super) struct Targets<'a> {
    pub selected: Option<&'a Detection>,
    pub attack_offset: Option<Point>,
    pub threats: Vec<Point>,
    pub foe: Option<&'a Detection>,
    pub ally: Option<Point>,
    pub crate_pos: Option<Point>,
    pub ball_near: bool,
}

#[derive(Default)]
pub(super) struct Tracker {
    target: Option<(Point, f64)>,
    approach: Option<Approach>,
    ally: Option<(Point, f64)>,
}

impl Tracker {
    pub fn select<'a>(
        &mut self,
        scene: &Scene<'a>,
        tick: &Tick,
        holding: bool,
        senses: &super::perception::Perception,
    ) -> Targets<'a> {
        let stamp = tick.captured_at;
        let tracking = self.target.and_then(|(previous, at)| {
            let dt = stamp - at;
            (!holding
                && (tick.settings.smooth_movement || tick.entry.projectile_speed > 0.)
                && (0.01..=0.25).contains(&dt))
            .then_some((previous, dt))
        });
        let mut targets = scene.select(tick, holding, tracking, &senses.enemies);
        let enemy = targets.selected.filter(|o| o.label == "enemy");
        self.target = enemy.map(|o| (o.point, stamp)).or_else(|| {
            self.target.filter(|(_, at)| {
                tick.settings.spline_paths && !holding && (0.0..=0.25).contains(&(stamp - at))
            })
        });
        let last = self.approach.take();
        if tick.team_support()
            && let Some(enemy) = enemy
            && !scene
                .objects
                .iter()
                .any(|o| o.label == "enemy" && !std::ptr::eq(o, enemy))
        {
            let track = Approach::update(
                last,
                scene.offset(enemy.point),
                stamp,
                tick.entry.safe_range(),
            );
            if targets.threats.is_empty() && track.retreating {
                targets.threats.push(enemy.point);
            }
            self.approach = Some(track);
        }
        if tick.team_support()
            && (tick.settings.smooth_movement || tick.settings.spline_paths)
            && targets.threats.is_empty()
        {
            targets.ally = self.follow(scene, targets.ally, senses.camera, stamp);
        } else {
            self.ally = None;
        }
        targets
    }

    fn follow(
        &mut self,
        scene: &Scene,
        visible: Option<Point>,
        pan: Point,
        now: f64,
    ) -> Option<Point> {
        let prior = self.ally.take().and_then(|([x, y], seen)| {
            let p = [(x + pan[0]) / scene.ratio, y + pan[1]];
            ((0.0..=0.25).contains(&(now - seen)) && p.iter().all(|v| (0.0..1.0).contains(v)))
                .then_some((p, seen))
        });
        let (point, seen) = if let Some(p) = visible {
            let stable = prior
                .map(|(prev, _)| prev)
                .filter(|&prev| norm(relative(prev, p, scene.ratio)) < 0.02);
            (stable.unwrap_or(p), now)
        } else {
            let (p, seen) = prior?;
            if !scene.mask.clear(scene.player.point, p, true) {
                return None;
            }
            (p, seen)
        };
        self.ally = Some(([point[0] * scene.ratio - pan[0], point[1] - pan[1]], seen));
        Some(point)
    }
}

struct Candidate<'a> {
    actor: &'a Detection,
    offset: Point,
    distance: f64,
    rank: u8,
}

impl<'a> Scene<'a> {
    pub fn offset(&self, p: Point) -> Point {
        relative(p, self.player.point, self.ratio)
    }
    pub fn distance(&self, p: Point) -> f64 {
        norm(self.offset(p))
    }
    fn ball_near(&self, p: Point) -> bool {
        self.distance(p) < 0.065 && self.mask.clear(self.player.point, p, true)
    }

    fn select(
        &self,
        tick: &Tick,
        holding: bool,
        tracking: Option<(Point, f64)>,
        enemies: &[super::perception::Track],
    ) -> Targets<'a> {
        let origin = self.player.point;
        let entry = tick.entry;
        let danger = entry.safe_range();
        let (mut foe, mut ally, mut crate_pos) = (None, None, None);
        let mut visible = Vec::with_capacity(self.objects.len());
        let mut ball_near = false;
        let mut tracked = None;
        let mut displacement = f64::INFINITY;
        for obj in self.objects {
            let rank = match obj.label {
                "enemy" => 0,
                "enemy_spawnable" => 1,
                "box" => 2,
                "teammate" | "teammate_indicator" => 3,
                "ball" => {
                    ball_near = ball_near || self.ball_near(obj.point);
                    continue;
                }
                _ => continue,
            };
            let offset = self.offset(obj.point);
            let distance = norm(offset);
            if let Some((previous, interval)) = tracking
                && rank == 0
            {
                let [x, y] = relative(obj.point, previous, self.ratio);
                let d = x.hypot(y);
                if d < displacement {
                    displacement = d;
                    tracked = Some((obj, interval, [x / interval, y / interval]));
                }
            }
            let nearest = match rank {
                3 => &mut ally,
                2 => &mut crate_pos,
                _ => &mut foe,
            };
            if nearest.is_none_or(|(d, _)| distance < d) {
                *nearest = Some((distance, obj));
            }
            if rank == 2 && entry.brawler.trim().eq_ignore_ascii_case("Pam") && distance > 0.24 {
                continue;
            }
            if rank < 3
                && (distance <= entry.reach || rank != 2 && distance < danger)
                && (entry.lob || self.mask.clear(origin, obj.point, false))
            {
                visible.push(Candidate {
                    actor: obj,
                    offset,
                    distance,
                    rank,
                });
            }
        }
        let lock = tracked
            .filter(|(_, dt, _)| tick.settings.smooth_movement && displacement <= 0.01 + 0.7 * dt);
        let priority = |candidate: &Candidate| {
            if lock.is_some_and(|(o, _, _)| std::ptr::eq(o, candidate.actor)) {
                candidate.distance - 0.02
            } else {
                candidate.distance
            }
        };
        let nearest = |a: &Candidate, b: &Candidate| priority(a).total_cmp(&priority(b));
        visible.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| nearest(a, b)));
        let mut selected = None;
        let mut attack_offset = None;
        if !holding {
            for c in visible.iter().filter(|c| c.distance <= entry.reach) {
                let first = selected.is_none();
                selected.get_or_insert(c.actor);
                let direct = (c.distance > 1e-5).then_some(c.offset);
                let motion = if tick.tracked_aim() {
                    let [x, y] = c.actor.point;
                    enemies
                        .iter()
                        .find(|t| t.hits >= 2 && t.pos == [x * self.ratio, y])
                        .map(|t| t.velocity)
                } else {
                    tracked
                        .filter(|(actor, dt, _)| {
                            std::ptr::eq(*actor, c.actor)
                                && displacement > 0.
                                && displacement <= 0.45 * dt
                        })
                        .map(|(_, _, velocity)| velocity)
                };
                attack_offset = if first
                    && c.rank == 0
                    && entry.projectile_speed > 0.
                    && let Some(velocity) = motion
                {
                    let offset = if tick.tracked_aim() {
                        let age = (tick.now - tick.captured_at).clamp(0., 0.15)
                            + tick.settings.aim_delay_ms as f64 / 1000.;
                        std::array::from_fn(|i| c.offset[i] + velocity[i] * age)
                    } else {
                        c.offset
                    };
                    intercept(offset, velocity, entry.projectile_speed, entry.reach)
                        .filter(|[x, y]| {
                            let p = [origin[0] + x / self.ratio, origin[1] + y];
                            p.iter().all(|v| (0.0..=1.0).contains(v))
                                && (entry.lob || self.mask.clear(origin, p, false))
                        })
                        .filter(|&v| norm(v) > 1e-5)
                        .or(direct.filter(|_| tick.team_support() || entry.lob))
                } else {
                    direct
                };
                if attack_offset.is_some() {
                    selected = Some(c.actor);
                    break;
                }
            }
        }
        visible.retain(|c| c.rank != 2 && c.distance < danger);
        visible.sort_by(nearest);
        Targets {
            selected,
            attack_offset,
            ball_near,
            threats: visible.into_iter().map(|c| c.actor.point).collect(),
            foe: foe.map(|(_, o)| o),
            ally: ally.map(|(_, o)| o.point),
            crate_pos: crate_pos.map(|(_, o)| o.point),
        }
    }

    pub fn contact(&self) -> Option<&'a Detection> {
        let mut balls = self.objects.iter().filter(|o| o.label == "ball");
        let p = balls.next()?.point;
        if balls.next().is_some() {
            return None;
        }
        let mut contacts = self.objects.iter().filter(|o| {
            matches!(o.label, "player" | "teammate" | "enemy")
                && norm(relative(p, o.point, self.ratio)) < 0.045
                && self.mask.clear(o.point, p, true)
        });
        let one = contacts.next()?;
        contacts.next().is_none().then_some(one)
    }
}

pub fn super_target(
    objects: &[Detection],
    mask: &Terrain,
    ratio: f64,
    entry: &Entry,
    showdown: bool,
) -> Option<Point> {
    super_offset(objects, mask, ratio, entry, showdown).and_then(unit)
}

pub(crate) fn super_offset(
    objects: &[Detection],
    mask: &Terrain,
    ratio: f64,
    entry: &Entry,
    showdown: bool,
) -> Option<Point> {
    let player = player(objects)?;
    let scene = Scene {
        objects,
        player,
        mask,
        ratio,
    };
    let mut best = f64::INFINITY;
    let mut aim = None;
    for o in objects {
        if !showdown && o.label == "ball" && scene.ball_near(o.point) {
            return None;
        }
        if o.label != "enemy" {
            continue;
        }
        let offset = scene.offset(o.point);
        let d = norm(offset);
        if d <= 1e-5 || d > entry.super_reach || d >= best {
            continue;
        }
        if mask.super_clear(player.point, o.point, entry) {
            aim = Some(offset);
            best = d;
        }
    }
    aim
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn in_range_intercept() {
        assert_eq!(intercept([0.3, 0.], [0., 0.], 0.7, 0.4), Some([0.3, 0.]));
        assert!(intercept([0.2, 0.], [1., 0.], 0.7, 0.45).is_none());
        assert!(intercept([0.2, 0.], [0., 0.2], 1., 0.45).unwrap()[1] > 0.);
    }
}
