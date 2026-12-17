// Local observations only. Never assign health to a directional HUD arrow.
use super::{
    Point, Scene, Tick, norm,
    perception::{Perception, badge},
    player, relative, unit,
};

#[derive(Clone, Copy)]
struct Ally {
    point: Point,
    hp: f64,
    ammo: Option<u8>,
    pressured: bool,
}

fn threatened(scene: &Scene, point: Point) -> bool {
    scene.objects.iter().any(|o| {
        o.label == "enemy"
            && norm(relative(o.point, point, scene.ratio)) < 0.47
            && scene.mask.clear(o.point, point, false)
    })
}

fn allies(scene: &Scene, t: &Tick) -> Vec<Ally> {
    let mut result = Vec::new();
    // An HP strip can fall inside both search regions when players overlap.
    // Do not reuse a single strip for two differently positioned allies.
    for o in scene
        .objects
        .iter()
        .filter(|o| o.label == "teammate" && o.score >= 0.55)
    {
        let d = scene.distance(o.point);
        if !(0.035..=0.75).contains(&d)
            || scene.objects.iter().any(|other| {
                let [dx, dy] = relative(o.point, other.point, scene.ratio);
                other.label == "teammate"
                    && other.score >= 0.55
                    && other.point != o.point
                    && dx.abs() < 0.04
                    && dy.abs() < 0.115
            })
            || result
                .iter()
                .any(|a: &Ally| norm(relative(o.point, a.point, scene.ratio)) < 0.04)
        {
            continue;
        }
        let [x, y] = o.point;
        if let Some((hp, ammo)) = badge(t.frame, [x * scene.ratio, y], "teammate") {
            result.push(Ally {
                point: o.point,
                hp,
                ammo,
                pressured: threatened(scene, o.point),
            });
        }
    }
    result
}

pub(super) fn covered(scene: &Scene, t: &Tick) -> bool {
    allies(scene, t).iter().any(|a| {
        a.hp >= 0.7
            && a.ammo.is_some_and(|n| n >= 2)
            && a.pressured
            && scene.distance(a.point) < 0.46
    })
}

