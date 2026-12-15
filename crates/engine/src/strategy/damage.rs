use super::{Cell, Grid, Path, Planner, Point, Route, Scene, gas, step, unit};

#[derive(Default)]
pub(super) struct Escape {
    health: Option<(f64, f64)>,
    until: f64,
    heading: Option<Point>,
}

// A tiny neighborhood at the player's feet avoids reacting to a single
// isolated pixel. Sample the actual mask, not the combined gas/terrain cost.
pub(super) fn marked(scene: &Scene, [x, y]: Point) -> bool {
    let mask = scene.mask;
    let col = (x * mask.w as f64) as usize;
    let row = (y * mask.h as f64) as usize;
    let d = (mask.h / 100).max(1);
    let mut hits = 0;
    for j in [row.saturating_sub(d), row, row.saturating_add(d)] {
        for i in [col.saturating_sub(d), col, col.saturating_add(d)] {
            if i < mask.w && j < mask.h && mask.at(i, j) == 12 {
                hits += 1;
            }
        }
    }
    hits >= 5
}

fn clear(grid: &Grid, [x, y]: Cell) -> bool {
    if x == 0 || y == 0 || x + 1 >= grid.w || y + 1 >= grid.h {
        return false;
    }
    grid.gas_distance([x, y]) > gas::MARGIN
        && (y - 1..=y + 1).all(|j| (x - 1..=x + 1).all(|i| grid.safe_ground([i, j])))
}

// Search a short detour when the planned first steps touch marked ground.
// Keep the original grid and route cache intact when the hazard moves.
pub(super) fn detour(scene: &Scene, grid: &Grid, path: &Path) -> Option<Path> {
    let &origin = path.first()?;
    let mut field = grid.clone();
    for y in 0..field.h {
        for x in 0..field.w {
            let p = [x, y];
            if p != origin && field.cost(p) > 1. && marked(scene, field.center(p)) {
                let i = field.index(p);
                field.costs[i] = 0.;
            }
        }
    }
    let end = path
        .iter()
        .rev()
        .copied()
        .find(|&p| p != origin && field.safe_ground(p))?;
    let mut planner = Planner::new(field.into());
    let route = planner.find(origin, Route::Nearest(vec![end]));
    (route.last() == Some(&end)
        && route
            .iter()
            .skip(1)
            .all(|&p| grid.gas_distance(p) > gas::MARGIN && !marked(scene, grid.center(p))))
    .then_some(route)
}

impl Escape {
    pub fn route(
        &mut self,
        scene: &Scene,
        planner: &mut Planner,
        hp: Option<f64>,
        now: f64,
        enemy: Option<Point>,
    ) -> Option<Path> {
        let mut hit = false;
        if let Some(value) = hp {
            if let Some((previous, at)) = self.health {
                hit = (0.01..=0.65).contains(&(now - at)) && previous - value >= 0.06;
            }
            self.health = Some((value, now));
        }
        if now >= self.until || self.until - now > 1. {
            self.heading = None;
            self.until = now;
        }
        let danger = marked(scene, scene.player.point)
            || (hit && planner.grid.cost(planner.grid.cell(scene.player.point)) >= 8.);
        if danger {
            self.until = now + 0.45;
        } else if hit && enemy.is_none() {
            // A hidden attacker or lingering effect can both cause this.
            self.until = now + 0.95;
        } else if now >= self.until || enemy.is_some() {
            return None;
        }

        let grid = &planner.grid;
        let origin = grid.cell(scene.player.point);
        let [x, y] = origin;
        let mut goals = Vec::new();
        let mut alternatives = Vec::new();
        for j in y.saturating_sub(12)..=(y + 12).min(grid.h - 1) {
            for i in x.saturating_sub(12)..=(x + 12).min(grid.w - 1) {
                let p = [i, j];
                let dx = i as f64 - x as f64;
                let dy = j as f64 - y as f64;
                let dist = dx.hypot(dy);
                if dist < 3. || !clear(grid, p) {
                    continue;
                }
                let toward_enemy = enemy.is_some_and(|point| {
                    let [ex, ey] = scene.offset(point);
                    ex * dx + ey * dy > 0.
                });
                let reverse = self
                    .heading
                    .is_some_and(|[a, b]| dx * a + dy * b < 0.5 * dist);
                if toward_enemy || reverse {
                    alternatives.push(p);
                } else {
                    goals.push(p);
                }
            }
        }
        let mut path = planner.find(origin, Route::Nearest(goals));
        if path.is_empty() {
            path = planner.find(origin, Route::Nearest(alternatives));
        }
        self.heading = unit(step(&path)?);
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};
    #[test]
    fn bypass_damage_or_wait_if_sealed() {
        let player = Detection {
            label: "player",
            score: 1.,
            point: [0.2625, 0.5125],
            bounds: [0.; 4],
        };
        for sealed in [false, true] {
            let mut data = vec![0; 1600];
            for row in data.chunks_mut(40) {
                row[12..15].fill(if sealed { 12 } else { 0 });
            }
            for row in data.chunks_mut(40).skip(19).take(3) {
                row[12..15].fill(12);
            }
            let mask = Terrain {
                w: 40,
                h: 40,
                data: data.into(),
            };
            let scene = Scene {
                objects: &[],
                mask: &mask,
                player: &player,
                ratio: 1.,
            };
            let grid = super::super::Reduction::default().grid(&mask, 1., false);
            let path: Path = (10..20).map(|x| [x, 20]).collect();
            let route = detour(&scene, &grid, &path);
            assert_eq!(route.is_none(), sealed);
            if let Some(route) = route {
                assert_eq!(route.last(), path.last());
                assert!(route.iter().all(|&p| !marked(&scene, grid.center(p))));
            }
        }
    }
}
