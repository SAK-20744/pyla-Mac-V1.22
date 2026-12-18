use super::{Decision, Point, Scene, Tick, norm, player, support, unit};
use crate::settings::GadgetMode;

pub(crate) fn gadget_aim(tick: &Tick, d: &Decision, script: Option<usize>) -> Option<Point> {
    let mode = tick.entry.gadget_mode;
    if d.holding_ball || matches!(mode, GadgetMode::Auto | GadgetMode::Tap) {
        return None;
    }
    let scene = Scene {
        player: player(tick.objects)?,
        objects: tick.objects,
        mask: tick.terrain?,
        ratio: tick.frame.ratio(),
    };
    let range = tick.entry.gadget_range;
    let (dir, distance) = if let Some((dir, length)) = script.and_then(|i| d.script_aim(i)) {
        (dir, if length > 1. { length / 1080. } else { range })
    } else {
        if d.target_label != Some("enemy") {
            return None;
        }
        let offset = d.attack_offset?;
        (unit(offset)?, norm(offset))
    };
    if distance > range + 1e-6 {
        return None;
    }
    let [x, y] = scene.player.point;
    let end = [x + dir[0] * distance / scene.ratio, y + dir[1] * distance];
    if !end.iter().all(|v| (0.0..1.0).contains(v))
        || !scene.mask.clear([x, y], end, mode == GadgetMode::Place)
    {
        return None;
    }
    if mode == GadgetMode::Direction {
        Some(dir)
    } else if distance >= range * 0.15 && support::free_space(scene.mask, end) {
        Some(dir.map(|v| v * distance / range))
    } else {
        None
    }
}
