// Only numeric queries cross the script boundary. The existing planner owns
// the terrain and route cache, so scripts don't need a second copy of the grid.
use super::{Planner, Route, Scene, Tick, gas, steering, step, unit};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub(super) fn query(
    planner: &mut Planner,
    scene: &Scene,
    tick: &Tick,
    [op, x, y, sx, sy, margin]: [f64; 6],
) -> Result<Value> {
    ensure!(
        [x, y, sx, sy]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1e7),
        "Invalid navigation coordinates"
    );
    ensure!(
        margin == -1. || (0.0..=30.).contains(&margin),
        "Invalid gas margin"
    );
    let grid = planner.grid.clone();
    let w = 1080. * scene.ratio;
    let goal = [x / w, y / 1080.];
    let start = [sx / w, sy / 1080.];
    let cell = grid.cell(goal);
    let origin = grid.cell(start);
    let inside = goal.iter().all(|v| (0.0..1.).contains(v));
    let limit = if margin < 0. {
        gas::MARGIN
    } else {
        (margin * 54. * grid.h as f64 / 1080.).ceil() as u8
    };
    let safe = |p| grid.clearance.is_empty() || grid.gas_distance(p) > limit;
    match op {
        3. => {
            return Ok(json!(
                inside && grid.cost(cell) >= 1. && grid.cost(cell) < 3. && safe(cell)
            ));
        }
        4. => {
            let mut distances = json!({});
            for (name, dx, dy) in [
                ("left", -1, 0),
                ("right", 1, 0),
                ("up", 0, -1),
                ("down", 0, 1),
            ] {
                let mut p = cell;
                let mut distance = None;
                for i in 0..=grid.w.max(grid.h) {
                    if p[0] >= grid.w || p[1] >= grid.h {
                        break;
                    }
                    if grid.gas_distance(p) == 0 {
                        distance = Some(i as f64 * 20. / grid.h as f64);
                        break;
                    }
                    p = [p[0].wrapping_add_signed(dx), p[1].wrapping_add_signed(dy)];
                }
                distances[name] = json!(distance.filter(|d| *d <= sx));
            }
            return Ok(
                json!({"in_gas":inside.then(||grid.gas_distance(cell)==0),"distances":distances}),
            );
        }
        2. if safe(origin) => return Ok(Value::Null),
        0. | 1. | 2. => (),
        _ => anyhow::bail!("Unknown navigation query"),
    }
    let route = if op == 2. {
        Route::ClearGas
    } else {
        Route::Move {
            target: cell,
            alternatives: vec![],
            opposite: None,
        }
    };
    let path = planner.find(origin, route);
    if path.is_empty() || !safe(*path.last().unwrap()) {
        return Ok(Value::Null);
    }
    if op == 1. {
        let mut points: Vec<_> = path
            .iter()
            .map(|&p| {
                let [a, b] = grid.center(p);
                [a * w, b * 1080.]
            })
            .collect();
        points[0] = [sx, sy];
        if path.last() == Some(&cell) && points.len() > 1 {
            if inside {
                *points.last_mut().unwrap() = [x, y];
            } else {
                points.push([x, y]);
            }
        }
        return Ok(json!(points));
    }
    let dir = if tick.settings.smooth_movement && op == 0. {
        steering::direction(&grid, scene.mask, scene, &path, Some(goal))
    } else {
        step(&path).and_then(unit)
    };
    Ok(json!(dir.map(|[x, y]| [100. * x, 100. * y])))
}
