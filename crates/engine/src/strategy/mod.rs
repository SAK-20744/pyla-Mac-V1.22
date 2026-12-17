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
mod spline;
mod steering;
mod support;
mod targets;

use crate::{
    frame::Frame,
    hud,
    settings::{BRAWL_BALL, BRAWL_HOCKEY, DUO, Entry, Point, SOLO, Settings, TRIO},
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
use targets::{Scene, Targets, Tracker};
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
    // Selected intercept in screen heights, before normalizing for directional controls.
    #[serde(skip)]
    pub attack_offset: Option<Point>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Ball,
    Showdown,
    TeamShowdown,
}

impl Mode {
    pub fn resolve(name: &str, showdown_hud: bool, objects: &[Detection]) -> Self {
        match name {
            BRAWL_BALL | BRAWL_HOCKEY => Self::Ball,
            DUO | TRIO => Self::TeamShowdown,
            SOLO => Self::Showdown,
            _ if showdown_hud => {
                if objects
                    .iter()
                    .any(|o| matches!(o.label, "teammate" | "teammate_indicator"))
                {
                    Self::TeamShowdown
                } else {
                    Self::Showdown
                }
            }
            _ => Self::Auto,
        }
    }

    pub(crate) fn showdown(self) -> bool {
        matches!(self, Self::Showdown | Self::TeamShowdown)
    }
}

pub struct Tick<'a> {
    pub frame: &'a Frame,
    pub objects: &'a [Detection],
    pub terrain: Option<&'a Terrain>,
    pub entry: &'a Entry,
    pub settings: &'a Settings,
    pub now: f64,
    pub captured_at: f64,
    pub mode: Mode,
}

impl Tick<'_> {
    fn team_support(&self) -> bool {
        self.mode == Mode::TeamShowdown && self.entry.style == "support"
    }
}

#[derive(Default)]
pub struct Strategy {
    tracker: Tracker,
    cube: Option<(Point, f64)>,
    ally_anchor: Option<(Point, f64)>,
    spline_cache: spline::Cache,
    senses: perception::Perception,
    reserve: reserve::Reserve,
    duel: duel::Duel,
    damage: damage::Escape,
    portal_since: Option<f64>,
    edge_pickup: gas::EdgePickup,
    possession: Option<f64>,
    movement: Movement,
    reduction: Reduction,
    planner: Option<Planner>,
    script: Option<script::Style>,
}

