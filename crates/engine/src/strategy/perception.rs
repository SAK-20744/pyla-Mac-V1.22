// All positions use screen heights, with x scaled by the aspect ratio.
use super::{Grid, Point, Scene, Tick, norm, steering, unit};
use crate::frame::Frame;

#[derive(Default)]
pub(super) struct Perception {
    last: Option<(Frame, f64)>,
    pub camera: Point,
    pub frame_pan: Point,
    pub enemies: Vec<Track>,
    pub allies: Vec<Track>,
    pub bushes: super::bushes::Memory,
    pub shots: Vec<Track>,
    next: u64,
    pub health: Option<f64>,
    previous_player: Option<Point>,
    pub pace: Option<f64>,
    pub ammo: Option<u8>,
}
#[derive(Clone, Copy)]
pub(super) struct Track {
    pub id: u64,
    pub pos: Point,
    pub velocity: Point,
    pub hits: u32,
}
fn delta(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

// Robust translation search on a sparse central lattice. Reject low texture,
// repeated patterns and abrupt cuts instead of inventing camera movement.
fn shift(old: &Frame, new: &Frame) -> Point {
    let (w, h) = (old.w, old.h);
    if w < 96 || h < 80 {
        return [0.; 2];
    }
    let loss = |dx: isize, dy: isize| {
        let mut sum = 0usize;
        for j in 0..12 {
            let y = h / 6 + j * h / 18;
            let a = old.row(y);
            let b = new.row(y.wrapping_add_signed(dy));
            for i in 0..20 {
                let x = w / 6 + i * w / 30;
                sum += a[x * 3 + 1]
                    .abs_diff(b[x.wrapping_add_signed(dx) * 3 + 1])
                    .min(48) as usize;
            }
        }
        sum
    };
    let base = loss(0, 0);
    if base < 240 {
        return [0.; 2];
    }
    let mut best = (base, 0, 0);
    let mut step = (h.min(w) / 100).clamp(1, 24) as isize;
    let mut radius = 4;
    loop {
        let (_, x, y) = best;
        for j in -radius..=radius {
            for i in -radius..=radius {
                let (dx, dy) = (x + i * step, y + j * step);
                let cost = loss(dx, dy);
                if cost < best.0 {
                    best = (cost, dx, dy)
                }
            }
        }
        if step == 1 {
            break;
        }
        step = (step + 1) / 2;
        radius = 1;
    }
    if best.0 * 5 > base * 4 || best.0 > 3600 {
        return [0.; 2];
    }
    [best.1 as f64 / h as f64, best.2 as f64 / h as f64]
}

fn associate(
    previous: &[Track],
    points: impl Iterator<Item = Point>,
    next: &mut u64,
    pan: Point,
    dt: f64,
    fast: bool,
) -> Vec<Track> {
    let mut tracks = Vec::<Track>::new();
    for pos in points.take(32) {
        let candidate = previous
            .iter()
            .filter(|t| !tracks.iter().any(|n| n.id == t.id))
            .filter_map(|t| {
                let movement = delta(delta(pos, t.pos), pan);
                let speed = if fast { 1.9 } else { 0.55 };
                if dt <= 0. || norm(movement) > speed * dt + 0.005 {
                    return None;
                }
                let residual = norm(delta(movement, t.velocity.map(|v| v * dt)));
                if fast && t.hits >= 2 && residual > 0.018 + dt * 0.25 {
                    return None;
                }
                Some((residual, t, movement))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        tracks.push(if let Some((_, t, d)) = candidate {
            let alpha = if t.hits < 2 { 1. } else { 0.55 };
            let velocity =
                std::array::from_fn(|i| t.velocity[i] * (1. - alpha) + alpha * d[i] / dt);
            Track {
                id: t.id,
                velocity,
                pos,
                hits: t.hits.saturating_add(1),
            }
        } else {
            *next = next.wrapping_add(1);
            Track {
                id: *next,
                pos,
                velocity: [0.; 2],
                hits: 1,
            }
        });
    }
    tracks
}

// A team-colored strip and a dark empty segment, bounded by dark edges.
// Require agreement on multiple rows to avoid reading a name or a bush.
pub(super) fn health(f: &Frame, p: Point) -> Option<f64> {
    badge(f, p, "player").map(|b| b.0)
}

pub(super) fn player_readings(f: &Frame, player: Point) -> (Option<f64>, Option<u8>) {
    badge(f, player, "player").map_or((None, None), |(hp, ammo)| (Some(hp), ammo))
}

pub(super) fn badge(f: &Frame, [px, py]: Point, label: &str) -> Option<(f64, Option<u8>)> {
    let h = f.h as f64;
    let x = (px * h) as usize;
    let y = (py * h) as usize;
    let span = (0.09 * h) as usize;
    if span < 12 || x < span || x.saturating_add(span) >= f.w {
        return None;
    }
    // Resampling blends the borders with neighboring pixels.
    let edge = (f.h / 350).max(1);
    let mut prev = None;
    let mut candidate: Option<(f64, Option<u8>)> = None;
    let mut last_row: Option<usize> = None;
    for row in y.saturating_sub((0.22 * h) as usize)..y.saturating_sub((0.06 * h) as usize).min(f.h)
    {
        let line = f.row(row);
        let filled = |i: usize| {
            let [b, g, r] = [line[3 * i], line[3 * i + 1], line[3 * i + 2]];
            match label {
                "enemy" => r > 160 && g < 105 && b < 130,
                "teammate" => b > 165 && g > 130 && r < 95,
                _ => g > 145 && b < g / 2 && r < g.saturating_sub(35),
            }
        };
        let dark = |i: usize| line[3 * i..3 * i + 3].iter().all(|&v| v < 115);
        let mut read = None;
        for start in x - span + 1..x - span / 4 {
            if !filled(start) || filled(start - 1) || !(start.saturating_sub(edge)..start).any(dark)
            {
                continue;
            }
            let width = 2 * (x - start);
            let end = start + width;
            if width > span * 3 / 2 || !(end..(end + 3 * edge).min(f.w)).any(dark) {
                continue;
            }
            let n = (start..end).take_while(|&i| filled(i)).count();
            if n >= 3 && (start + n + edge..end - edge).all(dark) {
                read = Some((n as f64 / width as f64, start, width));
                break;
            }
        }
        if let (Some((a, start)), Some((b, left, width))) = (prev, read)
            && usize::abs_diff(start, left) <= edge
            && f64::abs(a - b) < 0.05
        {
            // Separate bars in the same search window cannot safely be
            // assigned to a single actor. Ignore the ambiguous observation.
            if last_row.is_some_and(|r| row > r + edge + 1) {
                return None;
            }
            last_row = Some(row);
            let ammo = if label == "player" {
                (width / 10..=width / 4)
                    .filter_map(|dy| slots(f, row + dy, left, width))
                    .max()
            } else if label == "teammate" {
                // An empty strip is indistinguishable from the background.
                // Require positive slot evidence on adjacent rows.
                (width / 10..width / 4).find_map(|dy| {
                    let n = slots(f, row + dy, left, width)?;
                    (n > 0 && slots(f, row + dy + 1, left, width) == Some(n)).then_some(n)
                })
            } else {
                None
            };
            if let Some((hp, ready)) = candidate {
                if f64::abs(hp - b) > 0.08 {
                    return None;
                }
                candidate = Some((hp, ready.or(ammo)));
            } else {
                candidate = Some((b, ammo));
            }
        }
        prev = read.map(|v| (v.0, v.1));
    }
    candidate
}

// Orange ready slots and dark blue unused slots under the local HP strip.
// Unrecognized colors, damage flashes and partial occlusions are unknown.
fn slots(f: &Frame, y: usize, left: usize, width: usize) -> Option<u8> {
    if y >= f.h {
        return None;
    }
    let line = f.row(y);
    let mut ready = 0;
    for i in 0..3 {
        let k = 3 * (left + width * (2 * i + 1) / 6);
        let [b, g, r] = [line[k], line[k + 1], line[k + 2]];
        if r > 180 && (65..185).contains(&g) && b < 85 && ready == i {
            ready += 1;
        } else if !(b > 38 && b > g && g >= r && r < 135) {
            return None;
        }
    }
    Some(ready as u8)
}

// Experimental compact red highlights only. Tracking rejects stationary HUD,
// large patches and single-frame flashes. No claim of team classification
// for alternate palettes, lobbed attacks or hidden shots.
fn highlights(f: &Frame, [px, py]: Point) -> Vec<Point> {
    let h = f.h as f64;
    let step = (f.h / 200).max(1);
    let mut points = Vec::new();
    let x0 = ((px - 0.56) * h) as usize;
    let x1 = (((px + 0.56) * h) as usize).min(f.w);
    for y in (((py - 0.5) * h) as usize..(((py + 0.5) * h) as usize).min(f.h)).step_by(step) {
        let row = f.row(y);
        let red = |x: usize| row[x * 3 + 2] > 218 && row[x * 3 + 1] < 105 && row[x * 3] < 160;
        let mut x = x0;
        while x < x1 {
            if !red(x) {
                x += step;
                continue;
            }
            let start = x;
            while x < x1 && red(x) {
                x += step
            }
            if !(2 * step..=8 * step).contains(&(x - start)) {
                continue;
            }
            let p = [(x + start) as f64 / (2. * h), y as f64 / h];
            if points.iter().all(|&q| norm(delta(p, q)) > 0.027) {
                points.push(p);
                if points.len() == 32 {
                    return points;
                }
            }
        }
    }
    points
}

impl Perception {
    pub fn reset(&mut self) {
        *self = Self {
            next: self.next,
            ..Default::default()
        };
    }

    pub fn update(&mut self, tick: &Tick, scene: &Scene, ball_carrier: bool) {
        let f = tick.frame;
        let stamp = tick.captured_at;
        let mut dt = 0.;
        let mut pan = [0.; 2];
        if let Some((old, t)) = &self.last
            && old.w == f.w
            && old.h == f.h
            && (0.005..=0.25).contains(&(stamp - t))
        {
            dt = stamp - t;
            if tick.settings.camera_tracking {
                pan = shift(old, f);
            }
        } else {
            // Keep IDs unique across discontinuities in a running script.
            self.reset()
        }
        self.frame_pan = pan;
        self.last = Some((f.clone(), stamp));
        for (v, d) in self.camera.iter_mut().zip(pan) {
            *v += d
        }
        let player = [scene.player.point[0] * scene.ratio, scene.player.point[1]];
        if let Some(last) = self.previous_player.replace(player)
            && dt > 0.
        {
            let measured = norm(delta(delta(player, last), pan)) / dt;
            // Normalize out the tile we are currently standing on.
            let terrain = scene.mask.at(
                ((scene.player.point[0] * scene.mask.w as f64) as usize).min(scene.mask.w - 1),
                ((scene.player.point[1] * scene.mask.h as f64) as usize).min(scene.mask.h - 1),
            );
            let base = match terrain {
                10 => measured * 0.8,
                11 => measured * 2.,
                _ => measured,
            };
            if (0.12..=0.38).contains(&base) {
                self.pace = Some(self.pace.map_or(base, |old| old * 0.8 + base * 0.2));
            }
        }
        let enemies = associate(
            &self.enemies,
            scene
                .objects
                .iter()
                .filter(|o| o.label == "enemy")
                .map(|o| [o.point[0] * scene.ratio, o.point[1]]),
            &mut self.next,
            pan,
            dt,
            false,
        );
        self.bushes
            .update(scene, &self.enemies, &enemies, pan, dt, stamp);
        self.enemies = enemies;
        if ball_carrier
            || tick.settings.read_badges
                && ["Byron", "Wendy", "Poco", "Berry"]
                    .iter()
                    .any(|n| tick.entry.brawler.trim().eq_ignore_ascii_case(n))
        {
            self.allies = associate(
                &self.allies,
                scene
                    .objects
                    .iter()
                    .filter(|o| o.label == "teammate")
                    .map(|o| [o.point[0] * scene.ratio, o.point[1]]),
                &mut self.next,
                pan,
                dt,
                false,
            );
        } else {
            self.allies.clear();
        }
        (self.health, self.ammo) = if tick.settings.read_badges {
            player_readings(f, player)
        } else {
            (None, None)
        };
        if tick.settings.projectile_dodge {
            self.shots = associate(
                &self.shots,
                highlights(f, player).into_iter(),
                &mut self.next,
                pan,
                dt,
                true,
            );
        } else {
            self.shots.clear()
        }
    }
    pub fn dodge(&self, scene: &Scene, grid: &Grid, planned: Option<Point>) -> Option<Point> {
        let p = scene.player.point;
        let here = [p[0] * scene.ratio, p[1]];
        let mut nearest = None;
        let mut soonest = 0.5;
        for shot in self.shots.iter().filter(|s| s.confirmed()) {
            let offset = delta(shot.pos, here);
            let v = shot.velocity;
            let t = -(offset[0] * v[0] + offset[1] * v[1]) / norm(v).powi(2);
            if t <= 0. || t >= soonest || norm(delta(offset, v.map(|s| -s * t))) > 0.045 {
                continue;
            }
            if !scene
                .mask
                .clear(p, [shot.pos[0] / scene.ratio, shot.pos[1]], false)
            {
                continue;
            }
            nearest = Some(v);
            soonest = t;
        }
        let [vx, vy] = unit(nearest?)?;
        let mut best = None;
        let mut score = f64::NEG_INFINITY;
        // Keep a perpendicular dodge when possible. Near a corner, also
        // evaluate the two diagonals away from the incoming projectile.
        let k = std::f64::consts::FRAC_1_SQRT_2;
        for dir in [
            [-vy, vx],
            [vy, -vx],
            [(vx - vy) * k, (vy + vx) * k],
            [(vx + vy) * k, (vy - vx) * k],
        ] {
            let to = [p[0] + dir[0] * 0.085 / scene.ratio, p[1] + dir[1] * 0.085];
            if !to.iter().all(|v| (0.0..1.).contains(v))
                || !steering::open(grid, p, to)
                || !scene.mask.clear(p, to, true)
            {
                continue;
            }
            let mut next = planned.map_or(0., |d| d[0] * dir[0] + d[1] * dir[1]);
            next -= (dir[0] * vx + dir[1] * vy).abs() * 2.;
            for other in self.shots.iter().filter(|s| s.confirmed()) {
                let point = [other.pos[0] / scene.ratio, other.pos[1]];
                // Compare the complete paths, including crossings before
                // either body reaches its endpoint.
                let mover = super::motion::Body {
                    position: here,
                    velocity: dir.map(|v| v * 0.24),
                    radius: 0.,
                };
                let projectile = super::motion::Body {
                    position: other.pos,
                    velocity: other.velocity,
                    radius: 0.,
                };
                let miss = mover.minimum_clearance(projectile, 0.36);
                if miss < 0.09 && scene.mask.clear(point, to, false) {
                    next -= (0.09 - miss) * 35.;
                }
            }
            if next > score {
                score = next;
                best = Some(dir)
            }
        }
        best
    }
}
impl Track {
    pub fn confirmed(&self) -> bool {
        self.hits >= 3 && (0.24..=1.9).contains(&norm(self.velocity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dodge_diagonally_when_both_sides_are_blocked() {
        use crate::vision::{Detection, Terrain};
        let player = Detection {
            point: [0.5125, 0.5125],
            label: "player",
            bounds: [0.; 4],
            score: 1.,
        };
        let mask = Terrain {
            w: 40,
            h: 40,
            data: vec![0; 1600].into(),
        };
        let scene = Scene {
            objects: &[],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        let mut grid = Grid {
            w: 40,
            h: 40,
            fastest: 1.,
            costs: vec![1.; 1600],
            clearance: vec![],
        };
        for y in [17, 23] {
            grid.costs[y * 40 + 20] = 0.;
        }
        let senses = Perception {
            shots: vec![Track {
                id: 1,
                hits: 3,
                pos: [0.7125, 0.5125],
                velocity: [-0.8, 0.],
            }],
            ..Default::default()
        };
        let [dx, dy] = senses.dodge(&scene, &grid, None).unwrap();
        assert!(dx < -0.6 && dy.abs() > 0.6);
    }
    #[test]
    fn stacked_bars_are_unknown() {
        let mut data = vec![0; 640 * 360 * 3];
        for y in [120, 121, 140, 141] {
            for x in 300..311 {
                let i = 3 * (y * 640 + x);
                data[i..i + 3].copy_from_slice(&[230, 180, 0]);
            }
        }
        let frame = Frame::bgr(640, 360, data).unwrap();
        assert_eq!(badge(&frame, [320. / 360., 0.5], "teammate"), None);
    }
    #[test]
    fn absent_player_badge_does_not_imply_empty_ammo() {
        let blank = Frame::bgr(640, 360, vec![0; 640 * 360 * 3]).unwrap();
        assert_eq!(player_readings(&blank, [319. / 360., 0.5]), (None, None));
    }

    #[test]
    fn read_ammo_with_blended_edges_and_reject_damage_flash() {
        let mut data = vec![0; 640 * 360 * 3];
        for y in 120..124 {
            for x in 300..340 {
                data[3 * (y * 640 + x) + 1] = 220;
            }
        }
        let read = |first: [u8; 3]| {
            let mut pixels = data.clone();
            for y in 126..131 {
                for x in 300..340 {
                    let i = 3 * (y * 640 + x);
                    let color = if x < 313 { first } else { [55, 36, 28] };
                    pixels[i..i + 3].copy_from_slice(&color);
                }
            }
            let frame = Frame::bgr(640, 360, pixels).unwrap();
            let (hp, ammo) = player_readings(&frame, [319. / 360., 0.5]);
            assert!(hp.is_some());
            ammo
        };
        assert_eq!(read([20, 91, 227]), Some(1));
        assert_eq!(read([57, 35, 28]), Some(0));
        assert_eq!(read([173, 138, 212]), None);
    }

    #[test]
    fn ally_ammo_needs_two_matching_rows_and_a_visible_bar() {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in 120..124 {
            for x in 300..340 {
                let i = 3 * (y * 640 + x);
                pixels[i..i + 3].copy_from_slice(&[235, 180, 0]);
            }
        }
        for n in 0..=2 {
            if n > 0 {
                for x in 300..340 {
                    let i = 3 * ((125 + n) * 640 + x);
                    pixels[i..i + 3].copy_from_slice(&[15, 100, 220]);
                }
            }
            let f = Frame::bgr(640, 360, pixels.clone()).unwrap();
            let (_, rounds) = badge(&f, [320. / 360., 0.5], "teammate").unwrap();
            assert_eq!(rounds, (n == 2).then_some(3));
        }
    }
    #[test]
    fn camera_translation_does_not_become_enemy_velocity() {
        let image = |dx: usize| {
            let mut pixels = vec![0; 320 * 200 * 3];
            for y in 0..200 {
                for x in dx..320 {
                    pixels[3 * (320 * y + x) + 1] =
                        (((x - dx) * 31 + y * 53 + x.saturating_sub(dx) * y * 13) % 251) as u8;
                }
            }
            Frame::bgr(320, 200, pixels).unwrap()
        };
        let pan = shift(&image(0), &image(4));
        assert_eq!(pan, [0.02, 0.]);
        let mut id = 0;
        let old = associate(
            &[],
            [[0.5, 0.5], [0.9, 0.3]].into_iter(),
            &mut id,
            [0.; 2],
            0.,
            false,
        );
        let new = associate(
            &old,
            [[0.92, 0.3], [0.52, 0.5]].into_iter(),
            &mut id,
            pan,
            0.05,
            false,
        );
        assert_eq!(new[0].id, old[1].id);
        assert!(norm(new[1].velocity) < 1e-8);
    }
}
