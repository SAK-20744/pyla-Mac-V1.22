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
fn pads(scene: &Scene, frame: &Frame, grid: &Grid) -> Option<[Cell; 2]> {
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
            if i > 1 || x == 0 || x + 1 == grid.w || y == 0 || y + 1 == grid.h {
                return None;
            }
            clusters[i].1.push([x, y]);
            if let Some(k) = color(frame, grid, [x, y]) {
                clusters[i].2[k] += 1;
            }
        }
    }
    let [a, b] = clusters.as_slice() else {
        return None;
    };
    let same = (0..2).any(|k| {
        [a, b]
            .iter()
            .all(|c| c.2[k] >= 2 && c.2[k] > c.2[1 - k] * 2)
    });
    if !same {
        return None;
    }
    let pair = [a, b].map(|c| [0, 1].map(|k| c.1.iter().map(|p| p[k]).sum::<usize>() / c.1.len()));
    pair.iter()
        .all(|&p| grid.cost(p) > 0. && grid.gas_distance(p) > gas::MARGIN)
        .then_some(pair)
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

pub(super) fn shortcut(scene: &Scene, frame: &Frame, grid: &Grid, walk: &Path) -> Option<Path> {
    if walk.len() < 14 || !scene.mask.data.contains(&8) {
        return None;
    }
    let [a, b] = pads(scene, frame, grid)?;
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
    let mut planner = Planner::new(field.into());
    let mut best = cost(walk, grid);
    let mut choice = None;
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
        let total = cost(&approach, &planner.grid) + 8. + cost(&onward, &planner.grid);
        if total < best {
            best = total;
            choice = Some(approach);
        }
    }
    choice
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};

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
        let route = shortcut(&scene, &blue, &grid, &walk).unwrap();
        assert_eq!(route.last(), Some(&[7, 20]));
        for row in pixels.as_chunks_mut::<120>().0 {
            row[90..99].copy_from_slice(&[0, 240, 40].repeat(3));
        }
        let mixed = Frame::bgr(40, 40, pixels).unwrap();
        assert!(shortcut(&scene, &mixed, &grid, &walk).is_none());
    }
}
