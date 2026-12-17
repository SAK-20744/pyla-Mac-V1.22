use super::{Cell, Grid, Point, Scene, gas, step, unit};

// Walk the segment from the actual sub-cell position. A diagonal crossing
// touches both side cells, so a shortcut can't squeeze between two walls.
pub(super) fn open(grid: &Grid, from: Point, to: Point) -> bool {
    let safe = |p| grid.safe_ground(p) && grid.gas_distance(p) > gas::MARGIN;
    let mut p = grid.cell(from);
    let goal = grid.cell(to);
    let size = [grid.w as f64, grid.h as f64];
    let mut next = [f64::INFINITY; 2];
    let mut stride = [0.; 2];
    let mut sign = [0isize; 2];
    for i in 0..2 {
        if p[i] != goal[i] {
            sign[i] = if goal[i] > p[i] { 1 } else { -1 };
            let boundary = p[i] + usize::from(sign[i] > 0);
            stride[i] = 1. / ((to[i] - from[i]).abs() * size[i]);
            next[i] = (boundary as f64 - from[i] * size[i]).abs() * stride[i];
        }
    }
    while safe(p) {
        if p == goal {
            return true;
        }
        let t = next[0].min(next[1]);
        let old = p;
        for i in 0..2 {
            if next[i] <= t + 1e-9 {
                p[i] = p[i].saturating_add_signed(sign[i]);
                next[i] = if p[i] == goal[i] {
                    f64::INFINITY
                } else {
                    next[i] + stride[i]
                };
            }
        }
        if old[0] != p[0] && old[1] != p[1] && (!safe([old[0], p[1]]) || !safe([p[0], old[1]])) {
            return false;
        }
    }
    false
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub(super) fn clear_path(grid: &Grid, scene: &Scene, to: Point) -> bool {
    let from = scene.player.point;
    to.iter().all(|v| (0.0..=1.0).contains(v))
        && open(grid, from, to)
        && scene.mask.clear(from, to, true)
}

fn safe_heading(grid: &Grid, scene: &Scene, [dx, dy]: Point) -> bool {
    let [x, y] = scene.player.point;
    let ahead = [x + dx * 0.075 / scene.ratio, y + dy * 0.075];
    clear_path(grid, scene, ahead)
}

pub(super) struct Heading {
    pub direction: Point,
    at: f64,
    requested: Point,
    turn_since: Option<f64>,
}

impl Heading {
    pub fn update(
        previous: Option<Self>,
        desired: Point,
        at: f64,
        grid: &Grid,
        scene: &Scene,
    ) -> Self {
        let fresh = Self {
            direction: desired,
            at,
            requested: desired,
            turn_since: None,
        };
        let Some(last) = previous else { return fresh };
        let dt = at - last.at;
        let old = last.direction;
        if !(0.0..=0.22).contains(&dt) || !safe_heading(grid, scene, old) {
            return fresh;
        }
        let alignment = dot(old, desired);
        if alignment < std::f64::consts::FRAC_1_SQRT_2 {
            let since = last
                .turn_since
                .filter(|_| dot(last.requested, desired) >= 0.8)
                .unwrap_or(at);
            if at - since < 0.085 && dt < 0.125 {
                return Self {
                    direction: old,
                    turn_since: Some(since),
                    ..fresh
                };
            }
            return fresh;
        }
        let target = if last.turn_since.is_none() && dt < 0.125 {
            unit([
                last.requested[0] + desired[0],
                last.requested[1] + desired[1],
            ])
            .unwrap_or(desired)
        } else {
            desired
        };
        if dot(old, target) >= 0.998 {
            return Self {
                direction: old,
                ..fresh
            };
        }
        let weight = 1. - (-dt / 0.065).exp();
        let blended = [
            old[0] + (target[0] - old[0]) * weight,
            old[1] + (target[1] - old[1]) * weight,
        ];
        let direction = unit(blended)
            .filter(|&p| safe_heading(grid, scene, p))
            .unwrap_or(desired);
        Self { direction, ..fresh }
    }
}

pub(super) fn direction(
    grid: &Grid,
    scene: &Scene,
    path: &[Cell],
    destination: Option<Point>,
) -> Option<Point> {
    let fallback = unit(step(path)?);
    let toward = |point| {
        if clear_path(grid, scene, point) {
            unit(scene.offset(point))
        } else {
            None
        }
    };
    // Don't smooth away a faster lane chosen by the route search.
    let ahead = path.iter().take(11).skip(1);
    let boost = ahead.clone().position(|&p| grid.cost(p) < 0.98);
    if let Some(i) = boost {
        let lane = ahead.skip(i).take_while(|&&p| grid.cost(p) < 0.98);
        if let Some(dir) = lane.last().and_then(|&p| toward(grid.center(p))) {
            return Some(dir);
        }
        return fallback;
    }
    if let Some(point) = destination.filter(|p| {
        p.iter().all(|v| (0.0..=1.0).contains(v)) && Some(&grid.cell(*p)) == path.last()
    }) && let Some(dir) = toward(point)
    {
        return Some(dir);
    }
    path.iter()
        .take(11)
        .skip(2)
        .rev()
        .find_map(|&p| toward(grid.center(p)))
        .or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_respect_corners_cost_and_gas() {
        let mut grid = Grid {
            w: 5,
            h: 5,
            fastest: 1.,
            costs: vec![1.; 25],
            clearance: vec![gas::SAFE; 25],
        };
        let a = grid.center([0, 0]);
        let b = grid.center([4, 4]);
        assert!(open(&grid, a, b));
        for i in [1, 5, 12] {
            for cost in [0., 2., 8.] {
                grid.costs[i] = cost;
                assert!(!open(&grid, a, b));
                assert!(!open(&grid, b, a));
            }
            grid.costs[i] = 1.;
            grid.clearance[i] = gas::MARGIN;
            assert!(!open(&grid, a, b));
            grid.clearance[i] = gas::SAFE;
        }
    }
}
