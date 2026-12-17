use super::grid::{Cell, Grid};
use crate::vision::{GAS, Terrain};

pub(super) const MARGIN: u8 = 4;
pub(super) const SAFE: u8 = MARGIN + 2;

fn sample(cell: usize, n: usize, extent: usize) -> [usize; 3] {
    [1, 3, 5].map(|i| (cell * 6 + i) * extent / (n * 6))
}

pub(super) fn clearance(mask: &Terrain, w: usize, h: usize) -> Vec<u8> {
    if !mask.data.contains(&GAS) {
        return Vec::new();
    }
    let columns: Vec<_> = (0..w).map(|x| sample(x, w, mask.w)).collect();
    let mut field = vec![SAFE; w * h];
    for y in 0..h {
        let rows = sample(y, h, mask.h).map(|j| mask.row(j));
        for (x, &[a, b, c]) in columns.iter().enumerate() {
            let count = rows
                .iter()
                .map(|row| (row[a] == GAS) as u8 + (row[b] == GAS) as u8 + (row[c] == GAS) as u8)
                .sum::<u8>();
            if count >= 3 {
                field[y * w + x] = 0;
            }
        }
    }
    let mut connected = false;
    for i in 0..field.len() {
        if field[i] != 0 {
            continue;
        }
        let x = i % w;
        if x > 0 && field[i - 1] == 0
            || x + 1 < w && field[i + 1] == 0
            || i >= w && field[i - w] == 0
            || i + w < field.len() && field[i + w] == 0
        {
            connected = true;
        } else {
            field[i] = SAFE;
        }
    }
    if !connected || !field.contains(&SAFE) {
        return Vec::new();
    }
    for i in 0..field.len() {
        if i >= w {
            field[i] = field[i].min(field[i - w] + 1);
        }
        if i % w > 0 {
            field[i] = field[i].min(field[i - 1] + 1);
        }
    }
    for i in (0..field.len()).rev() {
        if i + w < field.len() {
            field[i] = field[i].min(field[i + w] + 1);
        }
        if i % w + 1 < w {
            field[i] = field[i].min(field[i + 1] + 1);
        }
    }
    field
}

impl Grid {
    pub fn gas_distance(&self, cell: Cell) -> u8 {
        self.clearance
            .get(self.index(cell))
            .copied()
            .unwrap_or(SAFE)
    }
}

#[derive(Default)]
pub(super) struct EdgePickup {
    started: Option<f64>,
    spent: bool,
}

impl EdgePickup {
    pub fn interrupt(&mut self) {
        self.spent |= self.started.is_some();
    }

    pub fn target(
        &mut self,
        scene: &super::Scene,
        grid: &Grid,
        now: f64,
        pace: Option<f64>,
    ) -> Option<super::Point> {
        let from = scene.player.point;
        if self.spent
            || self
                .started
                .is_some_and(|t| !(0.0..0.5).contains(&(now - t)))
        {
            self.spent = true;
            return None;
        }
        // Start from outside the poison. The short approach is also the
        // return corridor; after collecting, ordinary gas escape takes over.
        if self.started.is_none() && grid.gas_distance(grid.cell(from)) == 0 {
            return None;
        }
        let reach = pace.unwrap_or(0.20).clamp(0.12, 0.32) * 0.25;
        let cube = scene
            .objects
            .iter()
            .filter(|o| o.label == "power_cube")
            .map(|o| o.point)
            .filter(|&p| {
                scene.distance(p) <= reach
                    && grid.gas_distance(grid.cell(p)) <= MARGIN
                    && scene.mask.clear(from, p, true)
                    && (0..=5).all(|i| {
                        let q =
                            std::array::from_fn(|k| from[k] + (p[k] - from[k]) * f64::from(i) / 5.);
                        grid.cost(grid.cell(q)) > 0. && !super::damage::marked(scene, q)
                    })
            })
            .min_by(|&a, &b| scene.distance(a).total_cmp(&scene.distance(b)));
        if cube.is_some() {
            self.started.get_or_insert(now);
        } else {
            self.interrupt();
        }
        cube
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::Frame,
        settings::Settings,
        strategy::{Decision, Mode, Planner, Reduction, Route, Strategy, Tick},
        vision::Detection,
    };
    use std::sync::Arc;