pub(super) fn shot(
    scene: &Scene,
    t: &Tick,
    recovering: bool,
    enemy: Option<Point>,
    ammo: Option<u8>,
    senses: &Perception,
) -> Option<Point> {
    let name = t.entry.brawler.trim();
    if !["Byron", "Poco", "Wendy", "Berry", "Doug"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        || ammo == Some(0)
    {
        return None;
    }
    let shield = name.eq_ignore_ascii_case("Wendy");
    let lob = name.eq_ignore_ascii_case("Berry");
    let reach = t.entry.reach;
    let clearance =
        super::peek::margin(t.now - t.captured_at + t.settings.aim_delay_ms as f64 / 1000.);
    if enemy.is_some_and(|[x, y]| {
        scene.distance([x, y]) < 0.14
            || badge(t.frame, [x * scene.ratio, y], "enemy").is_some_and(|b| b.0 <= 0.25)
    }) {
        return None;
    }
    let mut best = None;
    let mut score = 0.;
    for ally in allies(scene, t) {
        let d = scene.distance(ally.point);
        if d > reach
            || (shield && !ally.pressured)
            || ally.hp >= 0.8
            || ((recovering || ammo == Some(1)) && (ally.hp > 0.32 || !ally.pressured))
            || (enemy.is_some() && ally.hp > 0.4 && !(ally.pressured && ally.hp < 0.56))
            || (!t.entry.lob
                && !super::peek::lane(scene, scene.player.point, ally.point, clearance))
        {
            continue;
        }
        let value = 1. - ally.hp + if ally.pressured { 0.18 } else { 0. } - 0.08 * d;
        if value > score {
            let mut offset = scene.offset(ally.point);
            if let Some(track) = senses
                .allies
                .iter()
                .find(|a| a.hits >= 2 && a.pos == [ally.point[0] * scene.ratio, ally.point[1]])
                && let Some(lead) = super::targets::intercept(
                    {
                        let age = ((t.now - t.captured_at).max(0.)
                            + t.settings.aim_delay_ms as f64 / 1000.)
                            .min(0.2);
                        std::array::from_fn(|i| offset[i] + age * track.velocity[i])
                    },
                    track.velocity,
                    t.entry.projectile_speed,
                    reach,
                )
            {
                let end = [
                    scene.player.point[0] + lead[0] / scene.ratio,
                    scene.player.point[1] + lead[1],
                ];
                if end.iter().all(|v| (0.0..1.0).contains(v))
                    && (t.entry.lob || super::peek::lane(scene, scene.player.point, end, clearance))
                {
                    offset = lead;
                }
            }
            if name.eq_ignore_ascii_case("Byron")
                && scene.objects.iter().any(|o| {
                    if !matches!(o.label, "enemy" | "enemy_spawnable" | "teammate")
                        || o.point == ally.point
                    {
                        return false;
                    }
                    let point = scene.offset(o.point);
                    norm(point) < norm(offset) && super::crosses_danger(offset, point, 0.04)
                })
            {
                continue;
            }
            score = value;
            best = if lob {
                Some(offset.map(|v| v / reach))
            } else {
                unit(offset)
            };
        }
    }
    best
}

pub(super) fn deployable(scene: &Scene, p: Point) -> bool {
    let mask = scene.mask;
    let radius = (mask.h / 55).max(1);
    let x = (p[0] * mask.w as f64) as usize;
    let y = (p[1] * mask.h as f64) as usize;
    x >= radius
        && y >= radius
        && x + radius < mask.w
        && y + radius < mask.h
        && [y - radius, y, y + radius].into_iter().all(|j| {
            [x - radius, x, x + radius]
                .into_iter()
                .all(|i| matches!(mask.at(i, j), 0 | 2 | 10))
        })
}

fn placement(scene: &Scene, t: &Tick, team: &[Ally], own: Option<f64>) -> Option<Point> {
    let range = t.entry.super_reach;
    let from = scene.player.point;
    let needs = |a: &Ally| a.hp < 0.65 || (a.pressured && a.hp < 0.85);
    let shield = t.entry.brawler.trim().eq_ignore_ascii_case("Wendy");
    let under_fire = threatened(scene, from);
    if shield && !under_fire && !team.iter().any(|a| a.pressured) {
        return None;
    }
    let mut best = None;
    let mut score = 0.;
    // Evaluate a small fixed lattice around the player and each injured ally.
    // A midpoint can cover two teammates even if neither individual
    // lattice includes a shared site. Bound the pair search on noisy frames.
    let centers: Vec<_> = std::iter::once(from)
        .chain(team.iter().filter(|a| needs(a)).map(|a| a.point))
        .take(4)
        .collect();
    let midpoints = centers.iter().enumerate().flat_map(|(i, &a)| {
        centers.iter().skip(i + 1).filter_map(move |&b| {
            (norm(relative(a, b, scene.ratio)) < 0.28)
                .then_some([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5])
        })
    });
    for center in centers.iter().copied().chain(midpoints) {
        for dx in [-0.075, 0., 0.075] {
            for dy in [-0.075, 0., 0.075] {
                let p = [center[0] + dx / scene.ratio, center[1] + dy];
                let d = scene.distance(p);
                if d > range
                    || !p.iter().all(|v| (0.01..0.99).contains(v))
                    || !scene.mask.super_clear(from, p, t.entry)
                {
                    continue;
                }
                if !deployable(scene, p) {
                    continue;
                }
                let mut value = if d <= 0.14 {
                    own.map_or(0., |hp| (0.85 - hp).max(0.) * 2.)
                } else {
                    0.
                };
                if shield && under_fire && d <= 0.14 {
                    value += 0.45
                }
                for a in team.iter().filter(|a| needs(a)) {
                    let dist = norm(relative(p, a.point, scene.ratio));
                    if dist < 0.14 && (!shield || a.pressured) {
                        value += (1. - a.hp) * (2. - dist * 5.);
                    }
                }
                if value <= 0. {
                    continue;
                }
                for o in scene.objects.iter().filter(|o| o.label == "enemy") {
                    let dist = norm(relative(p, o.point, scene.ratio));
                    if dist < 0.58 && scene.mask.clear(o.point, p, false) {
                        value -= (0.58 - dist) * 0.85;
                    }
                }
                value -= d * 0.1;
                if value > score {
                    score = value;
                    best = Some(scene.offset(p).map(|v| v / range));
                }
            }
        }
    }
    best
}

pub(crate) fn support_super(t: &Tick) -> Option<Point> {
    let scene = Scene {
        objects: t.objects,
        player: player(t.objects)?,
        mask: t.terrain?,
        ratio: t.frame.ratio(),
    };
    let range = t.entry.super_reach;
    if range <= 0.
        || (t.mode == super::Mode::Ball
            && scene
                .objects
                .iter()
                .any(|o| o.label == "ball" && scene.distance(o.point) < 0.065))
    {
        return None;
    }
    let team = allies(&scene, t);
    let [x, y] = scene.player.point;
    let own = badge(t.frame, [x * scene.ratio, y], "player").map(|b| b.0);
    let name = t.entry.brawler.trim();
    if name.eq_ignore_ascii_case("Pam") || name.eq_ignore_ascii_case("Wendy") {
        return placement(&scene, t, &team, own);
    }
    let byron = name.eq_ignore_ascii_case("Byron");
    let target = team
        .iter()
        .filter(|a| {
            a.hp < 0.53
                && scene.distance(a.point) <= range
                && scene.mask.super_clear(scene.player.point, a.point, t.entry)
        })
        .min_by(|a, b| {
            let priority = |a: &Ally| a.hp - if a.pressured { 0.15 } else { 0. };
            priority(a).total_cmp(&priority(b))
        });
    if own.is_some_and(|hp| hp < 0.22 && threatened(&scene, scene.player.point))
        && target.is_none_or(|a| a.hp > 0.25)
    {
        return Some([0., 0.]);
    }
    if let Some(ally) = target {
        let offset = scene.offset(ally.point);
        if byron {
            return Some(offset.map(|v| v / range));
        }
        return unit(offset);
    }
    own.filter(|hp| *hp < 0.38).map(|_| [0., 0.])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::Frame,
        settings::Settings,
        vision::{Detection, Terrain},
    };
    #[test]
    fn adjacent_allies_cannot_share_one_health_bar() {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in 120..124 {
            for x in 380..388 {
                let i = 3 * (y * 640 + x);
                pixels[i..i + 3].copy_from_slice(&[240, 190, 0]);
            }
        }
        let frame = Frame::bgr(640, 360, pixels).unwrap();
        let objects =
            [("player", 0.5), ("teammate", 0.625), ("teammate", 0.63)].map(|(label, x)| {
                Detection {
                    point: [x, 0.5],
                    label,
                    bounds: [0.; 4],
                    score: 0.95,
                }
            });
        let mask = Terrain {
            w: 64,
            h: 36,
            data: vec![0; 64 * 36].into(),
        };
        let settings = Settings::default();
        let tick = Tick {
            frame: &frame,
            objects: &objects,
            terrain: Some(&mask),
            entry: &settings.queue[0],
            settings: &settings,
            now: 1.,
            captured_at: 1.,
            mode: crate::strategy::Mode::TeamShowdown,
        };
        let scene = Scene {
            objects: &objects,
            player: &objects[0],
            mask: &mask,
            ratio: frame.ratio(),
        };
        assert!(allies(&scene, &tick).is_empty());
        let single = Scene {
            objects: &objects[..2],
            ..scene
        };
        assert_eq!(allies(&single, &tick).len(), 1);
        // The same pair of overlapping detections cannot satisfy Trio's
        // two-injured-allies exception. Duo needs only one.
        let foe = Detection {
            point: [0.25, 0.5],
            label: "enemy",
            ..objects[0]
        };
        assert!(!super::super::reserve::urgent(
            &scene,
            &tick,
            &foe,
            crate::settings::TRIO
        ));
        assert!(super::super::reserve::urgent(
            &single,
            &tick,
            &foe,
            crate::settings::DUO
        ));
    }
    #[test]
    fn placement_needs_room_at_every_edge() {
        let actor = Detection {
            point: [0.5, 0.5],
            score: 1.,
            label: "player",
            bounds: [0.; 4],
        };
        let mut data = vec![0; 10000];
        data[50 * 100 + 51] = 12;
        let mask = Terrain {
            w: 100,
            h: 100,
            data: data.into(),
        };
        let scene = Scene {
            objects: &[],
            player: &actor,
            mask: &mask,
            ratio: 1.,
        };
        assert!(!deployable(&scene, [0.5, 0.5]));
        assert!(deployable(&scene, [0.45, 0.5]));
        assert!(!deployable(&scene, [0., 0.5]));
    }

    #[test]
    fn support_without_enemy_and_no_deployment_inside_hazards() {
        let mut settings = Settings::default();
        settings.queue[0].super_reach = 0.45;
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in 120..124 {
            for x in 380..388 {
                let i = 3 * (640 * y + x);
                pixels[i..i + 3].copy_from_slice(&[240, 190, 0]);
            }
        }
        let frame = Frame::bgr(640, 360, pixels).unwrap();
        let objects = [("player", 0.5), ("teammate", 0.625)].map(|(label, x)| Detection {
            label,
            point: [x, 0.5],
            score: 0.95,
            bounds: [0.; 4],
        });
        for (name, id) in [
            ("Poco", 0),
            ("Byron", 0),
            ("Pam", 0),
            ("Pam", 12),
            ("Pam", 1),
        ] {
            settings.queue[0].brawler = name.into();
            let mask = Terrain {
                w: 64,
                h: 36,
                data: vec![id; 64 * 36].into(),
            };
            let t = Tick {
                frame: &frame,
                objects: &objects,
                terrain: Some(&mask),
                entry: &settings.queue[0],
                settings: &settings,
                now: 1.,
                captured_at: 1.,
                mode: crate::strategy::Mode::TeamShowdown,
            };
            let aim = support_super(&t);
            if id != 0 {
                assert!(aim.is_none());
                continue;
            }
            let [x, y] = aim.unwrap();
            assert!(x > 0. && x.hypot(y) <= 1.);
            if name == "Byron" {
                assert!((x - 0.222222222 / 0.45).abs() < 1e-5);
            }
        }
    }
}
