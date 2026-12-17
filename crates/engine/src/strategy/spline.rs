// Interpolate the route's turning points with cubic Hermite segments. Limit
// each tangent to the shorter neighboring leg to avoid loops at short legs.
use super::{Cell, Grid, Point, Scene, norm, relative, steering, unit};

fn tangent(a: Point, b: Point, c: Point, ratio: f64) -> Point {
    let incoming = relative(b, a, ratio);
    let outgoing = relative(c, b, ratio);
    let length = norm(incoming).min(norm(outgoing));
    let sum = std::array::from_fn(|i| {
        incoming[i] / norm(incoming).max(1e-9) + outgoing[i] / norm(outgoing).max(1e-9)
    });
    let [x, y] = unit(sum).unwrap_or([0.; 2]);
    [x * length / ratio, y * length]
}

fn sample(a: Point, b: Point, start: Point, end: Point, t: f64) -> Point {
    let u = 1. - t;
    std::array::from_fn(|i| {
        u * u * (1. + 2. * t) * a[i] + t * t * (3. - 2. * t) * b[i] + t * u * u * start[i]
            - t * t * u * end[i]
    })
}

// Roll back only this span if any chord crosses blocked terrain.
fn append_span(
    points: &mut Vec<Point>,
    b: Point,
    start: Point,
    end: Point,
    size: Point,
    clear: &impl Fn(Point, Point) -> bool,
) -> Result<(), f64> {
    let mark = points.len();
    let a = points[mark - 1];
    let count = (((b[0] - a[0]).abs() * size[0]).max((b[1] - a[1]).abs() * size[1]) * 2.)
        .ceil()
        .clamp(4., 96.) as usize;
    let mut last = a;
    for j in 1..=count {
        let t = j as f64 / count as f64;
        let p = if j == count {
            b
        } else {
            sample(a, b, start, end, t)
        };
        if !clear(last, p) {
            points.truncate(mark);
            return Err(t);
        }
        points.push(p);
        last = p;
    }
    Ok(())
}

fn append_leg(
    points: &mut Vec<Point>,
    b: Point,
    start: Point,
    end: Point,
    size: Point,
    clear: &impl Fn(Point, Point) -> bool,
) -> bool {
    let a = *points.last().unwrap();
    let Err(at) = append_span(points, b, start, end, size, clear) else {
        return true;
    };
    // The original grid leg is straight. Anchor a repair on it near the
    // collision, and allow each side its own tangent at the new waypoint.
    let t = at.clamp(0.2, 0.8);
    let split: Point = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
    let first = std::array::from_fn(|i| split[i] - a[i]);
    let second = std::array::from_fn(|i| b[i] - split[i]);
    for (to, left, right) in [
        (split, start.map(|v| v * t), first),
        (b, second, end.map(|v| v * (1. - t))),
    ] {
        if append_span(points, to, left, right, size, clear).is_err() {
            if !clear(*points.last().unwrap(), to) {
                return false;
            }
            points.push(to);
        }
    }
    true
}

pub(super) fn route(grid: &Grid, scene: &Scene, path: &[Cell]) -> Option<Vec<Point>> {
    if path.len() < 3 {
        return None;
    }
    let mut knots = vec![(0, scene.player.point)];
    for (i, group) in path.windows(3).enumerate() {
        let [a, b, c] = [group[0], group[1], group[2]];
        let delta =
            |p: Cell, q: Cell| [q[0] as isize - p[0] as isize, q[1] as isize - p[1] as isize];
        if delta(a, b) != delta(b, c) {
            knots.push((i + 1, grid.center(b)));
        }
    }
    if knots.len() == 1 {
        return None;
    }
    knots.push((path.len() - 1, grid.center(*path.last()?)));
    let mut points = vec![knots[0].1];
    for (i, pair) in knots.windows(2).enumerate() {
        let [(from, a), (to, b)] = [pair[0], pair[1]];
        let leg = [b[0] - a[0], b[1] - a[1]];
        let start = if i == 0 {
            leg
        } else {
            tangent(knots[i - 1].1, a, b, scene.ratio)
        };
        let end = knots
            .get(i + 2)
            .map_or(leg, |&(_, c)| tangent(a, b, c, scene.ratio));
        let clear = |from, to: Point| {
            to.iter().all(|v| (0.0..1.).contains(v))
                && steering::open(grid, from, to)
                && scene.mask.clear(from, to, true)
        };
        let mark = points.len();
        if !append_leg(
            &mut points,
            b,
            start,
            end,
            [grid.w as f64, grid.h as f64],
            &clear,
        ) {
            // Keep the planner's already-selected steps only on this leg.
            // A rejected near-wall prefix must not erase later open bends.
            points.truncate(mark);
            points.extend(path[from + 1..=to].iter().map(|&cell| grid.center(cell)));
        }
    }
    Some(points)
}

