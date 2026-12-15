mod ball;
mod bushes;
mod damage;
mod duel;
mod gadget;
pub(crate) use gadget::gadget_aim;
mod gas;
mod grid;
mod motion;
mod navigation;
mod peek;
mod perception;
mod pickups;
mod portal;
mod reserve;
mod route;
mod script;
mod steering;
mod support;
mod targets;

use crate::{
    frame::Frame,
    hud,
    settings::{Entry, Point, Settings},
    vision::{Detection, Terrain},
};
use anyhow::Result;
use grid::{Cell, Grid, Reduction};
use route::{Path, Planner, Route};
pub(crate) use script::check_worker;
pub use script::import;
use std::sync::Arc;
pub(crate) use support::support_super;
pub(crate) use targets::super_offset;
use targets::{Scene, Targets};
pub use targets::{player, super_target};

#[derive(Default, Debug, serde::Serialize)]
pub struct Decision {
    pub reason: String,
    pub direction: Option<Point>,
    pub aim: Option<Point>,
    pub ability: Option<&'static str>,
    pub path: Vec<Point>,
    pub target_label: Option<&'static str>,
    pub holding_ball: bool,
    #[serde(skip)]
    pub enemy_point: Option<Point>,
    #[serde(skip)]
    pub cover_offset: Option<Point>,
    #[serde(skip)]
    pub script_aims: Vec<Option<Point>>,
    #[serde(skip)]
    pub script_lengths: Vec<Option<f64>>,
    pub script_actions: Option<Vec<String>>,
}

fn norm([x, y]: Point) -> f64 {
    x.hypot(y)
}
fn relative([x, y]: Point, [px, py]: Point, ratio: f64) -> Point {
    [(x - px) * ratio, y - py]
}
fn unit([x, y]: Point) -> Option<Point> {
    let d = x.hypot(y);
    (d > 1e-5).then(|| [x / d, y / d])
}

pub struct Tick<'a> {
    pub frame: &'a Frame,
    pub objects: &'a [Detection],
    pub terrain: Option<&'a Terrain>,
    pub entry: &'a Entry,
    pub settings: &'a Settings,
    pub now: f64,
    pub captured_at: f64,
    pub showdown: bool,
    pub ball: bool,
}

#[derive(Default)]
pub struct Strategy {
    target: Option<(Detection, f64)>,
    cube: Option<(Point, f64)>,
    senses: perception::Perception,
    reserve: reserve::Reserve,
    duel: duel::Duel,
    damage: damage::Escape,
    portal_since: Option<f64>,
    support_track: Option<(Point, f64)>,
    possession: Option<f64>,
    course: Option<(Point, f64, &'static str)>,
    movement: Movement,
    reduction: Reduction,
    planner: Option<Planner>,
    script: Option<script::Style>,
}

#[derive(Default)]
struct Movement {
    last: Option<f64>,
    reference: Option<(Point, Arc<Grid>)>,
    since: f64,
}

impl Movement {
    fn stalled(&mut self, grid: &Arc<Grid>, pos: Point, now: f64, retreat: bool) -> bool {
        let Some(last) = self.last else { return false };
        let changed = now - last > 0.75
            || self.reference.as_ref().is_none_or(|(p, prev)| {
                !Arc::ptr_eq(prev, grid) && prev.changed(grid) || norm(relative(pos, *p, 1.)) > 0.04
            });
        if changed {
            self.since = now;
            self.reference = Some((pos, grid.clone()));
        } else if !retreat && now - self.since > 2.4 {
            if now - self.since > 3.3 {
                self.since = now;
            }
            return true;
        }
        false
    }
}

struct Objective {
    target: Option<&'static str>,
    point: Option<Point>,
    path: Path,
    alongside: bool,
    pickup_grid: Option<Arc<Grid>>,
}

fn team_support(tick: &Tick) -> bool {
    tick.showdown
        && tick.entry.style == "support"
        && matches!(
            tick.settings.game_mode.as_str(),
            crate::settings::DUO | crate::settings::TRIO
        )
}

// Screen-height coordinates. Check the whole direct approach, including
// enemies between us and a teammate who has already crossed their lane.
fn crosses_danger([x, y]: Point, [ex, ey]: Point, radius: f64) -> bool {
    let length2 = x * x + y * y;
    let dot = x * ex + y * ey;
    if length2 <= 1e-10 || dot <= 0. {
        return false;
    }
    let t = (dot / length2).min(1.);
    let dx = ex - t * x;
    let dy = ey - t * y;
    dx * dx + dy * dy < radius * radius
}

fn exposed_approach(scene: &Scene, tick: &Tick, goal: Point) -> bool {
    if !team_support(tick) {
        return false;
    }
    let radius = if tick.entry.retreat_range > 0. {
        tick.entry.retreat_range
    } else {
        tick.entry.reach * 0.45
    };
    let offset = scene.offset(goal);
    scene.objects.iter().any(|enemy| {
        enemy.label == "enemy"
            && crosses_danger(offset, scene.offset(enemy.point), radius)
            && scene.mask.clear(scene.player.point, enemy.point, false)
    })
}

impl Objective {
    // Only bridge brief detector gaps. Never renew a remembered point without
    // a real detection, or carry it through a new threat or a changed route.
    fn resume_cube(
        scene: &Scene,
        planner: &mut Planner,
        origin: Cell,
        point: Point,
    ) -> Option<Self> {
        let cell = planner.grid.cell(point);
        if cell == origin || scene.distance(point) > 0.32 || !planner.grid.safe_ground(cell) {
            return None;
        }
        let path = planner.find(origin, Route::Nearest(vec![cell]));
        (path.last() == Some(&cell)).then_some(Self {
            target: Some("power_cube"),
            point: Some(point),
            path,
            alongside: false,
            pickup_grid: None,
        })
    }

