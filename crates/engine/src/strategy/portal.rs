use super::{Cell, Frame, Grid, Path, Planner, Route, Scene, gas};

fn color(frame: &Frame, grid: &Grid, cell: Cell) -> Option<usize> {
    let [x, y] = grid.center(cell);
    let row = frame.row((y * frame.h as f64) as usize);
    let i = 3 * (x * frame.w as f64) as usize;
    let [b, g, r] = [row[i], row[i + 1], row[i + 2]];
    if b > 145 && b > g.saturating_add(35) && r < 125 {
        Some(0)
    } else if g > 125 && g > b.saturating_add(35) && r < 145 {
        Some(1)
    } else {
        None
    }
}

// Require two compact, separated pads of one color in the current view.
// Ignore off-screen links, partial edge detections and ambiguous pairs.
fn pads(scene: &Scene, frame: &Frame, grid: &Grid) -> Vec<[Cell; 2]> {
    let mask = scene.mask;
    type Cluster = (Cell, Vec<Cell>, [usize; 2]);
    let mut clusters = Vec::<Cluster>::new();
    for y in 0..grid.h {
        for x in 0..grid.w {
            let mx = (2 * x + 1) * mask.w / (2 * grid.w);
            let my = (2 * y + 1) * mask.h / (2 * grid.h);
            if mask.at(mx, my) != 8 {
                continue;
            }
            let near = |p: Cell| p[0].abs_diff(x) <= 4 && p[1].abs_diff(y) <= 4;
            let i = clusters.iter().position(|c| near(c.0)).unwrap_or_else(|| {
                clusters.push(([x, y], Vec::new(), [0; 2]));
                clusters.len() - 1
            });
            if i >= 8 {
                return Vec::new();
            }
            clusters[i].1.push([x, y]);
            if let Some(k) = color(frame, grid, [x, y]) {
                clusters[i].2[k] += 1;
            }
        }
    }
    let mut pairs = Vec::new();
    for k in 0..2 {
        let mut group = clusters
            .iter()
            .filter(|c| c.2[k] >= 2 && c.2[k] > 2 * c.2[1 - k]);
        if let (Some(a), Some(b), None) = (group.next(), group.next(), group.next()) {
            let pair = [a, b]
                .map(|c| [0, 1].map(|axis| c.1.iter().map(|p| p[axis]).sum::<usize>() / c.1.len()));
            if [a, b].iter().all(|c| {
                c.1.iter()
                    .all(|&[x, y]| x > 0 && y > 0 && x + 1 < grid.w && y + 1 < grid.h)
            }) && pair.iter().all(|&p| {
                grid.cost(p) > 0.
                    && grid.cost(p) <= 5.
                    && grid.gas_distance(p) > gas::MARGIN
                    && !scene.objects.iter().any(|o| {
                        o.label == "enemy"
                            && super::norm(super::relative(o.point, grid.center(p), scene.ratio))
                                < 0.32
                    })
            }) {
                pairs.push(pair);
            }
        }
    }
    pairs
}

fn cost(path: &[Cell], grid: &Grid) -> f32 {
    path.windows(2)
        .map(|p| {
            let diagonal = p[0][0] != p[1][0] && p[0][1] != p[1][1];
            let scale = if diagonal {
                std::f32::consts::SQRT_2
            } else {
                1.
            };
            grid.cost(p[1]) * scale
        })
        .sum()
}

fn activation_cost(height: usize, pace: Option<f64>) -> f32 {
    pace.map_or(8., |speed| {
        (speed * height as f64 * 0.85).clamp(5., 14.) as f32
    })
}