    fn terrain(tile: impl Fn(usize, usize) -> u8) -> Terrain {
        let data = (0..3200).map(|i| tile(i % 80, i / 80)).collect();
        Terrain {
            w: 80,
            h: 40,
            data: Arc::new(data),
        }
    }

    fn decide(map: &Terrain, pos: Cell, ball: bool, showdown: bool) -> Decision {
        let mode = if ball {
            Mode::Ball
        } else if showdown {
            Mode::Showdown
        } else {
            Mode::Auto
        };
        plan(&mut Strategy::default(), map, pos, mode, 1.)
    }

    fn plan(strategy: &mut Strategy, map: &Terrain, pos: Cell, mode: Mode, at: f64) -> Decision {
        let settings = Settings::default();
        let player = Detection {
            label: "player",
            point: [(pos[0] as f64 + 0.5) / 80., (pos[1] as f64 + 0.5) / 40.],
            bounds: [0.47, 0.4, 0.53, 0.58],
            score: 0.9,
        };
        let cube = Detection {
            label: "power_cube",
            point: [0.9, 0.5],
            ..player
        };
        strategy
            .decide(&Tick {
                frame: &Frame::bgr(640, 320, vec![0; 640 * 320 * 3]).unwrap(),
                objects: &[player, cube],
                terrain: Some(map),
                settings: &settings,
                entry: &settings.queue[0],
                now: at,
                captured_at: at,
                mode,
            })
            .unwrap()
    }

    #[test]
    fn adjacent_storm_cube_has_one_bounded_pickup_attempt() {
        let map = terrain(|x, _| if x >= 72 { GAS } else { 0 });
        let mut strategy = Strategy::default();
        let first = plan(&mut strategy, &map, [71, 20], Mode::Showdown, 1.);
        assert_eq!(first.reason, "Collecting storm-edge cube");
        assert!(first.direction.unwrap()[0] > 0.);
        let timeout = plan(&mut strategy, &map, [71, 20], Mode::Showdown, 1.51);
        assert_eq!(timeout.reason, "Avoiding Showdown gas");
        assert_eq!(
            plan(&mut strategy, &map, [71, 20], Mode::Showdown, 1.6).reason,
            timeout.reason
        );
        assert_eq!(decide(&map, [73, 20], false, true).reason, timeout.reason);
    }

    #[test]
    fn gas_interrupts_a_stable_heading_on_the_first_frame() {
        let mut strategy = Strategy::default();
        let clear = terrain(|_, _| 0);
        let edge = terrain(|x, _| if x >= 43 { GAS } else { 0 });
        let step = |strategy: &mut Strategy, map: &Terrain, at| {
            let frame = plan(strategy, map, [39, 20], Mode::TeamShowdown, at);
            strategy.movement(frame.direction, at);
            frame.direction.unwrap()[0]
        };
        assert!(step(&mut strategy, &clear, 1.) > 0.);
        assert!(step(&mut strategy, &edge, 1.016) < 0.);
        assert!(step(&mut strategy, &clear, 1.032) > 0.);
    }

    #[test]
    fn moves_inward_on_either_side_of_the_gas_boundary_even_with_a_cube_in_view() {
        let map = terrain(|x, _| if x >= 43 { GAS } else { 0 });
        for x in [39, 42, 43, 50] {
            for mode in [false, true] {
                let plan = decide(&map, [x, 20], false, mode);
                assert_eq!(plan.reason, "Avoiding Showdown gas");
                assert!(plan.direction.unwrap()[0] < 0.);
                assert!(plan.path.last().unwrap()[0] < 38. / 80.);
            }
        }
        let plan = decide(&map, [42, 20], true, false);
        assert_ne!(plan.reason, "Avoiding Showdown gas");
    }

