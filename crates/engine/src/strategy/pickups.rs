use super::{Cell, Grid, Path, Planner, Point, Route, Scene, Tick, relative};
use std::sync::Arc;

// Score only live pickup routes. The static planner stays available for
// retreat, gas and combat, without stale enemy penalties on the next frame.
pub(super) fn enabled(tick: &Tick) -> bool {
    tick.mode.showdown()
        && matches!(tick.entry.style.as_str(), "balanced" | "support")
        && matches!(
            tick.settings.game_mode.as_str(),
            crate::settings::DUO | crate::settings::TRIO
        )
}

fn exposure(grid: &mut Grid, scene: &Scene, enemy: Point, radius: f64) {
    let [cx, cy] = grid.cell(enemy);
    let span = (radius * grid.h as f64).ceil() as usize + 1;
    let limit = radius * radius;
    for y in cy.saturating_sub(span)..=(cy + span).min(grid.h - 1) {
        for x in cx.saturating_sub(span)..=(cx + span).min(grid.w - 1) {
            let cell = [x, y];
            let index = grid.index(cell);
            if grid.costs[index] <= 0. {
                continue;
            }
            let p = grid.center(cell);
            let [dx, dy] = relative(p, enemy, scene.ratio);
            let d2 = dx * dx + dy * dy;
            if d2 >= limit || !scene.mask.clear(enemy, p, false) {
                continue;
            }
            // Don't cross directly through a defender to get a pickup.
            if d2 < limit * 0.25 {
                grid.costs[index] = 0.;
            } else {
                let risk = (3. * (1. - d2 / limit)) as f32;
                grid.costs[index] = grid.costs[index].max(1.) + risk;
            }
        }
    }
}

pub(super) fn route(
    scene: &Scene,
    tick: &Tick,
    base: &Arc<Grid>,
    origin: Cell,
    mut goals: Vec<Cell>,
) -> (Path, Arc<Grid>) {
    let mut field = base.clone();
    let danger = if tick.entry.retreat_range > 0. {
        tick.entry.retreat_range
    } else {
        tick.entry.reach * 0.45
    };
    let enemies = scene.objects.iter().filter(|o| o.label == "enemy");
    for enemy in enemies.take(12) {
        exposure(Arc::make_mut(&mut field), scene, enemy.point, danger);
    }
    goals.retain(|&p| field.safe_ground(p));
    let mut planner = Planner::new(field.clone());
    let mut best = Path::default();
    let mut lowest = f32::INFINITY;
    goals.sort_by_key(|&[x, y]| x.abs_diff(origin[0]).pow(2) + y.abs_diff(origin[1]).pow(2));
    for &goal in goals.iter().take(4) {
        let path = planner.find(origin, Route::Nearest(vec![goal]));
        if path.last() != Some(&goal) {
            continue;
        }
        let mut cost = 0.;
        for pair in path.windows(2) {
            let [x, y] = pair[0];
            let [a, b] = pair[1];
            let step = if x != a && y != b {
                std::f32::consts::SQRT_2
            } else {
                1.
            };
            cost += step * field.cost(pair[1]);
        }
        let nearby = goals
            .iter()
            .filter(|&&p| {
                p != goal
                    && p[0].abs_diff(goal[0]) + p[1].abs_diff(goal[1]) <= 4
                    && scene.mask.clear(field.center(goal), field.center(p), true)
            })
            .take(2)
            .count();
        cost /= 1. + 0.18 * nearby as f32;
        if cost < lowest {
            best = path;
            lowest = cost;
        }
    }
    (best, field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};

    #[test]
    fn cover_breaks_exposure_and_overlapping_enemy_lanes_cost_more() {
        let player = Detection {
            point: [0.1, 0.5],
            label: "player",
            bounds: [0.; 4],
            score: 1.,
        };
        let mut cells = vec![0; 1600];
        for row in cells.chunks_mut(40) {
            row[24] = 1;
        }
        let terrain = Terrain {
            w: 40,
            h: 40,
            data: Arc::new(cells),
        };
        let scene = Scene {
            mask: &terrain,
            player: &player,
            objects: &[],
            ratio: 1.,
        };
        let mut grid = Grid {
            w: 40,
            h: 40,
            fastest: 1.,
            costs: vec![1.; 1600],
            clearance: vec![],
        };
        exposure(&mut grid, &scene, [0.5, 0.5], 0.3);
        assert_eq!(grid.cost([20, 20]), 0.);
        assert_eq!(grid.cost([28, 20]), 1.);
        let single = grid.cost([12, 20]);
        assert!(single > 1.);
        exposure(&mut grid, &scene, [0.5, 0.55], 0.3);
        assert!(grid.cost([12, 20]) > single);
        assert_eq!(grid.cost([28, 20]), 1.);
    }
}
