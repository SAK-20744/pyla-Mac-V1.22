mod ball;
mod bushes;
mod damage;
mod gadget;
mod gas;
mod grid;
mod motion;
mod navigation;
mod objectives;
mod peek;
mod perception;
mod pickups;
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
    settings::{BRAWL_BALL, DUO, Entry, Point, SOLO, Settings, TRIO},
    vision::{Detection, Terrain},
};
use anyhow::Result;
pub(crate) use gadget::gadget_aim;
use grid::{Cell, Grid, Reduction};
use objectives::{
    Destination, Intent, Objective, choose_destination, crosses_danger, escape, movement_path,
};
use route::{Path, Planner, Route};
pub(crate) use script::check_worker;
pub use script::import;
use std::sync::Arc;
pub(crate) use support::{safe_landing, support_super};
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
    #[serde(skip)]
    pub attack_offset: Option<Point>,
    #[serde(skip)]
    pub script_aims: Vec<Option<Point>>,
    pub script_actions: Option<Vec<String>>,
}

impl Decision {
    pub(crate) fn script_aim(&self, index: usize) -> Option<(Point, f64)> {
        let offset = self.script_aims.get(index).copied().flatten()?;
        Some((unit(offset)?, norm(offset)))
    }

    fn apply_script(&mut self, output: script::Output) -> Option<Point> {
        self.ability = output
            .actions
            .iter()
            .any(|s| s == "attack")
            .then_some("attack");
        self.script_aims = output.aims;
        if let Some(i) = output
            .actions
            .iter()
            .position(|a| matches!(a.as_str(), "attack" | "hold"))
            && let Some((aim, _)) = self.script_aim(i)
        {
            self.aim = Some(aim);
        }
        self.script_actions = Some(output.actions);
        unit(output.movement)
    }

    fn follow_path(&mut self, grid: &Grid, path: &[Cell], intent: Intent) {
        self.reason = intent.label().into();
        self.direction = step(path).and_then(unit);
        self.path = path.iter().map(|&p| grid.center(p)).collect();
    }

    fn clear_attack(&mut self) {
        self.aim = None;
        self.ability = None;
        self.target_label = None;
        self.attack_offset = None;
    }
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
            BRAWL_BALL => Self::Ball,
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