    #[test]
    fn narrow_safe_strip_is_preferred_over_reentering_gas() {
        let map = terrain(|x, y| match (x, y) {
            (20..=25, _) | (30..=35, _) | (60, 10) => GAS,
            _ => 0,
        });
        let grid = Reduction::default().grid(&map, 2., true);
        assert_eq!(grid.gas_distance([60, 10]), SAFE);
        let mut planner = Planner::new(grid.clone());
        let path = planner.find([26, 20], Route::ClearGas);
        assert_eq!(path.last(), Some(&[27, 20]));
        assert!(path.iter().all(|&p| grid.gas_distance(p) != 0));
        assert!(
            planner
                .find([24, 20], Route::Nearest(vec![[60, 20]]))
                .is_empty()
        );
    }

    #[test]
    fn keeps_moving_when_there_is_no_more_clearance_to_gain() {
        let map = terrain(|x, _| if (26..30).contains(&x) { 0 } else { GAS });
        let grid = Reduction::default().grid(&map, 2., true);
        let mut planner = Planner::new(grid.clone());
        assert!(planner.find([27, 16], Route::ClearGas).is_empty());
        let path = planner.find([27, 16], Route::Nearest(vec![[28, 29]]));
        assert_eq!(path.last(), Some(&[28, 29]));
        assert!(path.iter().all(|&p| grid.gas_distance(p) >= 2));
        let decision = decide(&map, [27, 16], false, true);
        assert!(decision.direction.is_some());
        assert!(
            decision
                .path
                .iter()
                .all(|&p| grid.gas_distance(grid.cell(p)) >= 2)
        );
        assert!(clearance(&terrain(|_, _| GAS), 80, 40).is_empty());
    }

    #[test]
    fn does_not_alternate_between_escaping_and_collecting_a_cube_at_the_edge() {
        let map = terrain(|x, _| if x >= 43 { GAS } else { 0 });
        let grid = Reduction::default().grid(&map, 2., true);
        let mut planner = Planner::new(grid.clone());
        let safe = [37, 20];
        let near = [40, 20];
        let path = planner.find(safe, Route::Nearest(vec![near, [25, 20]]));
        assert_eq!(path.last(), Some(&[25, 20]));
        let plan = decide(&map, safe, false, true);
        assert!(
            plan.path
                .iter()
                .all(|&p| grid.gas_distance(grid.cell(p)) > MARGIN)
        );
    }

    #[test]
    fn path_detours_around_the_gas_and_does_not_pass_through_a_wall() {
        let map = terrain(|x, y| {
            if (32..40).contains(&x) && y >= 10 {
                GAS
            } else {
                0
            }
        });
        let grid = Reduction::default().grid(&map, 2., true);
        let mut planner = Planner::new(grid.clone());
        let target = [51, 25];
        let path = planner.find([12, 25], Route::Nearest(vec![target]));
        assert_eq!(path.last(), Some(&target));
        assert!(path.iter().all(|&p| grid.gas_distance(p) > 0));
        assert!(
            planner
                .find([12, 25], Route::Nearest(vec![[34, 25]]))
                .is_empty()
        );

        let wall = terrain(|x, y| {
            if x >= 43 {
                GAS
            } else if x == 38 && y >= 12 {
                1
            } else {
                0
            }
        });
        let plan = decide(&wall, [41, 18], false, true);
        assert!(plan.direction.unwrap()[1] < 0.);
        for [x, y] in plan.path {
            assert_ne!(wall.at((x * 80.) as _, (y * 40.) as _), 1);
            assert!(x < 43. / 80.);
        }
    }

    #[test]
    fn a_single_noisy_cell_is_ignored_and_a_mode_change_resets_the_cached_grid() {
        let map = terrain(|x, y| if [x, y] == [50, 25] { GAS } else { 0 });
        assert!(clearance(&map, 80, 40).is_empty());
        let map = terrain(|_, y| if y < 13 { GAS } else { 0 });
        let mut cache = Reduction::default();
        assert_eq!(cache.grid(&map, 2., true).gas_distance([20, 12]), 0);
        assert_eq!(cache.grid(&map, 2., false).gas_distance([20, 12]), SAFE);
    }
}