    fn choose(scene: &Scene, planner: &mut Planner, origin: Cell, tick: &Tick) -> Option<Self> {
        let contact = scene.contact();
        let mut points = std::collections::BTreeMap::new();
        for obj in scene.objects {
            let collect = match obj.label {
                "power_cube" => true,
                "ball" => contact.is_none(),
                _ => false,
            };
            if collect {
                let cell = planner.grid.cell(obj.point);
                if cell != origin {
                    points.insert(cell, obj);
                }
            }
        }
        if !points.is_empty() {
            let goals = points.keys().copied().collect();
            let mut pickup_grid = None;
            let path = if pickups::enabled(tick)
                && (points.len() > 1 || scene.objects.iter().any(|o| o.label == "enemy"))
            {
                let (path, field) = pickups::route(scene, tick, &planner.grid, origin, goals);
                pickup_grid = Some(field);
                path
            } else {
                planner.find(origin, Route::Nearest(goals))
            };
            if let Some(obj) = path.last().and_then(|cell| points.get(cell)) {
                return Some(Self {
                    target: Some(obj.label),
                    point: Some(obj.point),
                    path,
                    alongside: false,
                    pickup_grid,
                });
            }
        }
        let carrier = contact?;
        let alongside = std::ptr::eq(carrier, scene.player);
        let mates = if alongside {
            scene
                .objects
                .iter()
                .filter(|o| o.label == "teammate")
                .map(|o| o.point)
                .collect()
        } else if carrier.label == "teammate" {
            vec![carrier.point]
        } else {
            return None;
        };
        if mates.is_empty() || mates.iter().any(|p| scene.distance(*p) <= 0.22) {
            return None;
        }
        let goals = route::support_goals(
            scene.player.point,
            &mates,
            scene.mask,
            &planner.grid,
            scene.ratio,
        );
        if goals.is_empty() {
            return None;
        }
        let path = planner.find(origin, Route::Nearest(goals));
        (!path.is_empty()).then_some(Self {
            target: None,
            point: None,
            path,
            alongside,
            pickup_grid: None,
        })
    }
}

#[derive(Clone, Copy)]
struct Destination(Point, &'static str);

fn choose_destination(
    scene: &Scene,
    targets: &Targets,
    tick: &Tick,
    aim: Option<Point>,
    holding: bool,
    objective: Option<&Objective>,
) -> Destination {
    let [x, y] = scene.player.point;
    let ratio = scene.ratio;
    let style = tick.entry.style.as_str();
    if let Some([dx, dy]) = targets.threats.first() {
        return if holding {
            let shift = if x >= *dx { 0.24 } else { -0.24 };
            Destination([x + shift / ratio, y], "Protecting the ball")
        } else {
            Destination([2. * x - dx, 2. * y - dy], "Backing away")
        };
    }
    if holding {
        return Destination([0.5, 0.18], "Carrying the ball");
    }
    let approach = || {
        let opponent = targets
            .selected
            .filter(|o| aim.is_some() && o.label != "box");
        if let (Some(foe), Some([ax, ay])) = (opponent, aim)
            && (team_support(tick) || scene.distance(foe.point) < tick.entry.reach * 0.9)
        {
            let shift = if (tick.now / 1.4) as u64 % 2 == 1 {
                0.16
            } else {
                -0.16
            };
            return Some(Destination(
                [x - ay * shift / ratio, y + ax * shift],
                "Moving and firing",
            ));
        }
        if team_support(tick) && targets.foe.is_some() {
            return Some(Destination([x, y], "Guarding position"));
        }
        opponent
            .or(targets.foe)
            .map(|foe| Destination(foe.point, "Closing distance"))
    };
    let explore = if tick.showdown && scene.distance([0.5, 0.5]) > 0.1 {
        [0.5, 0.5]
    } else {
        [
            if (tick.now / 5.) as u64 % 2 == 1 {
                0.35
            } else {
                0.65
            },
            0.24,
        ]
    };
    let explore = Destination(explore, "Exploring");
    let follow = |min: f64| {
        targets
            .ally
            .filter(|o| scene.distance(o.point) > min)
            .filter(|o| !exposed_approach(scene, tick, o.point))
            .map(|o| Destination(o.point, "Moving toward an ally"))
    };
    let collect = objective.map(|goal| {
        let reason = if goal.alongside && style != "custom" {
            "Moving alongside teammate"
        } else {
            "Supporting ally near the ball"
        };
        Destination(goal.point.unwrap_or([x, y]), goal.target.unwrap_or(reason))
    });
    let boxes = targets
        .crate_pos
        .map(|p| Destination(p, "Moving toward a box"));
    if style == "custom" {
        for priority in &tick.settings.custom_priorities {
            let destination = match priority.as_str() {
                "hold" => break,
                "explore" => Some(explore),
                "opponents" => approach(),
                "allies" => follow(0.18),
                "objectives" => collect.or(boxes),
                _ => None,
            };
            if let Some(dest) = destination {
                return dest;
            }
        }
        return Destination([x, y], "Holding position");
    }
    collect
        .or_else(|| {
            if style == "support" {
                follow(0.22)
            } else {
                None
            }
        })
        .or_else(|| if style == "survive" { None } else { approach() })
        .or(boxes)
        .or_else(|| follow(0.18))
        .unwrap_or(explore)
}

fn escape(
    planner: &mut Planner,
    scene: &Scene,
    threats: &[Point],
    danger: Point,
    gas: bool,
) -> Path {
    let grid = &planner.grid;
    let origin = grid.cell(scene.player.point);
    let heading = unit(relative(scene.player.point, danger, scene.ratio));
    planner.find(
        origin,
        Route::Escape {
            threat: grid.cell(danger),
            heading,
            others: threats.iter().map(|p| grid.cell(*p)).collect(),
            gas,
        },
    )
}

fn movement_path(
    planner: &mut Planner,
    scene: &Scene,
    objective: Option<Objective>,
    dest: Destination,
    aim: Option<Point>,
) -> Path {
    let Destination(p, reason) = dest;
    if let Some(goal) = objective
        && (goal.point == Some(p)
            || matches!(
                reason,
                "Moving alongside teammate" | "Supporting ally near the ball"
            ))
    {
        return goal.path;
    }
    let grid = &planner.grid;
    let [x, y] = scene.player.point;
    let origin = grid.cell([x, y]);
    let target = grid.cell(p);
    let mut alternatives = vec![];
    if reason == "Closing distance" && aim.is_none() {
        alternatives.extend(
            scene
                .objects
                .iter()
                .filter(|o| matches!(o.label, "enemy" | "enemy_spawnable"))
                .map(|o| grid.cell(o.point))
                .filter(|&p| p != origin),
        );
        alternatives.sort_unstable();
        alternatives.dedup();
        if alternatives == [target] {
            alternatives.clear();
        }
    }
    let opposite = if reason == "Moving and firing" {
        let other = grid.cell([2. * x - p[0], 2. * y - p[1]]);
        (other != origin && grid.safe_ground(other)).then_some(other)
    } else {
        None
    };
    planner.find(
        origin,
        Route::Move {
            target,
            alternatives,
            opposite,
        },
    )
}

fn cloud(scene: &Scene, frame: &Frame, gas: Option<Point>, step: Option<Point>) -> Option<Point> {
    if gas.is_none() && step.is_none() {
        return None;
    }
    let Some(far) = hud::gas(frame, scene.player, true) else {
        return gas;
    };
    let [x, y] = scene.player.point;
    if let Some(near) = gas {
        let dx = near[0] - x + 0.5 * (far[0] - x);
        let dy = near[1] - y + 0.5 * (far[1] - y);
        let d = scene.distance(near);
        let length = (dx * scene.ratio).hypot(dy);
        if length > d * 0.5 {
            return Some([x + dx * d / length, y + dy * d / length]);
        }
    } else if let Some([sx, sy]) = step {
        let [dx, dy] = scene.offset(far);
        if dx * sx + dy * sy > 0.5 * dx.hypot(dy) * sx.hypot(sy) {
            return Some(far);
        }
    }
    gas
}

fn step(path: &[Cell]) -> Option<Point> {
    let [a, b, ..] = path else { return None };
    Some([b[0] as f64 - a[0] as f64, b[1] as f64 - a[1] as f64])
}

impl Strategy {
    pub(crate) fn leave_match(&mut self) {
        if self.planner.is_some() || self.script.is_some() {
            *self = Self::default();
        }
    }

    pub fn movement(&mut self, direction: Option<Point>, now: f64) {
        if direction.is_none() || self.movement.last.is_none_or(|last| now - last > 0.75) {
            self.movement.reference = None;
        }
        self.movement.last = direction.map(|_| now);
    }

    pub fn decide(&mut self, tick: &Tick) -> Result<Decision> {
        self.decide_for_mode(tick, &tick.settings.game_mode)
    }

    pub fn decide_for_mode(&mut self, tick: &Tick, mode: &str) -> Result<Decision> {
        let course = self.course.take();
        if self.script.as_ref().is_some_and(|s| !s.matches(tick)) {
            self.script = None;
        }
        let (Some(actor), Some(mask)) = (player(tick.objects), tick.terrain) else {
            self.movement(None, tick.now);
            self.target = None;
            self.cube = None;
            self.senses.reset();
            self.duel = Default::default();
            self.damage = Default::default();
            self.reserve = Default::default();
            self.support_track = None;
            self.portal_since = None;
            self.possession = None;
            return Ok(Decision {
                reason: "Player not detected".into(),
                ..Decision::default()
            });
        };
        let mask = &self.reduction.movement_mask(mask, &tick.entry.brawler);
        let excluded = |o: &Detection| {
            if tick.ball {
                matches!(o.label, "power_cube" | "box")
            } else {
                tick.showdown && o.label == "ball"
            }
        };
        let filtered;
        let objects = if (tick.ball || tick.showdown) && tick.objects.iter().any(excluded) {
            filtered = tick
                .objects
                .iter()
                .filter(|o| !excluded(o))
                .copied()
                .collect::<Vec<_>>();
            filtered.as_slice()
        } else {
            tick.objects
        };
        let ratio = tick.frame.ratio();
        let scene = Scene {
            objects,
            player: actor,
            mask,
            ratio,
        };
        let now = tick.now;
        let stamp = tick.captured_at;
        let pos = actor.point;
        let glow = tick.ball && hud::possession(tick.frame);
        let holding = glow
            || tick.ball
                && self
                    .possession
                    .is_some_and(|last| (0.0..0.24).contains(&(stamp - last)))
                && !objects
                    .iter()
                    .any(|o| o.label == "ball" && scene.distance(o.point) > 0.11);
        let mut finish = None;
        let tracking_ball = holding && mode == crate::settings::BRAWL_BALL;
        if tracking_ball {
            self.senses.update(tick, &scene);
        }
        if glow {
            self.possession = Some(stamp);
            match ball::play(
                &scene,
                tick,
                mode == crate::settings::BRAWL_HOCKEY,
                &self.senses.enemies,
            ) {
                ball::Play::Shoot(p) => {
                    self.target = None;
                    return Ok(ball::shot(&scene, p));
                }
                ball::Play::Carry(p) => finish = Some(p),
                ball::Play::Regular => (),
            }
            if finish.is_none()
                && let Some(aim) = scene.pass()
            {
                self.target = None;
                return Ok(Decision {
                    reason: "Passing to an ally".into(),
                    aim: Some(aim),
                    ability: Some("pass"),
                    target_label: Some("teammate"),
                    holding_ball: true,
                    ..Default::default()
                });
            }
        } else if !holding {
            self.possession = None;
        }
        let avoid_gas = !tick.ball && (tick.showdown || tick.settings.game_mode == "auto");
        let grid = self.reduction.grid(mask, ratio, avoid_gas);
        let planner = self
            .planner
            .get_or_insert_with(|| Planner::new(grid.clone()));
        planner.update(grid.clone());
        let enhanced = team_support(tick)
            || (tick.settings.read_badges
                && ["Byron", "Wendy", "Poco", "Berry", "Doug"]
                    .iter()
                    .any(|name| tick.entry.brawler.trim().eq_ignore_ascii_case(name)))
            || tick.entry.style.starts_with("pyla:")
            || tick.settings.projectile_dodge
            || tick.settings.aim_delay_ms > 0;
        let remember = !tick.entry.brawler.is_empty()
            && !tick.entry.style.starts_with("pyla:")
            && (!self.senses.enemies.is_empty()
                || self.senses.bushes.active()
                || objects.iter().any(|o| o.label == "enemy"));
        if (enhanced || remember) && !holding {
            self.senses.update(tick, &scene);
        } else if !tracking_ball {
            self.senses = Default::default();
        }
        let tracking = self.target.and_then(|(previous, at)| {
            let dt = stamp - at;
            (!holding
                && tick.entry.projectile_speed > 0.
                && previous.label == "enemy"
                && (0.01..=0.25).contains(&dt))
            .then_some((previous.point, dt))
        });
        let mut targets = scene.select(tick.entry, holding, tracking);
        // select only retains an in-range, unobstructed candidate here. If
        // every predicted intercept failed, aim directly instead of rushing.
        let known_balanced = tick.entry.style == "balanced" && !tick.entry.brawler.is_empty();
        if (team_support(tick) || tick.ball || known_balanced)
            && targets.aim.is_none()
            && let Some(actor) = targets.selected
        {
            targets.aim = unit(scene.offset(actor.point));
        }
        let conserve = tick.showdown
            && !holding
            && tick.settings.read_badges
            && matches!(tick.entry.style.as_str(), "balanced" | "support");
        let outlook =
            if conserve && let Some(actor) = targets.selected.filter(|o| o.label == "enemy") {
                self.duel.assess(&scene, tick, &self.senses, actor.point)
            } else {
                self.duel = Default::default();
                duel::Outlook::Unknown
            };
        let mut health = self.senses.health;
        let mut rounds = self.senses.ammo;
        let recovering = if conserve {
            let (hp, ammo) = if enhanced || remember {
                (self.senses.health, self.senses.ammo)
            } else {
                let player = [pos[0] * ratio, pos[1]];
                perception::player_readings(tick.frame, player)
            };
            health = hp;
            rounds = ammo;
            self.reserve.update(stamp, hp, ammo)
                || (outlook == duel::Outlook::Withdraw && hp.is_some_and(|v| v < 0.65))
                || (hp.is_some_and(|v| v < 0.6)
                    && ammo.is_some_and(|n| n <= 1)
                    && support::covered(&scene, tick))
        } else {
            self.reserve = Default::default();
            false
        };
        if enhanced
            && !holding
            && tick.entry.projectile_speed > 0.
            && let Some(actor) = targets.selected.filter(|o| o.label == "enemy")
            && let Some(track) = self
                .senses
                .enemies
                .iter()
                .find(|t| t.pos == [actor.point[0] * ratio, actor.point[1]] && t.hits >= 2)
        {
            let age = (now - stamp).clamp(0., 0.15) + tick.settings.aim_delay_ms as f64 / 1000.;
            let [x, y] = scene.offset(actor.point);
            let [vx, vy] = track.velocity;
            targets.aim = targets::intercept(
                [x + vx * age, y + vy * age],
                track.velocity,
                tick.entry.projectile_speed,
                tick.entry.reach,
            )
            .filter(|[a, b]| {
                let p = [pos[0] + a / ratio, pos[1] + b];
                p.iter().all(|v| (0.0..=1.0).contains(v))
                    && (tick.entry.lob || mask.clear(pos, p, false))
            })
            .and_then(unit)
            .or_else(|| unit([x, y]));
        }

        if recovering {
            let urgent = outlook == duel::Outlook::Finish
                || targets
                    .selected
                    .is_some_and(|o| o.label == "enemy" && reserve::urgent(&scene, tick, o, mode));
            if !urgent {
                targets.aim = None;
            }
        }
        if conserve && rounds == Some(0) {
            targets.aim = None;
        }
        if recovering
            && targets.threats.is_empty()
            && let Some(foe) = targets
                .foe
                .filter(|o| o.label == "enemy" && scene.distance(o.point) < tick.entry.reach * 1.15)
        {
            targets.threats.push(foe.point);
        }
        let previous_track = self.support_track.take();
        if team_support(tick)
            && !holding
            && let Some(enemy) = targets.selected.filter(|o| o.label == "enemy")
        {
            let offset = scene.offset(enemy.point);
            self.support_track = Some((offset, stamp));
            if targets.threats.is_empty()
                && let Some((previous, at)) = previous_track
                && motion::approaching(previous, offset, stamp - at, tick.entry.retreat_range)
            {
                targets.threats.push(enemy.point);
            }
        }
        let visible_threat = !targets.threats.is_empty();
        if remember && !holding {
            targets
                .threats
                .extend(self.senses.bushes.nearby(&scene, stamp));
        }
        let previous_cube = self.cube.take();
        self.target = targets.selected.map(|o| (*o, stamp));
        let origin = grid.cell(pos);
        let retreat = !targets.threats.is_empty();
        let near_gas = grid.gas_distance(origin) <= gas::MARGIN;
        let check_color = tick.showdown && grid.clearance.is_empty();
        let mut gas = if check_color {
            hud::gas(tick.frame, actor, false)
        } else {
            None
        };
        let mut decision = Decision {
            cover_offset: if tick.entry.gadget_mode == crate::settings::GadgetMode::Cover
                && !holding
            {
                gadget::cover_point(
                    &scene,
                    &self.senses.shots,
                    now - stamp,
                    tick.entry.gadget_range,
                )
            } else {
                None
            },
            enemy_point: targets
                .selected
                .filter(|o| o.label == "enemy")
                .map(|o| o.point),
            aim: targets.aim,
            ability: targets.aim.map(|_| "attack"),
            holding_ball: holding,
            target_label: targets.selected.map(|o| o.label),
            ..Default::default()
        };
        if !holding && let Some(name) = tick.entry.style.strip_prefix("pyla:") {
            if self.script.is_none() {
                self.script = Some(script::Style::new(tick, name)?);
            }
            let output = self
                .script
                .as_mut()
                .unwrap()
                .run(tick, &scene, planner, &self.senses)?;
            decision.script_aims = output.aims;
            decision.script_lengths = output.aim_lengths;
            if let Some(i) = output
                .actions
                .iter()
                .position(|a| matches!(a.as_str(), "attack" | "hold"))
                && let Some(Some(aim)) = decision.script_aims.get(i)
            {
                decision.aim = Some(*aim);
            }
            decision.script_actions = Some(output.actions);
            if gas.is_none() && !near_gas {
                decision.reason = name.into();
                decision.direction = unit(output.movement);
                decision.ability = decision
                    .script_actions
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|s| s == "attack")
                    .then_some("attack");
                return Ok(decision);
            }
        }
        let mut peek_at = None;
        if tick.settings.smooth_movement
            && !tick.entry.lob
            && !holding
            && (!recovering || decision.aim.is_some())
            && !targets.ball_near
            && let Some(foe) = targets.selected.or(targets.foe)
            && foe.label == "enemy"
        {
            (decision.aim, peek_at) = peek::check(
                &scene,
                &grid,
                tick,
                foe.point,
                decision.aim,
                !retreat && gas.is_none() && !near_gas && tick.entry.style != "survive",
            );
            if decision.aim.is_none() {
                decision.ability = None;
                decision.target_label = None;
            }
        }
        if let Some(path) = near_gas
            .then(|| planner.find(origin, Route::ClearGas))
            .filter(|path| !path.is_empty())
        {
            decision.reason = "Avoiding Showdown gas".into();
            decision.direction = step(&path).and_then(unit);
            decision.path = path.iter().map(|&p| grid.center(p)).collect();
            return Ok(decision);
        }
        if !holding
            && !near_gas
            && gas.is_none()
            && let Some(path) = self.damage.route(
                &scene,
                planner,
                health,
                stamp,
                targets.foe.map(|actor| actor.point),
            )
        {
            decision.reason = "Leaving damage zone".into();
            decision.direction = step(&path).and_then(unit);
            decision.path = path.iter().map(|&p| grid.center(p)).collect();
            if decision.target_label != Some("enemy") {
                decision.aim = None;
                decision.ability = None;
                decision.target_label = None;
            }
            return Ok(decision);
        }
        let objective = if !holding && !retreat && !recovering && gas.is_none() {
            let visible = Objective::choose(&scene, planner, origin, tick);
            if !team_support(tick) {
                visible
            } else if let Some(goal) = visible {
                if goal.target == Some("power_cube")
                    && let Some(point) = goal.point
                {
                    self.cube = Some((point, stamp));
                }
                Some(goal)
            } else if let Some((point, seen)) = previous_cube
                && (0.0..=0.25).contains(&(stamp - seen))
                && !objects.iter().any(|o| o.label == "power_cube")
                && !exposed_approach(&scene, tick, point)
                && let Some(goal) = Objective::resume_cube(&scene, planner, origin, point)
            {
                self.cube = previous_cube;
                Some(goal)
            } else {
                None
            }
        } else {
            None
        };
        let mut dest = choose_destination(
            &scene,
            &targets,
            tick,
            decision.aim,
            holding,
            objective.as_ref(),
        );
        if retreat && !visible_threat {
            dest.1 = "Avoiding last known bush position";
        }
        if let Some(p) = peek_at
            && matches!(dest.1, "Closing distance" | "Guarding position")
        {
            dest = Destination(p, "Peeking around cover");
        }
        if let Some(p) = finish {
            dest = Destination(p, "Walking into goal");
        }
        if recovering && !retreat {
            dest = Destination(pos, "Recovering health");
            decision.direction = None;
            decision.aim = None;
            decision.ability = None;
        }
        if !holding
            && !targets.ball_near
            && gas.is_none()
            && tick.settings.read_badges
            && outlook != duel::Outlook::Finish
            && matches!(tick.entry.style.as_str(), "balanced" | "support")
            && let Some(aim) = support::shot(
                &scene,
                tick,
                recovering,
                targets
                    .selected
                    .filter(|o| o.label == "enemy" && decision.aim.is_some())
                    .map(|o| o.point),
                rounds,
                &self.senses,
            )
        {
            decision.aim = Some(aim);
            decision.ability = Some("attack");
            decision.target_label = Some("teammate");
            if dest.1 == "Peeking around cover" {
                dest = Destination(pos, "Supporting teammate");
            }
        }
        if targets.ball_near {
            decision.aim = None;
            decision.ability = None;
        }
        if decision.aim.is_none() {
            decision.target_label = None;
        }
        if !recovering
            && finish.is_none()
            && dest.1 != "Guarding position"
            && self.movement.stalled(&grid, pos, now, retreat)
        {
            let x = if (now / 3.) as u64 % 2 == 1 {
                0.85
            } else {
                0.15
            };
            dest = Destination(
                [x, if holding { pos[1].min(0.45) } else { 0.72 }],
                "Getting unstuck",
            );
        }
        let pickup_grid = objective
            .as_ref()
            .filter(|goal| goal.point == Some(dest.0))
            .and_then(|goal| goal.pickup_grid.clone());
        let mut path = if gas.is_some() {
            Arc::default()
        } else if retreat && !holding {
            escape(
                planner,
                &scene,
                &targets.threats[1..],
                targets.threats[0],
                false,
            )
        } else {
            movement_path(planner, &scene, objective, dest, decision.aim)
        };
        if tick.showdown
            && !recovering
            && !retreat
            && !near_gas
            && gas.is_none()
            && targets.foe.is_none()
            && matches!(
                dest.1,
                "power_cube" | "Moving toward a box" | "Moving toward an ally"
            )
            && self.portal_since.is_none_or(|t| stamp - t > 6.)
            && let Some(route) =
                portal::shortcut(&scene, tick.frame, &grid, &path, self.senses.pace)
        {
            let entrance = grid.center(*route.last().unwrap());
            if route.len() == 1 {
                self.portal_since = Some(stamp);
            }
            dest = Destination(entrance, "Approaching a portal");
            path = route;
        }
        if tick.showdown
            && !retreat
            && !near_gas
            && gas.is_none()
            && targets.foe.is_none()
            && self
                .portal_since
                .is_some_and(|t| (0.0..0.6).contains(&(stamp - t)))
        {
            path = Arc::default();
            dest = Destination(pos, "Waiting for portal");
        }
        decision.direction = if tick.settings.smooth_movement && gas.is_none() {
            let field = pickup_grid.as_ref().unwrap_or(&grid);
            steering::direction(field, mask, &scene, &path, (!retreat).then_some(dest.0))
        } else {
            step(&path).and_then(unit)
        };
        if !holding
            && gas.is_none()
            && !near_gas
            && tick.settings.projectile_dodge
            && let Some(dir) = self.senses.dodge(&scene, &grid, decision.direction)
        {
            decision.direction = Some(dir);
            dest.1 = "Dodging incoming shot";
            path = Arc::default();
        }
        if check_color {
            gas = cloud(&scene, tick.frame, gas, decision.direction);
        }
        if let Some(danger) = gas {
            path = escape(planner, &scene, &targets.threats, danger, true);
            dest.1 = "Avoiding Showdown gas";
            decision.direction = step(&path).and_then(unit);
        }
        if tick.settings.smooth_movement
            && !near_gas
            && gas.is_none()
            && grid.safe_ground(origin)
            && path
                .iter()
                .skip(1)
                .take(4)
                .any(|&p| grid.cost(p) > 1. && damage::marked(&scene, grid.center(p)))
        {
            if let Some(route) =
                damage::detour(&scene, pickup_grid.as_ref().unwrap_or(&grid), &path)
            {
                decision.direction = step(&route).and_then(unit);
                dest.1 = "Routing around damage zone";
                path = route;
            } else {
                decision.direction = None;
                dest.1 = "Waiting outside damage zone";
                path = Arc::default();
            }
        }
        // Ignore small steering changes only on the same safe route.
        if tick.settings.smooth_movement
            && !holding
            && !retreat
            && gas.is_none()
            && path.len() >= 5
            && !tick.entry.brawler.is_empty()
            && let Some(dir) = decision.direction
        {
            let mut since = stamp;
            if let Some((prior, at, reason)) = course
                && dest.1 == reason
                && (0.0..0.15).contains(&(stamp - at))
                && norm(relative(dir, prior, 1.)) < 0.09
            {
                let to = [pos[0] + prior[0] * 0.09 / ratio, pos[1] + prior[1] * 0.09];
                if to.iter().all(|v| (0.0..1.0).contains(v))
                    && steering::open(&grid, pos, to)
                    && mask.clear(pos, to, true)
                {
                    decision.direction = Some(prior);
                    since = at;
                }
            }
            self.course = decision.direction.map(|d| (d, since, dest.1));
        }
        decision.reason = dest.1.into();
        decision.path = path.iter().map(|&p| grid.center(p)).collect();
        Ok(decision)
    }
}

#[cfg(test)]
mod approach_tests {
    use super::crosses_danger;

    #[test]
    fn check_approach_in_screen_heights() {
        let goal = [0.4, 0.3];
        assert!(crosses_danger(goal, [0.2, 0.15], 0.1));
        assert!(crosses_danger(goal, [0.44, 0.33], 0.1));
        assert!(!crosses_danger(goal, [0.64, 0.48], 0.1));
        assert!(!crosses_danger(goal, [-0.04, -0.03], 0.1));
        assert!(!crosses_danger(goal, [0.3, 0.], 0.1));
        assert!(!crosses_danger([0., 0.], [0.01, 0.], 0.1));
    }
}
