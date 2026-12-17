use super::{Cell, Grid, Path, Planner, Point, Route, Scene, gas, step, unit};

#[derive(Default)]
pub(super) struct Escape {
    health: Option<(f64, f64)>,
    last_loss: Option<(f64, f64)>,
    next_probe: f64,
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

// The player sprite can hide the floor at the exact detection point. Look
// for patches on opposite sides of the body, without sampling through walls.
fn underfoot(scene: &Scene, hit: bool) -> bool {
    let center @ [x, y] = scene.player.point;
    if marked(scene, center) {
        return true;
    }
    let mut sides = 0_u8;
    for (i, [dx, dy]) in [
        [1., 0.],
        [0.707, 0.707],
        [0., 1.],
        [-0.707, 0.707],
        [-1., 0.],
        [-0.707, -0.707],
        [0., -1.],
        [0.707, -0.707],
    ]
    .into_iter()
    .enumerate()
    {
        for radius in [0.03, 0.055] {
            let p = [x + dx * radius / scene.ratio, y + dy * radius];
            if p.iter().all(|v| (0.0..1.0).contains(v))
                && marked(scene, p)
                && scene.mask.clear(center, p, true)
            {
                sides |= 1 << i;
                break;
            }
        }
    }
    let across = sides & (sides >> 4);
    (across != 0 && sides.count_ones() >= 4) || (hit && sides.count_ones() >= 2)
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
    // Count separate downward steps. A noisy bar that bounces back, a
    // duplicated frame and a single burst are not repeated floor damage.
    fn losses(&mut self, hp: Option<f64>, now: f64) -> (f64, bool) {
        let Some(value) = hp else { return (0., false) };
        let Some((previous, at)) = self.health.replace((value, now)) else {
            return (0., false);
        };
        let dt = now - at;
        if dt > 1.35 || value > previous {
            self.last_loss = None;
        }
        let loss = previous - value;
        if !(0.005..=1.35).contains(&dt) || loss < 0.005 {
            return (0., false);
        }
        let repeated = self.last_loss.is_some_and(|(amount, time)| {
            (0.20..=1.35).contains(&(now - time))
                && loss + amount >= 0.015
                && amount.max(loss) <= 0.12
        });
        if self.last_loss.is_none_or(|(_, time)| now - time >= 0.20) {
            self.last_loss = Some((loss, now));
        }
        (if dt <= 0.65 { loss } else { 0. }, repeated)
    }

    pub fn route(
        &mut self,
        scene: &Scene,
        planner: &mut Planner,
        hp: Option<f64>,
        now: f64,
        enemy: Option<Point>,
        stationary: bool,
    ) -> Option<Path> {
        if self.health.is_some_and(|(_, at)| now < at) || self.until - now > 1. {
            *self = Self::default();
        }
        let (loss, repeated) = self.losses(hp, now);
        if now >= self.until {
            self.heading = None;
        }
        let origin = planner.grid.cell(scene.player.point);
        let danger = underfoot(scene, loss > 0.) || (loss > 0. && planner.grid.cost(origin) >= 8.);
        if danger {
            self.until = self.until.max(now + 0.45);
        } else if now >= self.next_probe
            && (repeated || (loss >= 0.06 && (enemy.is_none() || stationary)))
        {
            // With only HP evidence, limit the escape. Poison can follow
            // a moving player and ordinary attacks can also reduce HP.
            self.until = now + 0.95;
            self.next_probe = now + 1.5;
        } else if now >= self.until {
            return None;
        }

        let grid = &planner.grid;
        let [x, y] = origin;
        let mut goals = Vec::new();
        let mut alternatives = Vec::new();
        let threat = enemy.map(|point| scene.offset(point));
        for j in y.saturating_sub(12)..=(y + 12).min(grid.h - 1) {
            for i in x.saturating_sub(12)..=(x + 12).min(grid.w - 1) {
                let p = [i, j];
                let dx = i as f64 - x as f64;
                let dy = j as f64 - y as f64;
                let dist = dx.hypot(dy);
                if dist < 3. || !clear(grid, p) {
                    continue;
                }
                // Strafing in place can keep us inside an enemy-centered aura.
                let too_close =
                    threat.is_some_and(|[ex, ey]| ex * dx + ey * dy > -0.35 * ex.hypot(ey) * dist);
                let turns = self
                    .heading
                    .is_some_and(|[a, b]| dx * a + dy * b < 0.9 * dist);
                if too_close || turns {
                    alternatives.push(p);
                } else {
                    goals.push(p);
                }
            }
        }
        // Only the first step reaches the joystick before the next replan.
        // A good exit on the far side of an aura can still start with a
        // sideways step inside the unmarked patch beneath the sprite.
        let original = planner.grid.clone();
        let mut biased;
        let planner = if let Some([hx, hy]) = self
            .heading
            .or_else(|| threat.and_then(unit).map(|[a, b]| [-a, -b]))
        {
            let mut field = (*original).clone();
            for j in y.saturating_sub(1)..=(y + 1).min(field.h - 1) {
                for i in x.saturating_sub(1)..=(x + 1).min(field.w - 1) {
                    let p = [i, j];
                    if field.cost(p) > 0.
                        && let Some([a, b]) = unit([i as f64 - x as f64, j as f64 - y as f64])
                    {
                        let index = field.index(p);
                        field.costs[index] += 6. * (1. - hx * a - hy * b).max(0.) as f32;
                    }
                }
            }
            biased = Planner::new(field.into());
            &mut biased
        } else {
            planner
        };
        let mut path = planner.find(origin, Route::Nearest(goals));
        if path.is_empty() {
            path = planner.find(origin, Route::Nearest(alternatives));
        }
        if path.is_empty() {
            // A corridor may never have 3x3 clearance. The grid already
            // pads walls by one cell. Also allow exits beyond the local box.
            let grid = &original;
            let mut exits = Vec::new();
            for j in 0..grid.h {
                for i in 0..grid.w {
                    let p = [i, j];
                    if p != origin && grid.safe_ground(p) && grid.gas_distance(p) > gas::MARGIN {
                        exits.push(p);
                    }
                }
            }
            path = planner.find(origin, Route::Nearest(exits));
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
