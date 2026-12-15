use super::{Cell, Grid, Point, Scene, Terrain, gas, step, unit};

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

pub(super) fn direction(
    grid: &Grid,
    mask: &Terrain,
    scene: &Scene,
    path: &[Cell],
    destination: Option<Point>,
) -> Option<Point> {
    let fallback = unit(step(path)?);
    let from = scene.player.point;
    let toward = |point| {
        if open(grid, from, point) && mask.clear(from, point, true) {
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
    // Bound work per tick on winding routes. Preserve the planner's first
    // step when no shortcut is safe, including in the gas margin.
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
