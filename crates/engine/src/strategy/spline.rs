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
    // Search both sides of the obstruction in grid-cell units. Commit a
    // candidate only after both curved spans have passed clearance checks.
    let t = at.clamp(0.2, 0.8);
    let leg = [b[0] - a[0], b[1] - a[1]];
    let Some([x, y]) = unit([leg[0] * size[0], leg[1] * size[1]]) else {
        return false;
    };
    let mark = points.len();
    for radius in [0.5, -0.5, 1., -1., 2., -2., 3., -3.] {
        let via = [
            a[0] + leg[0] * t - y * radius / size[0],
            a[1] + leg[1] * t + x * radius / size[1],
        ];
        if !clear(via, via) {
            continue;
        }
        let middle = tangent(a, via, b, size[0] / size[1]);
        if append_span(points, via, start.map(|v| v * t), middle, size, clear).is_ok()
            && append_span(points, b, middle, end.map(|v| v * (1. - t)), size, clear).is_ok()
        {
            return true;
        }
        points.truncate(mark);
    }
    false
}

pub(super) fn route(grid: &Grid, scene: &Scene, path: &[Cell]) -> Option<Vec<Point>> {
    if path.len() < 2 {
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
        if !append_leg(
            &mut points,
            b,
            start,
            end,
            [grid.w as f64, grid.h as f64],
            &clear,
        ) {
            // A distant blocked endpoint must not erase the entire approach.
            // Keep only consecutive, verified steps of this grid leg.
            let mut last = a;
            for &cell in &path[from + 1..=to] {
                let next = grid.center(cell);
                if !clear(last, next) {
                    break;
                }
                points.push(next);
                last = next;
            }
            break;
        }
    }
    Some(points)
}

#[derive(Default)]
pub(super) struct Cache(Option<CachedRoute>);

struct CachedRoute {
    reason: super::Intent,
    goal: Point,
    camera: Point,
    last_seen: f64,
    cursor: usize,
    points: Vec<Point>,
}

