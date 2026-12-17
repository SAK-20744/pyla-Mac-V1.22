// Track only the last observed cover. Hidden opponents are never detections.
use super::{Point, Scene, Terrain, norm, perception::Track};

#[derive(Default)]
pub(super) struct Memory(Vec<Sighting>);

struct Sighting {
    point: Point,
    expires: f64,
    cover_seen: f64,
}

fn covered(mask: &Terrain, ratio: f64, [x, y]: Point) -> bool {
    let x = x / ratio;
    (0.0..1.0).contains(&x)
        && (0.0..1.0).contains(&y)
        && mask.at((x * mask.w as f64) as usize, (y * mask.h as f64) as usize) == 2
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
            visible.iter().any(|t| {
                !previous.iter().any(|old| old.id == t.id)
                    && norm([t.pos[0] - x, t.pos[1] - y]) < 0.085
            })
        };
        let in_cover = |p| covered(scene.mask, scene.ratio, p);
        self.0.retain_mut(|s| {
            let p = &mut s.point;
            p[0] += pan[0];
            p[1] += pan[1];
            if in_cover(*p) {
                s.cover_seen = now;
            }
            now < s.expires && now - s.cover_seen <= 0.22 && !reappeared(*p)
        });
        for t in previous {
            if t.hits < 2 || visible.iter().any(|v| v.id == t.id) {
                continue;
            }
            let last = [t.pos[0] + pan[0], t.pos[1] + pan[1]];
            // Allow one short step across the edge where detection cuts out.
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
