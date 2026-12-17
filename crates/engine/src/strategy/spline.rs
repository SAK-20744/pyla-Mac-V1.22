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

pub(super) fn route(grid: &Grid, scene: &Scene, path: &[Cell]) -> Option<Vec<Point>> {
    if path.len() < 3 {
        return None;
    }
    let mut knots = vec![scene.player.point];
    for group in path.windows(3) {
        let [a, b, c] = [group[0], group[1], group[2]];
        let delta =
            |p: Cell, q: Cell| [q[0] as isize - p[0] as isize, q[1] as isize - p[1] as isize];
        if delta(a, b) != delta(b, c) {
            knots.push(grid.center(b));
        }
    }
    if knots.len() == 1 {
        return None;
    }
    knots.push(grid.center(*path.last()?));
    let mut points = vec![knots[0]];
    for (i, pair) in knots.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let leg = [b[0] - a[0], b[1] - a[1]];
        let start = if i == 0 {
            leg
        } else {
            tangent(knots[i - 1], a, b, scene.ratio)
        };
        let end = knots
            .get(i + 2)
            .map_or(leg, |&c| tangent(a, b, c, scene.ratio));
        let count = ((leg[0].abs() * grid.w as f64).max(leg[1].abs() * grid.h as f64) * 2.)
            .ceil()
            .clamp(4., 96.) as usize;
        for j in 1..=count {
            let p = sample(a, b, start, end, j as f64 / count as f64);
            let last = *points.last()?;
            if !p.iter().all(|v| (0.0..1.).contains(v))
                || !steering::open(grid, last, p)
                || !scene.mask.clear(last, p, true)
            {
                // Keep the original grid route if any bend is obstructed.
                return None;
            }
            points.push(p);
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
    fn cubic_interpolates_anchors_and_bends_between_them() {
        let (a, b, c) = ([0., 0.], [0.5, 0.], [0.5, 0.5]);
        let m = tangent(a, b, c, 1.);
        assert_eq!(sample(a, b, [0.5, 0.], m, 0.), a);
        assert_eq!(sample(a, b, [0.5, 0.], m, 1.), b);
        assert_eq!(sample(b, c, m, [0., 0.5], 0.), b);
        assert!(sample(a, b, [0.5, 0.], m, 0.5)[1] < 0.);
    }
}