    fn filter_objects(self, objects: &[Detection]) -> std::borrow::Cow<'_, [Detection]> {
        let excluded = |o: &Detection| match self {
            Self::Ball => matches!(o.label, "power_cube" | "box"),
            Self::Showdown | Self::TeamShowdown => o.label == "ball",
            Self::Auto => false,
        };
        if self != Self::Auto && objects.iter().any(excluded) {
            objects
                .iter()
                .filter(|o| !excluded(o))
                .copied()
                .collect::<Vec<_>>()
                .into()
        } else {
            objects.into()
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
    fn tracked_aim(&self) -> bool {
        self.settings.camera_tracking || self.settings.aim_delay_ms > 0 || self.team_support()
    }

    fn team_support(&self) -> bool {
        self.mode == Mode::TeamShowdown && self.entry.style == "support"
    }
}

#[derive(Default)]
pub struct Strategy {
    tracker: Tracker,
    spline_cache: spline::Cache,
    cube: Option<(Point, f64)>,
    pickups: Option<pickups::Routes>,
    senses: perception::Perception,
    reserve: reserve::Reserve,
    damage: damage::Escape,
    possession: ball::Possession,
    movement: Movement,
    reduction: Reduction,
    planner: Option<Planner>,
    script: Option<script::Style>,
}

#[derive(Default)]
struct Movement {
    heading: Option<steering::Heading>,
    risk_aware_heading: bool,
    guard_since: Option<f64>,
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

// An accidental teleport can leave us holding position on the destination pad.
// Search only nearby dry ground, using the active brawler's movement mask.
fn portal_exit(scene: &Scene, planner: &mut Planner) -> Option<Path> {
    let grid = &planner.grid;
    let pos = scene.player.point;
    let origin = grid.cell(pos);
    let mask = scene.mask;
    let x = ((pos[0] * mask.w as f64) as usize).min(mask.w - 1);
    let y = ((pos[1] * mask.h as f64) as usize).min(mask.h - 1);
    if mask.at(x, y) != 8 {
        return None;
    }
    let [cx, cy] = origin;
    let mut exits = Vec::new();
    for y in cy.saturating_sub(5)..=(cy + 5).min(grid.h - 1) {
        for x in cx.saturating_sub(5)..=(cx + 5).min(grid.w - 1) {
            let p = [x, y];
            if p != origin && grid.safe_ground(p) && grid.gas_distance(p) > gas::MARGIN {
                exits.push(p);
            }
        }
    }
    let path = planner.find(origin, Route::Nearest(exits));
    let grid = &planner.grid;
    let safe = path.iter().skip(1).all(|&p| {
        grid.cost(p) <= 5.0001
            && grid.gas_distance(p) > gas::MARGIN
            && !damage::marked(scene, grid.center(p))
    });
    (safe && (2..=8).contains(&path.len())).then_some(path)
}

impl Strategy {
    pub(crate) fn leave_match(&mut self) {
        *self = Self::default();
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
        let cached = std::mem::take(&mut self.spline_cache);
        let previous_heading = self.movement.heading.take();
        let guard_since = self.movement.guard_since.take();
        let previous_cube = self.cube.take();
        if self.script.as_ref().is_some_and(|s| !s.matches(tick)) {
            self.script = None;
        }
        let (Some(actor), Some(mask)) = (player(tick.objects), tick.terrain) else {
            self.movement(None, tick.now);
            self.cube = None;
            self.senses.reset();
            self.damage = Default::default();
            self.reserve = Default::default();
            self.tracker = Tracker::default();
            self.possession = Default::default();
            return Ok(Decision {
                reason: "Player not detected".into(),
                ..Decision::default()
            });
        };
        let mask = &self.reduction.movement_mask(mask, &tick.entry.brawler);
        let objects = tick.mode.filter_objects(tick.objects);
        let ratio = tick.frame.ratio();
        let scene = Scene {
            objects: &objects,
            player: actor,
            mask,
            ratio,
        };
        let now = tick.now;
        let stamp = tick.captured_at;
        let pos = actor.point;
        let confirmed = self.possession.update(&scene, tick);
        let holding = self.possession.active();
        let mut finish = None;
        let script_name = tick.entry.style.strip_prefix("pyla:");
        let remember = !holding && script_name.is_none() && !tick.entry.brawler.is_empty();
        self.senses.observe(tick, &scene, holding, remember);
        if confirmed {
            let play = ball::play(&scene, tick, &self.senses);
            if let Some(kick) = play.kick(&scene) {
                self.tracker = Tracker::default();
                return Ok(kick);
            }
            if let ball::Play::Carry(p) = play {
                finish = Some(p);
            }
        }
        let avoid_gas = tick.mode != Mode::Ball;
        let grid = self.reduction.grid(mask, ratio, avoid_gas);
        let planner = self
            .planner
            .get_or_insert_with(|| Planner::new(grid.clone()));
        planner.update(grid.clone());
        let mut targets = self.tracker.select(&scene, tick, holding, &self.senses);
        let recovering = self
            .reserve
            .apply(&scene, tick, &self.senses, &mut targets, mode);
        let visible_threat = !targets.threats.is_empty();
        if remember {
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
            attack_offset: targets.attack_offset,
            aim: targets.attack_offset.and_then(unit),
            ability: targets.attack_offset.map(|_| "attack"),
            holding_ball: holding,
            target_label: targets.selected.map(|o| o.label),
            ..Default::default()
        };
        let damage_exit = if !near_gas && gas.is_none() {
            self.damage.route(
                &scene,
                planner,
                self.senses.health,
                stamp,
                targets.foe.map(|actor| actor.point),
                self.movement.last.is_none(),
            )
        } else {
            None
        };
        if !holding && let Some(name) = script_name {
            let style = match self.script.as_mut() {
                Some(style) => style,
                None => self.script.insert(script::Style::new(tick, name)?),
            };
            let output = style.run(tick, &scene, planner, &self.senses, mode)?;
            let direction = decision.apply_script(output);
            if gas.is_none() && !near_gas && damage_exit.is_none() {
                let danger = check_color
                    .then(|| cloud(&scene, tick.frame, None, direction))
                    .flatten();
                if let Some(point) = danger {
                    gas = Some(point);
                } else {
                    decision.reason = name.into();
                    decision.direction = direction;
                    return Ok(decision);
                }
            }
        }
        let mut peek_at = None;
        if tick.settings.smooth_movement
            && !tick.entry.lob
            && script_name.is_none()
            && !holding
            && (!recovering || decision.aim.is_some())
            && !targets.ball_near
            && let Some(foe) = targets.selected.or(targets.foe)
            && foe.label == "enemy"
        {
            (decision.attack_offset, peek_at) = peek::check(
                &scene,
                &grid,
                tick,
                foe.point,
                decision.attack_offset,
                !retreat && gas.is_none() && !near_gas && tick.entry.style != "survive",
            );
            decision.aim = decision.attack_offset.and_then(unit);
            if decision.aim.is_none() {
                decision.clear_attack();
            }
        }
        if let Some(path) = near_gas
            .then(|| planner.find(origin, Route::ClearGas))
            .filter(|path| !path.is_empty())
        {
            decision.follow_path(&grid, &path, Intent::AvoidGas);
            return Ok(decision);
        }
        if let Some(path) = damage_exit {
            decision.follow_path(&grid, &path, Intent::LeaveDamage);
            if decision.target_label != Some("enemy") || targets.ball_near {
                decision.clear_attack();
            }
            return Ok(decision);
        }
        let objective = if !holding && !retreat && !recovering && gas.is_none() {
            Objective::select(
                &scene,
                planner,
                tick,
                &mut self.pickups,
                &mut self.cube,
                previous_cube,
            )
        } else {
            None
        };
        let mut dest =
            choose_destination(&scene, &targets, tick, &decision, &grid, objective.as_ref());
        if retreat && !visible_threat {
            dest.1 = Intent::AvoidBush;
        }
        if let Some(p) = peek_at
            && matches!(dest.1, Intent::Approach | Intent::Explore)
        {
            dest = Destination(p, Intent::Peek);
        }
        if let Some(p) = finish {
            dest = Destination(p, Intent::Score);
        }
        if recovering && !retreat {
            dest = Destination(pos, Intent::Recover);
            decision.clear_attack();
        }
        if !holding
            && !targets.ball_near
            && gas.is_none()
            && tick.settings.read_badges
            && matches!(tick.entry.style.as_str(), "balanced" | "support")
            && let Some(aim) = support::shot(
                &scene,
                tick,
                recovering,
                targets
                    .selected
                    .filter(|o| o.label == "enemy" && decision.aim.is_some())
                    .map(|o| o.point),
                &self.senses,
            )
        {
            decision.aim = Some(aim);
            decision.ability = Some("attack");
            decision.target_label = Some("teammate");
            decision.attack_offset = None;
            if dest.1 == Intent::Peek {
                dest = Destination(pos, Intent::Support);
            }
        }
        if targets.ball_near || decision.aim.is_none() {
            decision.clear_attack();
        }
        let guarding = dest.1 == Intent::Explore
            && tick.team_support()
            && targets.ally.is_some_and(|p| scene.distance(p) <= 0.18);
        if (guarding || dest.1 == Intent::Recover)
            && targets.foe.is_none()
            && !self.senses.bushes.active()
            && !near_gas
            && gas.is_none()
        {
            if guarding {
                self.movement.guard_since = guard_since.filter(|&t| t <= stamp);
            }
            if self.movement.guard_since.is_none_or(|t| stamp - t < 1.2)
                && let Some(p) = bushes::nearby_cover(&scene, &grid)
            {
                if guarding {
                    self.movement.guard_since.get_or_insert(stamp);
                }
                if p != pos {
                    dest = Destination(p, Intent::Cover);
                } else if guarding {
                    dest = Destination(pos, Intent::Hold);
                }
            }
        }
        if !recovering
            && finish.is_none()
            && dest.1 != Intent::Hold
            && self.movement.stalled(&grid, pos, now, retreat)
        {
            let x = if (now / 3.) as u64 % 2 == 1 {
                0.85
            } else {
                0.15
            };
            dest = Destination(
                [x, if holding { pos[1].min(0.45) } else { 0.72 }],
                Intent::Unstick,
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
        let mut leaving_pad = false;
        if tick.mode.showdown()
            && !near_gas
            && gas.is_none()
            && path.len() < 2
            && let Some(exit) = portal_exit(&scene, planner)
        {
            path = exit;
            leaving_pad = true;
            self.cube = None;
            self.pickups = None;
            self.movement = Movement::default();
        }
        let field = pickup_grid.as_deref().unwrap_or(&grid);
        let curve = if tick.settings.spline_paths
            && grid.safe_ground(origin)
            && !leaving_pad
            && !retreat
            && !near_gas
            && gas.is_none()
        {
            self.spline_cache = cached;
            self.spline_cache
                .plan(field, &scene, &path, stamp, dest, self.senses.camera)
        } else {
            None
        };
        let planned = curve.as_ref().map(|_| path.clone());
        decision.direction = if let Some(points) = &curve {
            spline::direction(field, &scene, points)
        } else if tick.settings.smooth_movement && gas.is_none() && !leaving_pad {
            steering::direction(field, &scene, &path, (!retreat).then_some(dest.0))
        } else {
            step(&path).and_then(unit)
        };
        if tick.settings.smooth_movement
            && !retreat
            && !near_gas
            && gas.is_none()
            && !leaving_pad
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
        if !holding
            && gas.is_none()
            && !near_gas
            && tick.settings.projectile_dodge
            && let Some(dir) = self.senses.dodge(&scene, &grid, decision.direction)
        {
            self.movement.heading = None;
            decision.direction = Some(dir);
            dest.1 = Intent::Dodge;
            path = Arc::default();
        }
        if check_color {
            gas = cloud(&scene, tick.frame, gas, decision.direction);
        }
        if let Some(danger) = gas {
            self.movement.heading = None;
            self.cube = None;
            path = escape(planner, &scene, &targets.threats, danger, true);
            dest.1 = Intent::AvoidGas;
            decision.direction = step(&path).and_then(unit);
        }
        if !near_gas
            && gas.is_none()
            && path
                .iter()
                .skip(1)
                .take(2)
                .any(|&p| damage::marked(&scene, grid.center(p)))
        {
            self.movement.heading = None;
            if let Some(route) =
                damage::detour(&scene, pickup_grid.as_ref().unwrap_or(&grid), &path)
            {
                decision.direction = step(&route).and_then(unit);
                dest.1 = Intent::Detour;
                path = route;
            } else {
                decision.direction = None;
                dest.1 = Intent::Wait;
                path = Arc::default();
            }
        }
        decision.reason = if leaving_pad && !path.is_empty() && gas.is_none() {
            "Leaving portal".into()
        } else {
            dest.1.label().into()
        };
        decision.path = if planned.as_ref().is_some_and(|p| Arc::ptr_eq(p, &path)) {
            curve.unwrap_or_default()
        } else {
            self.spline_cache = Default::default();
            path.iter().map(|&p| grid.center(p)).collect()
        };
        Ok(decision)
    }
}
