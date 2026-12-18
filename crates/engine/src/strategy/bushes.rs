use super::{Grid, Point, Scene, Terrain, norm, perception::Track, steering};

#[derive(Default)]
pub(super) struct Memory(Vec<Sighting>);

struct Sighting {
    point: Point,
    expires: f64,
    cover_seen: f64,
}

fn covered(mask: &Terrain, [x, y]: Point) -> bool {
    (0.0..1.0).contains(&x)
        && (0.0..1.0).contains(&y)
        && mask.at((x * mask.w as f64) as usize, (y * mask.h as f64) as usize) == 2
}

pub(super) fn nearby_cover(scene: &Scene, grid: &Grid) -> Option<Point> {
    let player = scene.player.point;
    if covered(scene.mask, player) {
        return Some(player);
    }
    let [x, y] = grid.cell(player);
    let mut best = None;
    let mut nearest = 0.085;
    for row in y.saturating_sub(3)..=(y + 3).min(grid.h - 1) {
        for col in x.saturating_sub(3)..=(x + 3).min(grid.w - 1) {
            let cell = [col, row];
            let p = grid.center(cell);
            if cell == [x, y] || !covered(scene.mask, p) {
                continue;
            }
            let distance = scene.distance(p);
            if distance < nearest && steering::clear_path(grid, scene, p) {
                nearest = distance;
                best = Some(p);
            }
        }
    }
    best
}

impl Memory {
    pub fn active(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn update(
        &mut self,
        scene: &Scene,
        previous: &[Track],
        visible: &[Track],
        pan: Point,
        dt: f64,
        now: f64,
    ) {
        let reappeared = |[x, y]: Point| {
            visible
                .iter()
                .any(|t| t.hits == 1 && norm([t.pos[0] - x, t.pos[1] - y]) < 0.085)
        };
        let in_cover = |[x, y]: Point| covered(scene.mask, [x / scene.ratio, y]);
        self.0.retain_mut(|s| {
            let p = &mut s.point;
            p[0] += pan[0];
            p[1] += pan[1];
            if in_cover(*p) {
                s.cover_seen = now;
            }
            (0.0..scene.ratio).contains(&p[0])
                && (0.0..1.0).contains(&p[1])
                && now < s.expires
                && now - s.cover_seen <= 0.22
                && !reappeared(*p)
        });
        for t in previous {
            if t.hits < 2 || visible.iter().any(|v| v.id == t.id) {
                continue;
            }
            let last = [t.pos[0] + pan[0], t.pos[1] + pan[1]];
            let horizon = dt.min(0.075);
            let next = [
                last[0] + horizon * t.velocity[0],
                last[1] + horizon * t.velocity[1],
            ];
            let p = if in_cover(last) {
                last
            } else if in_cover(next)
                && scene.mask.clear(
                    [last[0] / scene.ratio, last[1]],
                    [next[0] / scene.ratio, next[1]],
                    true,
                )
            {
                next
            } else {
                continue;
            };
            if !reappeared(p) && self.0.len() < 12 {
                self.0.push(Sighting {
                    point: p,
                    expires: now + 1.5,
                    cover_seen: now,
                });
            }
        }
    }

    pub fn nearby(&self, scene: &Scene, now: f64) -> impl Iterator<Item = Point> {
        self.0.iter().filter_map(move |s| {
            let [x, y] = s.point;
            let p = [x / scene.ratio, y];
            let radius = 0.13 + 0.09 * (s.expires - now).clamp(0., 1.);
            (scene.distance(p) < radius && scene.mask.clear(scene.player.point, p, false))
                .then_some(p)
        })
    }
}
