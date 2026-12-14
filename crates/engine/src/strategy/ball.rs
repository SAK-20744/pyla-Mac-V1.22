// Goal geometry is estimated only during possession. Keep image detection
// separate from lane selection so another mode can supply its own goal.
use super::{Decision, Frame, Point, Scene, Tick, perception, unit};

#[derive(Clone, Copy)]
struct Mouth {
    center: Point,
    width: f64,
}

// Look for a broad red crossbar above the carrier. Require agreement on
// multiple scanlines and ignore the score strip and the side controls.
fn detect(frame: &Frame, player_y: f64) -> Option<Mouth> {
    let h = frame.h;
    let w = frame.w;
    if h < 120 || w < h {
        return None;
    }
    let step = (h / 240).max(1);
    let mut last = None;
    let bottom = (player_y.min(0.55) * h as f64) as usize;
    for y in (h / 12..bottom).step_by(step).rev() {
        let row = frame.row(y);
        let mut start = 0;
        let mut count = 0;
        let mut end = 0;
        for x in (w / 6..5 * w / 6).step_by(step) {
            let [b, g, r] = [row[x * 3], row[x * 3 + 1], row[x * 3 + 2]];
            if !red(b, g, r) {
                continue;
            }
            if x - end > step * 3 || count == 0 {
                start = x;
                count = 0;
            }
            end = x;
            count += 1;
            let width = end - start;
            if width < h / 5 || width > h / 2 || count * step * 4 < width * 3 {
                continue;
            }
            // Finish measuring the run before estimating its midpoint.
            let more = (1..=3).any(|i| {
                let p = (x + i * step) * 3;
                p + 2 < row.len() && red(row[p], row[p + 1], row[p + 2])
            });
            if more {
                continue;
            }
            let cx = (start + end) / 2;
            if let Some((prev, py)) = last
                && cx.abs_diff(prev) < h / 35
                && py > y
                && py - y <= step * 2
            {
                return Some(Mouth {
                    center: [cx as f64 / w as f64, py as f64 / h as f64],
                    width: width as f64 / w as f64,
                });
            }
            last = Some((cx, y));
        }
    }
    None
}

fn red(b: u8, g: u8, r: u8) -> bool {
    r >= 155 && g <= r.saturating_sub(58) && b <= r.saturating_sub(44)
}

fn open(scene: &Scene, goal: Point) -> bool {
    let [dx, dy] = scene.offset(goal);
    let length = dx.hypot(dy);
    if dy >= 0. || !scene.mask.clear(scene.player.point, goal, true) {
        return false;
    }
    !scene.objects.iter().any(|o| {
        if !matches!(o.label, "enemy" | "enemy_spawnable") {
            return false;
        }
        let [x, y] = scene.offset(o.point);
        let along = (x * dx + y * dy) / length;
        along > 0. && along < length + 0.02 && (x * dy - y * dx).abs() < 0.055 * length
    })
}

pub(super) enum Play {
    Carry(Point),
    Shoot(Point),
    Regular,
}

fn choose(scene: &Scene, mouth: Mouth, healthy: bool) -> Play {
    let [x, y] = mouth.center;
    let mut carry = None;
    for side in [0., -0.32, 0.32] {
        let p = [x + mouth.width * side, y];
        if !open(scene, p) {
            continue;
        }
        let d = scene.distance(p);
        if d < 0.07 || healthy && d < 0.14 {
            return Play::Carry(p);
        }
        if d <= 0.32 {
            return Play::Shoot(p);
        }
        carry.get_or_insert(p);
    }
    if let Some(p) = carry
        && (healthy || scene.distance(p) < 0.4)
    {
        return Play::Carry(p);
    }
    Play::Regular
}

pub(super) fn play(scene: &Scene, tick: &Tick) -> Play {
    let [x, y] = scene.player.point;
    let Some(mouth) = detect(tick.frame, y) else {
        return Play::Regular;
    };
    let healthy = tick.settings.read_badges
        && perception::health(tick.frame, [x * scene.ratio, y]).is_some_and(|hp| hp >= 0.65);
    choose(scene, mouth, healthy)
}

pub(super) fn shot(scene: &Scene, p: Point) -> Decision {
    Decision {
        reason: "Shooting at goal".into(),
        aim: unit(scene.offset(p)),
        ability: Some("shoot"),
        target_label: Some("goal"),
        holding_ball: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{Detection, Terrain};
    use std::sync::Arc;

    fn actor(label: &'static str, x: f64, y: f64) -> Detection {
        Detection {
            label,
            point: [x, y],
            score: 1.,
            bounds: [0.; 4],
        }
    }

    #[test]
    fn ignore_a_single_red_line_and_locate_an_offset_goal() -> anyhow::Result<()> {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in [100, 101] {
            for x in 300..=420 {
                pixels[(y * 640 + x) * 3 + 2] = 230;
            }
            let frame = Frame::bgr(640, 360, pixels.clone())?;
            let goal = detect(&frame, 0.5);
            if y == 100 {
                assert!(goal.is_none());
            } else {
                assert_eq!(goal.unwrap().center, [360. / 640., 101. / 360.]);
            }
        }
        Ok(())
    }

    #[test]
    fn walk_close_with_health_shoot_early_and_avoid_a_keeper() {
        let mask = Terrain {
            w: 100,
            h: 100,
            data: Arc::new(vec![0; 10000]),
        };
        let player = actor("player", 0.5, 0.5);
        let mut scene = Scene {
            objects: &[],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        let mut mouth = Mouth {
            center: [0.5, 0.38],
            width: 0.36,
        };
        assert!(matches!(choose(&scene, mouth, true), Play::Carry(_)));
        assert!(matches!(choose(&scene, mouth, false), Play::Shoot(_)));
        mouth.center[1] = 0.25;
        let keeper = [actor("enemy", 0.5, 0.3)];
        scene.objects = &keeper;
        assert!(matches!(choose(&scene, mouth, true), Play::Shoot([x, _]) if x < 0.5));
        let wall = Terrain {
            data: Arc::new(vec![1; 10000]),
            ..mask.clone()
        };
        scene.mask = &wall;
        assert!(matches!(choose(&scene, mouth, true), Play::Regular));
    }

    #[test]
    fn pass_requires_forward_progress_even_when_the_rear_ally_is_safer() {
        let mask = Terrain {
            w: 100,
            h: 100,
            data: Arc::new(vec![0; 10000]),
        };
        let player = actor("player", 0.5, 0.5);
        let objects = [
            actor("enemy", 0.6, 0.48),
            actor("teammate", 0.5, 0.8),
            actor("teammate", 0.5, 0.27),
        ];
        let mut scene = Scene {
            objects: &objects[..2],
            player: &player,
            mask: &mask,
            ratio: 1.,
        };
        assert!(scene.pass().is_none());
        scene.objects = &objects;
        assert_eq!(scene.pass(), Some([0., -1.]));
    }
}