#[derive(Default)]
struct Movement {
    heading: Option<steering::Heading>,
    risk_aware_heading: bool,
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
    if !tick.team_support() {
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
    fn resume_cube(
        scene: &Scene,
        planner: &mut Planner,
        origin: Cell,
        point: Point,
    ) -> Option<Self> {
        let cell = planner.grid.cell(point);
        if cell == origin
            || scene.distance(point) > 0.32
            || !steering::clear_path(&planner.grid, scene, point)
        {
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
    grid: &Grid,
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
            && (tick.team_support() || scene.distance(foe.point) < tick.entry.reach * 0.9)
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
        if tick.team_support() {
            return None;
        }
        opponent
            .or(targets.foe)
            .map(|foe| Destination(foe.point, "Closing distance"))
    };
    let explore = if tick.mode.showdown() && scene.distance([0.5, 0.5]) > 0.1 {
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
    // Only split from an ally for a box with a clear, safe approach.
    let uncontested_box = if tick.mode.showdown() && targets.foe.is_none() {
        boxes.filter(|dest| steering::clear_path(grid, scene, dest.0))
    } else {
        None
    };
    collect
        .or(uncontested_box)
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
        if direction.is_none() {
            self.movement.heading = None;
        }
        self.movement.last = direction.map(|_| now);
    }

    pub fn decide(&mut self, tick: &Tick) -> Result<Decision> {
        self.decide_for_mode(tick, &tick.settings.game_mode)
    }

    pub fn decide_for_mode(&mut self, tick: &Tick, mode: &str) -> Result<Decision> {
        let previous_heading = self.movement.heading.take();
        let previous_cube = self.cube.take();
        let previous_ally = self.ally_anchor.take();
        if self.script.as_ref().is_some_and(|s| !s.matches(tick)) {
            self.script = None;
        }
        let (Some(actor), Some(mask)) = (player(tick.objects), tick.terrain) else {
            self.movement(None, tick.now);
            self.cube = None;
            self.senses.reset();
            self.spline_cache = Default::default();
            self.duel = Default::default();
            self.damage = Default::default();
            self.reserve = Default::default();
            self.portal_since = None;
            self.tracker = Tracker::default();
            self.possession = None;
            return Ok(Decision {
                reason: "Player not detected".into(),
                ..Decision::default()
            });
        };
        let mask = &self.reduction.movement_mask(mask, &tick.entry.brawler);
        let excluded = |o: &Detection| {
            if tick.mode == Mode::Ball {
                matches!(o.label, "power_cube" | "box")
            } else {
                tick.mode.showdown() && o.label == "ball"
            }
        };
        let filtered;
        let objects = if (tick.mode == Mode::Ball || tick.mode.showdown())
            && tick.objects.iter().any(excluded)
        {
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
        let glow = tick.mode == Mode::Ball && hud::possession(tick.frame);
        let holding = glow
            || tick.mode == Mode::Ball
                && self
                    .possession
                    .is_some_and(|last| (0.0..0.24).contains(&(stamp - last)))
                && !objects
                    .iter()
                    .any(|o| o.label == "ball" && scene.distance(o.point) > 0.11);
        let mut finish = None;
        let tracking_ball = holding && mode == crate::settings::BRAWL_BALL;
        if tracking_ball {
            self.senses.update(tick, &scene, true);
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
                    self.tracker = Tracker::default();
                    return Ok(ball::shot(&scene, p));
                }
                ball::Play::Carry(p) => finish = Some(p),
                ball::Play::Regular => (),
            }
            if finish.is_none()
                && let Some(aim) = if tracking_ball {
                    ball::pass(&scene, &self.senses)
                } else {
                    scene.pass()
                }
            {
                self.tracker = Tracker::default();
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
        let avoid_gas = tick.mode != Mode::Ball;
        let grid = self.reduction.grid(mask, ratio, avoid_gas);
        let planner = self
            .planner
            .get_or_insert_with(|| Planner::new(grid.clone()));
        planner.update(grid.clone());
        let enhanced = tick.team_support()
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
            self.senses.update(tick, &scene, false);
        } else if !tracking_ball {
            self.senses = Default::default();
        }
        let mut targets = self.tracker.select(&scene, tick, holding);
        // select only retains an in-range, unobstructed candidate here. If
        // every predicted intercept failed, aim directly instead of rushing.
        let known_balanced = tick.entry.style == "balanced" && !tick.entry.brawler.is_empty();
        if (tick.team_support() || tick.mode == Mode::Ball || known_balanced)
            && targets.attack_offset.is_none()
            && let Some(actor) = targets.selected
        {
            let offset = scene.offset(actor.point);
            targets.attack_offset = (norm(offset) > 1e-5).then_some(offset);
        }
        let conserve = tick.mode.showdown()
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
        let (health, rounds) = if tick.settings.read_badges && !(enhanced || remember || holding) {
            perception::player_readings(tick.frame, [pos[0] * ratio, pos[1]])
        } else {
            (self.senses.health, self.senses.ammo)
        };
        let recovering = if conserve {
            self.reserve.update(stamp, health, rounds)
                || (outlook == duel::Outlook::Withdraw && health.is_some_and(|v| v < 0.65))
                || (health.is_some_and(|v| v < 0.6)
                    && rounds.is_some_and(|n| n <= 1)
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
            targets.attack_offset = targets::intercept(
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
            .filter(|&v| norm(v) > 1e-5)
            .or_else(|| (x.hypot(y) > 1e-5).then_some([x, y]));
        }

        if recovering {
            let urgent = outlook == duel::Outlook::Finish
                || targets
                    .selected
                    .is_some_and(|o| o.label == "enemy" && reserve::urgent(&scene, tick, o, mode));
            if !urgent {
                targets.attack_offset = None;
            }
        }
        if conserve && rounds == Some(0) {
            targets.attack_offset = None;
        }
        if recovering
            && targets.threats.is_empty()
            && let Some(foe) = targets
                .foe
                .filter(|o| o.label == "enemy" && scene.distance(o.point) < tick.entry.reach * 1.15)
        {
            targets.threats.push(foe.point);
        }
        let visible_threat = !targets.threats.is_empty();
        if remember && !holding {
            targets
                .threats
                .extend(self.senses.bushes.nearby(&scene, stamp));
        }
        let origin = grid.cell(pos);
        let retreat = !targets.threats.is_empty();
        let near_gas = grid.gas_distance(origin) <= gas::MARGIN;
        let check_color = tick.mode.showdown() && grid.clearance.is_empty();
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
            attack_offset: targets.attack_offset,
            aim: targets.attack_offset.and_then(unit),
            ability: targets.attack_offset.map(|_| "attack"),
            holding_ball: holding,
            target_label: targets.selected.map(|o| o.label),
            ..Default::default()
        };
        let damage_exit = if (!holding || tracking_ball) && !near_gas && gas.is_none() {
            self.damage.route(
                &scene,
                planner,
                health,
                stamp,
                targets.foe.map(|actor| actor.point),
                self.movement.last.is_none(),
            )
        } else {
            None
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
            if gas.is_none() && !near_gas && damage_exit.is_none() {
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
        if tick.mode.showdown()
            && !holding
            && near_gas
            && !retreat
            && !recovering
            && targets.foe.is_none()
            && health.is_none_or(|hp| hp >= 0.65)
            && !tick.entry.style.starts_with("pyla:")
        {
            if let Some(cube) = self
                .edge_pickup
                .target(&scene, &grid, stamp, self.senses.pace)
            {
                decision.reason = "Collecting storm-edge cube".into();
                decision.direction = unit(scene.offset(cube));
                decision.path = vec![pos, cube];
                return Ok(decision);
            }
        } else if !near_gas {
            self.edge_pickup = Default::default();
        } else {
            self.edge_pickup.interrupt();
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
        if let Some(path) = damage_exit {
            decision.reason = "Leaving damage zone".into();
            decision.direction = step(&path).and_then(unit);
            decision.path = path.iter().map(|&p| grid.center(p)).collect();
            if decision.target_label != Some("enemy") || targets.ball_near {
                decision.aim = None;
                decision.ability = None;
                decision.target_label = None;
            }
            return Ok(decision);
        }
        let objective = if !holding && !retreat && !recovering && gas.is_none() {
            let visible = Objective::choose(&scene, planner, origin, tick);
            if !tick.team_support() {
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
            &grid,
            &targets,
            tick,
            decision.aim,
            holding,
            objective.as_ref(),
        );
        if tick.settings.spline_paths
            && tick.mode == Mode::TeamShowdown
            && !retreat
            && !holding
            && !recovering
            && gas.is_none()
            && !near_gas
            && matches!(dest.1, "Moving toward an ally" | "Exploring")
        {
            let prior = previous_ally.filter(|(_, at)| (0.0..=0.35).contains(&(stamp - at)));
            let pan = if enhanced || remember {
                self.senses.frame_pan
            } else {
                [0.; 2]
            };
            let prior = prior.map(|(p, at)| ([p[0] + pan[0] / ratio, p[1] + pan[1]], at));
            self.ally_anchor = if let Some(ally) = targets.ally {
                let point = prior
                    .map(|(p, _)| p)
                    .filter(|&p| norm(relative(p, ally.point, ratio)) < 0.025)
                    .unwrap_or(ally.point);
                Some((point, stamp))
            } else {
                prior
            };
            if let Some((p, _)) = self.ally_anchor
                && p.iter().all(|v| (0.0..1.).contains(v))
                && !exposed_approach(&scene, tick, p)
            {
                dest = if scene.distance(p) > 0.18 {
                    Destination(p, "Moving toward an ally")
                } else {
                    Destination(pos, "Guarding position")
                };
            }
        }
        if retreat && !visible_threat {
            dest.1 = "Avoiding last known bush position";
        }
        if let Some(p) = peek_at
            && matches!(
                dest.1,
                "Closing distance" | "Guarding position" | "Exploring"
            )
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
        if tick.mode.showdown()
            && targets.foe.is_none()
            && !self.senses.bushes.active()
            && !near_gas
            && gas.is_none()
            && matches!(
                dest.1,
                "Guarding position" | "Holding position" | "Recovering health"
            )
            && let Some(p) = bushes::nearby_cover(&scene, &grid)
        {
            dest = Destination(p, "Moving into nearby cover");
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
        if tick.mode.showdown()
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
        if tick.mode.showdown()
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
        let field = pickup_grid.as_deref().unwrap_or(&grid);
        let curve = if tick.settings.spline_paths && !retreat && !near_gas && gas.is_none() {
            self.spline_cache
                .plan(field, &scene, &path, stamp, dest, self.senses.camera)
        } else {
            self.spline_cache = Default::default();
            None
        };
        decision.direction = if let Some(points) = &curve {
            spline::direction(field, &scene, points)
        } else if tick.settings.smooth_movement && gas.is_none() {
            let field = pickup_grid.as_ref().unwrap_or(&grid);
            steering::direction(field, &scene, &path, (!retreat).then_some(dest.0))
        } else {
            step(&path).and_then(unit)
        };
        if tick.settings.smooth_movement
            && !retreat
            && !near_gas
            && gas.is_none()
            && let Some(desired) = decision.direction
        {
            let heading = steering::Heading::update(
                previous_heading
                    .filter(|_| self.movement.risk_aware_heading == pickup_grid.is_some()),
                desired,
                stamp,
                pickup_grid.as_deref().unwrap_or(&grid),
                &scene,
            );
            decision.direction = Some(heading.direction);
            self.movement.heading = Some(heading);
            self.movement.risk_aware_heading = pickup_grid.is_some();
        }
        let planned = curve.as_ref().map(|_| path.clone());
        if !holding
            && gas.is_none()
            && !near_gas
            && tick.settings.projectile_dodge
            && let Some(dir) = self.senses.dodge(&scene, &grid, decision.direction)
        {
            self.movement.heading = None;
            decision.direction = Some(dir);
            dest.1 = "Dodging incoming shot";
            path = Arc::default();
        }
        if check_color {
            gas = cloud(&scene, tick.frame, gas, decision.direction);
        }
        if let Some(danger) = gas {
            self.movement.heading = None;
            self.cube = None;
            path = escape(planner, &scene, &targets.threats, danger, true);
            dest.1 = "Avoiding Showdown gas";
            decision.direction = step(&path).and_then(unit);
        }
        if !near_gas
            && gas.is_none()
            && grid.safe_ground(origin)
            && path
                .iter()
                .skip(1)
                .take(4)
                .any(|&p| damage::marked(&scene, grid.center(p)))
        {
            if let Some(route) =
                damage::detour(&scene, pickup_grid.as_ref().unwrap_or(&grid), &path)
            {
                self.movement.heading = None;
                decision.direction = step(&route).and_then(unit);
                dest.1 = "Routing around damage zone";
                path = route;
            } else {
                decision.direction = None;
                dest.1 = "Waiting outside damage zone";
                path = Arc::default();
            }
        }
        decision.reason = dest.1.into();
        decision.path = curve
            .filter(|_| planned.as_ref().is_some_and(|p| Arc::ptr_eq(p, &path)))
            .unwrap_or_else(|| path.iter().map(|&p| grid.center(p)).collect());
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