pub(super) fn shortcut(
    scene: &Scene,
    frame: &Frame,
    grid: &Grid,
    walk: &Path,
    pace: Option<f64>,
) -> Option<Path> {
    if walk.len() < 14 || !scene.mask.data.contains(&8) {
        return None;
    }
    let pairs = pads(scene, frame, grid);
    if pairs.is_empty() {
        return None;
    }
    let mut field = grid.clone();
    for y in 0..grid.h {
        for x in 0..grid.w {
            let i = grid.index([x, y]);
            if field.costs[i] > 1. && field.costs[i] <= 5. {
                let mx = (2 * x + 1) * scene.mask.w / (2 * grid.w);
                let my = (2 * y + 1) * scene.mask.h / (2 * grid.h);
                if scene.mask.at(mx, my) == 8 && grid.gas_distance([x, y]) > gas::MARGIN {
                    field.costs[i] = 1.;
                }
            }
        }
    }
    // Compare against walking without accidentally entering a pad.
    let mut best = cost(walk, grid);
    let mut choice = None;
    for [a, b] in pairs {
        let mut route_grid = field.clone();
        for y in 0..grid.h {
            for x in 0..grid.w {
                let i = grid.index([x, y]);
                if grid.costs[i] > 5.
                    || (field.costs[i] < grid.costs[i]
                        && ![a, b]
                            .iter()
                            .any(|p| p[0].abs_diff(x) <= 2 && p[1].abs_diff(y) <= 2))
                {
                    route_grid.costs[i] = 0.;
                }
            }
        }
        let mut planner = Planner::new(route_grid.into());

        for (entry, exit) in [(a, b), (b, a)] {
            let approach = planner.find(walk[0], Route::Nearest(vec![entry]));
            let onward = planner.find(exit, Route::Nearest(vec![*walk.last()?]));
            if approach.last() != Some(&entry)
                || onward.last() != walk.last()
                || approach
                    .iter()
                    .chain(onward.iter())
                    .any(|&p| grid.gas_distance(p) <= gas::MARGIN || grid.cost(p) > 5.)
            {
                continue;
            }
            // Estimated activation time and a margin for uncertain timing, in cells.
            let wait = activation_cost(grid.h, pace);
            let total = cost(&approach, &planner.grid) + wait + cost(&onward, &planner.grid);
            if total < best {
                best = total;
                choice = Some(approach);
            }
        }
    }
    choice
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};

    #[test]
    fn floor_costs_change_route_timing() {
        assert!(activation_cost(40, Some(0.14)) < activation_cost(40, Some(0.35)));
        assert_eq!(activation_cost(40, None), 8.);
        let grid = Grid {
            w: 3,
            h: 2,
            costs: vec![1., 0.8, 0.8, 1., 2., 2.],
            clearance: vec![],
            fastest: 0.8,
        };
        assert!(cost(&[[0, 0], [1, 0], [2, 0]], &grid) < cost(&[[0, 1], [1, 1], [2, 1]], &grid));
    }
    #[test]
    fn only_shortcut_through_a_matching_pair() {
        let mut data = vec![0; 1600];
        for y in 19..22 {
            for x in [6, 7, 8, 30, 31, 32] {
                data[y * 40 + x] = 8;
            }
        }
        let mask = Terrain {
            w: 40,
            h: 40,
            data: data.into(),
        };
        let actor = Detection {
            point: [0.1, 0.5],
            label: "player",
            bounds: [0.; 4],
            score: 1.,
        };
        let scene = Scene {
            mask: &mask,
            player: &actor,
            objects: &[],
            ratio: 1.,
        };
        let grid = super::super::Reduction::default().grid(&mask, 1., false);
        let walk: Path = (4..36).map(|x| [x, 20]).collect();
        let mut pixels = [220, 40, 20].repeat(1600);
        let blue = Frame::bgr(40, 40, pixels.clone()).unwrap();
        let route = shortcut(&scene, &blue, &grid, &walk, None).unwrap();
        assert_eq!(route.last(), Some(&[7, 20]));
        for row in pixels.as_chunks_mut::<120>().0 {
            row[90..99].copy_from_slice(&[0, 240, 40].repeat(3));
        }
        let mut two = mask.clone();
        let data = std::sync::Arc::make_mut(&mut two.data);
        for y in 8..11 {
            for x in [6, 7, 8, 30, 31, 32] {
                data[y * 40 + x] = 8;
            }
        }
        let mut colors = [220, 40, 20].repeat(1600);
        for i in 8 * 40..11 * 40 {
            colors[3 * i..3 * i + 3].copy_from_slice(&[0, 240, 40]);
        }
        let dual = Frame::bgr(40, 40, colors).unwrap();
        let dual_scene = Scene {
            mask: &two,
            ..scene
        };
        assert_eq!(pads(&dual_scene, &dual, &grid).len(), 2);
        let mixed = Frame::bgr(40, 40, pixels).unwrap();
        assert!(shortcut(&scene, &mixed, &grid, &walk, None).is_none());
    }
}