impl Cache {
    pub fn plan(
        &mut self,
        grid: &Grid,
        scene: &Scene,
        path: &[Cell],
        at: f64,
        destination: super::Destination,
        camera: Point,
    ) -> Option<Vec<Point>> {
        let super::Destination(goal, reason) = destination;
        if path.len() < 2 {
            self.0 = None;
            return None;
        }
        if let Some(old) = &mut self.0
            && old.reason == reason
            && (0.0..=0.4).contains(&(at - old.last_seen))
        {
            let shift = [
                (camera[0] - old.camera[0]) / scene.ratio,
                camera[1] - old.camera[1],
            ];
            let translate = |p: Point| [p[0] + shift[0], p[1] + shift[1]];
            if norm(relative(goal, translate(old.goal), scene.ratio)) < 0.055 {
                if old.points.len() == 1
                    && at - old.last_seen < 0.12
                    && scene.distance(translate(old.points[0])) < 0.02
                {
                    return Some(vec![scene.player.point]);
                }
                let mut cursor = old.cursor;
                // Only advance along contiguous segments. A nearby later
                // segment on a hairpin must not jump the obstacle between them.
                while cursor + 1 < old.points.len() {
                    let a = scene.offset(translate(old.points[cursor]));
                    let b = scene.offset(translate(old.points[cursor + 1]));
                    let d = [b[0] - a[0], b[1] - a[1]];
                    if norm(b) > 0.012 && a[0] * d[0] + a[1] * d[1] > -(d[0] * d[0] + d[1] * d[1]) {
                        break;
                    }
                    cursor += 1;
                }
                if cursor + 1 < old.points.len() {
                    let a = scene.offset(translate(old.points[cursor]));
                    let b = scene.offset(translate(old.points[cursor + 1]));
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let t = (-(a[0] * d[0] + a[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9))
                        .clamp(0., 1.);
                    let next = translate(old.points[cursor + 1]);
                    if norm([a[0] + t * d[0], a[1] + t * d[1]]) < 0.045
                        && steering::clear_path(grid, scene, next)
                    {
                        let mut remaining = vec![scene.player.point];
                        remaining.extend(old.points[cursor + 1..].iter().copied().map(translate));
                        // Recheck the upcoming movement horizon against live terrain.
                        let clear = remaining
                            .windows(2)
                            .take_while(|w| scene.distance(w[0]) < 0.10)
                            .all(|w| {
                                w[1].iter().all(|v| (0.0..1.).contains(v))
                                    && steering::open(grid, w[0], w[1])
                                    && scene.mask.clear(w[0], w[1], true)
                            });
                        if clear {
                            old.cursor = cursor;
                            old.last_seen = at;
                            return Some(remaining);
                        }
                    }
                }
            }
        }
        let endpoint = grid.center(*path.last()?);
        let straight = path
            .windows(3)
            .all(|w| (0..2).all(|k| w[0][k] + w[2][k] == 2 * w[1][k]));
        let points = if straight && steering::clear_path(grid, scene, endpoint) {
            vec![scene.player.point, endpoint]
        } else {
            route(grid, scene, path)?
        };
        self.0 = Some(CachedRoute {
            reason,
            goal,
            camera,
            last_seen: at,
            cursor: 0,
            points: points.clone(),
        });
        Some(points)
    }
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
    fn an_obstructed_start_emits_no_unsafe_movement() {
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
        assert_eq!(points, [player.point]);
        assert!(direction(&grid, &scene, &points).is_none());
    }

    #[test]
    fn progress_and_small_goal_jitter_reuse_the_same_waypoints() {
        use super::super::Destination;
        use crate::vision::{Detection, Terrain};
        let grid = Grid {
            w: 40,
            h: 40,
            fastest: 1.,
            costs: vec![1.; 1600],
            clearance: vec![],
        };
        let path = [
            [10, 10],
            [11, 10],
            [12, 10],
            [13, 11],
            [14, 12],
            [15, 12],
            [16, 12],
        ];
        let mut player = Detection {
            label: "player",
            point: grid.center(path[0]),
            score: 1.,
            bounds: [0.; 4],
        };
        let mask = Terrain {
            w: 40,
            h: 40,
            data: vec![0; 1600].into(),
        };
        let goal = grid.center(path[6]);
        let mut cache = Cache::default();
        let run = |cache: &mut Cache, player: &Detection, at, goal, path: &[Cell]| {
            let scene = Scene {
                player,
                mask: &mask,
                objects: &[],
                ratio: 1.,
            };
            cache
                .plan(
                    &grid,
                    &scene,
                    path,
                    at,
                    Destination(goal, super::super::Intent::Follow),
                    [0.; 2],
                )
                .unwrap()
        };
        let original = run(&mut cache, &player, 1., goal, &path);
        assert!(original.len() > 3);
        player.point = original[2];
        let remaining = run(
            &mut cache,
            &player,
            1.28,
            [goal[0] + 0.01, goal[1]],
            &path[1..],
        );
        assert_eq!(cache.0.as_ref().unwrap().goal, goal);
        assert_eq!(remaining.first(), Some(&player.point));
        assert!(remaining.len() < original.len());
        let new_goal = grid.center([16, 17]);
        run(
            &mut cache,
            &player,
            1.32,
            new_goal,
            &[[12, 10], [13, 11], [16, 17]],
        );
        assert_eq!(cache.0.as_ref().unwrap().goal, new_goal);
    }

    #[test]
    fn blocked_curve_adds_a_safe_waypoint_and_preserves_prior_points() {
        let a = [0.2, 0.5];
        let b = [0.8, 0.5];
        let mut points = vec![[0.1, 0.6], a];
        let clear = |_: Point, p: Point| !(p[0] > 0.43 && p[0] < 0.57 && p[1] < 0.51);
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
        assert!(points[2..points.len() - 1].iter().any(|p| p[1] > 0.51));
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