pub(super) fn direction(grid: &Grid, scene: &Scene, points: &[Point]) -> Option<Point> {
    let mut heading = None;
    for &p in points.iter().skip(1) {
        if !steering::clear_path(grid, scene, p) {
            break;
        }
        heading = unit(scene.offset(p));
        if scene.distance(p) >= 0.035 {
            break;
        }
    }
    heading
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn near_wall_prefix_keeps_the_open_bends_of_an_ally_route() {
        use crate::vision::{Detection, Terrain};
        let mut grid = Grid {
            w: 12,
            h: 12,
            fastest: 1.,
            costs: vec![1.; 144],
            clearance: vec![super::super::gas::SAFE; 144],
        };
        let path = [
            [2, 2],
            [3, 2],
            [4, 2],
            [4, 3],
            [4, 4],
            [5, 5],
            [6, 6],
            [7, 6],
            [8, 6],
        ];
        let start = grid.index(path[0]);
        grid.costs[start] = 2.;
        let player = Detection {
            label: "player",
            point: grid.center(path[0]),
            score: 1.,
            bounds: [0.; 4],
        };
        let mask = Terrain {
            w: 12,
            h: 12,
            data: vec![0; 144].into(),
        };
        let scene = Scene {
            objects: &[],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        let points = route(&grid, &scene, &path).unwrap();
        assert_eq!(
            &points[..3],
            &[player.point, grid.center(path[1]), grid.center(path[2])]
        );
        let corner = grid.center(path[2]);
        let next = grid.center(path[4]);
        assert!(
            points[3..]
                .iter()
                .any(|p| p[1] > corner[1] && p[1] < next[1] && (p[0] - corner[0]).abs() > 1e-5)
        );
        assert_eq!(points.last(), Some(&grid.center(path[8])));
    }

    #[test]
    fn blocked_curve_adds_a_safe_waypoint_and_preserves_prior_points() {
        let a = [0.2, 0.5];
        let b = [0.8, 0.5];
        let mut points = vec![[0.1, 0.6], a];
        let clear = |_: Point, p: Point| p[1] >= 0.49;
        assert!(append_leg(
            &mut points,
            b,
            [0.6, -0.5],
            [0.6, 0.5],
            [40., 40.],
            &clear
        ));
        assert_eq!(points[..2], [[0.1, 0.6], a]);
        assert_eq!(points.last(), Some(&b));
        assert!(points[2..points.len() - 1].iter().any(|p| p[1] == 0.5));
        assert!(points.windows(2).all(|p| clear(p[0], p[1])));
        assert!(!append_leg(
            &mut points,
            [0.9, 0.5],
            [0.1, 0.],
            [0.1, 0.],
            [40., 40.],
            &|_, p| p[0] < 0.85
        ));
    }

    #[test]
    fn cubic_interpolates_anchors_and_bends_between_them() {
        let (a, b, c) = ([0., 0.], [0.5, 0.], [0.5, 0.5]);
        let m = tangent(a, b, c, 1.);
        assert_eq!(sample(a, b, [0.5, 0.], m, 0.), a);
        assert_eq!(sample(a, b, [0.5, 0.], m, 1.), b);
        assert_eq!(sample(b, c, m, [0., 0.5], 0.), b);
        assert!(sample(a, b, [0.5, 0.], m, 0.5)[1] < 0.);
    }
}
