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
        (margin * grid.h as f64 / 20.).floor() as u8
    };
    let mut extended;
    let distances = if limit >= gas::SAFE && !grid.clearance.is_empty() {
        extended = grid
            .clearance
            .iter()
            .map(|&v| if v == 0 { 0 } else { limit + 1 })
            .collect::<Vec<_>>();
        gas::propagate(&mut extended, grid.w);
        &extended
    } else {
        &grid.clearance
    };
    let safe = |p| distances.is_empty() || distances[grid.index(p)] > limit;
    match op {
        3. => {
            return Ok(json!(
                inside
                    && grid.cost(cell) > 0.
                    && grid.cost(cell) < 3.
                    && safe(cell)
                    && !super::damage::marked(scene, goal)
            ));
        }
        4. => {
            ensure!((0.0..=100.0).contains(&sx), "Invalid gas search distance");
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
                    if !inside
                        || p[0] >= grid.w
                        || p[1] >= grid.h
                        || i as f64 * 20. > sx * grid.h as f64
                    {
                        break;
                    }
                    if grid.gas_distance(p) == 0 {
                        distance = Some(i as f64 * 20. / grid.h as f64);
                        break;
                    }
                    p = [p[0].wrapping_add_signed(dx), p[1].wrapping_add_signed(dy)];
                }
                distances[name] = json!(distance);
            }
            return Ok(
                json!({"in_gas":inside.then(||grid.gas_distance(cell)==0),"distances":distances}),
            );
        }
        2. if safe(origin) => return Ok(Value::Null),
        0. | 1. | 2. => (),
        _ => anyhow::bail!("Unknown navigation query"),
    }
    if !start.iter().all(|v| (0.0..1.0).contains(v)) {
        return Ok(Value::Null);
    }
    let mut alternate;
    let planner = if limit > gas::MARGIN && !distances.is_empty() {
        let mut adjusted = (*grid).clone();
        for (i, &distance) in distances.iter().enumerate() {
            if op == 2. {
                adjusted.clearance[i] = if distance > limit {
                    gas::SAFE
                } else {
                    distance.min(gas::MARGIN)
                };
            } else if distance <= limit {
                adjusted.costs[i] = 0.;
            }
        }
        alternate = Planner::new(adjusted.into());
        &mut alternate
    } else {
        planner
    };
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
    if path.last().is_none_or(|&p| !safe(p)) {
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
        if inside && path.last() == Some(&cell) && !super::damage::marked(scene, goal) {
            if points.len() == 1 && [sx, sy] != [x, y] {
                points.push([x, y]);
            } else {
                *points.last_mut().unwrap() = [x, y];
            }
        }
        return Ok(json!(points));
    }
    let dir = if tick.settings.smooth_movement && op == 0. {
        steering::direction(&planner.grid, scene, &path, inside.then_some(goal))
    } else {
        step(&path).and_then(unit)
    };
    Ok(json!(dir.map(|[x, y]| [100. * x, 100. * y])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::Frame,
        settings::Settings,
        strategy::{Mode, Reduction},
        vision::{Detection, GAS, Terrain},
    };

    #[test]
    fn script_routes_respect_custom_gas_clearance_without_changing_the_shared_grid() -> Result<()> {
        let terrain = Terrain {
            w: 80,
            h: 40,
            data: (0..3200)
                .map(|i| if i % 80 < 5 { GAS } else { 0 })
                .collect::<Vec<_>>()
                .into(),
        };
        let settings = Settings::default();
        let grid = Reduction::default().grid(&terrain, 2., true);
        let mut planner = Planner::new(grid.clone());
        let player = Detection {
            label: "player",
            score: 1.,
            point: grid.center([10, 20]),
            bounds: [0.; 4],
        };
        let frame = Frame::bgr(160, 80, vec![0; 160 * 80 * 3])?;
        let tick = Tick {
            frame: &frame,
            objects: &[player],
            terrain: Some(&terrain),
            entry: &settings.queue[0],
            settings: &settings,
            now: 1.,
            captured_at: 1.,
            mode: Mode::Showdown,
        };
        let scene = Scene {
            player: &player,
            objects: tick.objects,
            mask: &terrain,
            ratio: frame.ratio(),
        };
        let mut ask = |args| query(&mut planner, &scene, &tick, args);
        let x = 10.5 * 27.;
        let y = 20.5 * 27.;
        assert_eq!(ask([3., x, y, x, y, -1.])?, true);
        assert_eq!(ask([3., x, y, x, y, 4.])?, false);
        assert_eq!(ask([3., x + 81., y, x, y, 4.])?, true);
        assert_eq!(ask([4., x, y, 5., 0., -1.])?["distances"]["left"], 3.);
        let escape = ask([2., x, y, x, y, 4.])?;
        assert!(escape[0].as_f64().unwrap() > 0.);
        assert!(ask([2., x, y, x, y, -1.])?.is_null());
        assert_eq!(
            ask([1., x + 1., y, x, y, -1.])?,
            json!([[x, y], [x + 1., y]])
        );
        assert_eq!(ask([3., -1., y, x, y, -1.])?, false);
        assert!(ask([0., x, y, -1., y, -1.])?.is_null());
        assert!(ask([0., x, y, x, y, 1e6]).is_err());
        assert!(ask([0., f64::NAN, y, x, y, -1.]).is_err());
        assert!(std::sync::Arc::ptr_eq(&planner.grid, &grid));
        Ok(())
    }
}
