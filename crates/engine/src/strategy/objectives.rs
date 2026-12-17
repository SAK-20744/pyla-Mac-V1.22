use super::{
    Cell, Decision, Grid, Path, Planner, Point, Route, Scene, Targets, Tick, pickups, relative,
    route, steering, unit,
};
use std::sync::Arc;

pub(super) struct Objective {
    target: Option<Intent>,
    pub point: Option<Point>,
    path: Path,
    alongside: bool,
    pub pickup_grid: Option<Arc<Grid>>,
}

pub(super) fn crosses_danger([x, y]: Point, [ex, ey]: Point, radius: f64) -> bool {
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
    let radius = tick.entry.safe_range();
    let offset = scene.offset(goal);
    scene.objects.iter().any(|enemy| {
        enemy.label == "enemy"
            && crosses_danger(offset, scene.offset(enemy.point), radius)
            && scene.mask.clear(scene.player.point, enemy.point, false)
    })
}

impl Objective {
    pub fn select(
        scene: &Scene,
        planner: &mut Planner,
        tick: &Tick,
        routes: &mut Option<pickups::Routes>,
        cube: &mut Option<(Point, f64)>,
        previous: Option<(Point, f64)>,
    ) -> Option<Self> {
        let origin = planner.grid.cell(scene.player.point);
        let visible = Self::choose(scene, planner, origin, tick, routes);
        if !tick.team_support() {
            return visible;
        }
        if let Some(goal) = visible {
            if goal.target == Some(Intent::Cube) {
                *cube = goal.point.map(|p| (p, tick.captured_at));
            }
            return Some(goal);
        }
        let (point, seen) = previous?;
        if !(0.0..=0.25).contains(&(tick.captured_at - seen))
            || scene.objects.iter().any(|o| o.label == "power_cube")
            || exposed_approach(scene, tick, point)
        {
            return None;
        }
        let goal = Self::resume_cube(scene, planner, origin, point)?;
        *cube = previous;
        Some(goal)
    }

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
            target: Some(Intent::Cube),
            point: Some(point),
            path,
            alongside: false,
            pickup_grid: None,
        })
    }

    fn choose(
        scene: &Scene,
        planner: &mut Planner,
        origin: Cell,
        tick: &Tick,
        routes: &mut Option<pickups::Routes>,
    ) -> Option<Self> {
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
            let (path, pickup_grid) =
                pickups::Routes::find(routes, scene, tick, planner, origin, goals);
            if let Some(obj) = path.last().and_then(|cell| points.get(cell)) {
                return Some(Self {
                    target: Some(if obj.label == "ball" {
                        Intent::Ball
                    } else {
                        Intent::Cube
                    }),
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    ProtectBall,
    Retreat,
    Carry,
    Strafe,
    Approach,
    Explore,
    Follow,
    Accompany,
    SupportCarrier,
    Box,
    Hold,
    Cover,
    AvoidBush,
    Peek,
    Score,
    Recover,
    Support,
    Unstick,
    Dodge,
    AvoidGas,
    LeaveDamage,
    Detour,
    Wait,
    Cube,
    Ball,
}

impl Intent {
    pub fn label(self) -> &'static str {
        match self {
            Self::ProtectBall => "Protecting the ball",
            Self::Retreat => "Backing away",
            Self::Carry => "Carrying the ball",
            Self::Strafe => "Moving and firing",
            Self::Approach => "Closing distance",
            Self::Explore => "Exploring",
            Self::Follow => "Moving toward an ally",
            Self::Accompany => "Moving alongside teammate",
            Self::SupportCarrier => "Supporting ally near the ball",
            Self::Box => "Moving toward a box",
            Self::Hold => "Holding position",
            Self::Cover => "Taking cover",
            Self::AvoidBush => "Avoiding the last enemy position",
            Self::Peek => "Peeking around cover",
            Self::Score => "Carrying the ball into the goal",
            Self::Recover => "Recovering health",
            Self::Support => "Supporting teammate",
            Self::Unstick => "Getting unstuck",
            Self::Dodge => "Dodging incoming shot",
            Self::LeaveDamage => "Leaving damage zone",
            Self::AvoidGas => "Avoiding Showdown gas",
            Self::Detour => "Routing around damage zone",
            Self::Wait => "Waiting outside damage zone",
            Self::Cube => "power_cube",
            Self::Ball => "ball",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Destination(pub Point, pub Intent);

pub(super) fn choose_destination(
    scene: &Scene,
    targets: &Targets,
    tick: &Tick,
    decision: &Decision,
    grid: &Grid,
    objective: Option<&Objective>,
) -> Destination {
    let [x, y] = scene.player.point;
    let ratio = scene.ratio;
    let style = tick.entry.style.as_str();
    if let Some([dx, dy]) = targets.threats.first() {
        return if decision.holding_ball {
            let shift = if x >= *dx { 0.24 } else { -0.24 };
            Destination([x + shift / ratio, y], Intent::ProtectBall)
        } else {
            Destination([2. * x - dx, 2. * y - dy], Intent::Retreat)
        };
    }
    if decision.holding_ball {
        return Destination([0.5, 0.18], Intent::Carry);
    }
    let approach = || {
        let opponent = targets
            .selected
            .filter(|o| decision.aim.is_some() && o.label != "box");
        if let (Some(foe), Some([ax, ay])) = (opponent, decision.aim)
            && (tick.team_support() || scene.distance(foe.point) < tick.entry.reach * 0.9)
        {
            let shift = if (tick.now / 1.4) as u64 % 2 == 1 {
                0.16
            } else {
                -0.16
            };
            return Some(Destination(
                [x - ay * shift / ratio, y + ax * shift],
                Intent::Strafe,
            ));
        }
        if tick.team_support() {
            return None;
        }
        opponent
            .or(targets.foe)
            .map(|foe| Destination(foe.point, Intent::Approach))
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
    let explore = Destination(explore, Intent::Explore);
    let follow = |min: f64| {
        targets
            .ally
            .filter(|&p| scene.distance(p) > min && !exposed_approach(scene, tick, p))
            .map(|p| Destination(p, Intent::Follow))
    };
    let collect = objective.map(|goal| {
        let reason = if goal.alongside && style != "custom" {
            Intent::Accompany
        } else {
            Intent::SupportCarrier
        };
        Destination(goal.point.unwrap_or([x, y]), goal.target.unwrap_or(reason))
    });
    let boxes = targets.crate_pos.map(|p| Destination(p, Intent::Box));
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
        return Destination([x, y], Intent::Hold);
    }
    if let Some(goal) = collect {
        return goal;
    }
    if style == "support"
        && let Some(ally) = follow(0.22)
    {
        if tick.team_support()
            && targets.foe.is_none()
            && let Some(p) = targets.crate_pos
            && scene.distance(p) <= 0.6
            && steering::clear_path(grid, scene, p)
        {
            return Destination(p, Intent::Box);
        }
        return ally;
    }
    (if style == "survive" { None } else { approach() })
        .or(boxes)
        .or_else(|| follow(0.18))
        .unwrap_or(explore)
}

pub(super) fn escape(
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

pub(super) fn movement_path(
    planner: &mut Planner,
    scene: &Scene,
    objective: Option<Objective>,
    dest: Destination,
    aim: Option<Point>,
) -> Path {
    let Destination(p, reason) = dest;
    if let Some(goal) = objective
        && (goal.point == Some(p) || matches!(reason, Intent::Accompany | Intent::SupportCarrier))
    {
        return goal.path;
    }
    let grid = &planner.grid;
    let [x, y] = scene.player.point;
    let origin = grid.cell([x, y]);
    let target = grid.cell(p);
    let mut alternatives = vec![];
    if reason == Intent::Approach && aim.is_none() {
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
    let opposite = if reason == Intent::Strafe {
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
