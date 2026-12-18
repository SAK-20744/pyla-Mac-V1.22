use super::{
    Detection, Scene, Targets, Tick,
    perception::{Perception, badge},
    support,
};

#[derive(Default)]
pub(super) struct Reserve {
    hurt: Option<f64>,
    last: Option<f64>,
    healing: bool,
    empty: bool,
    resting_since: Option<f64>,
}

impl Reserve {
    pub fn apply(
        &mut self,
        scene: &Scene,
        tick: &Tick,
        senses: &Perception,
        targets: &mut Targets,
        mode: &str,
    ) -> bool {
        if !tick.mode.showdown()
            || !tick.settings.read_badges
            || !matches!(tick.entry.style.as_str(), "balanced" | "support")
        {
            *self = Self::default();
            return false;
        }
        let conserve = senses.ammo == Some(0)
            || senses.ammo == Some(1)
                && senses.health.is_some_and(|hp| hp < 0.6)
                && support::covered(scene, tick);
        if !self.update(tick.captured_at, senses.health, senses.ammo, conserve) {
            return false;
        }
        if senses.ammo == Some(0)
            || !targets
                .selected
                .is_some_and(|o| o.label == "enemy" && urgent(scene, tick, o, mode))
        {
            targets.attack_offset = None;
        }
        if targets.threats.is_empty()
            && let Some(foe) = targets
                .foe
                .filter(|o| o.label == "enemy" && scene.distance(o.point) < tick.entry.reach * 1.15)
        {
            targets.threats.push(foe.point);
        }
        true
    }

    fn update(&mut self, now: f64, hp: Option<f64>, ammo: Option<u8>, conserve: bool) -> bool {
        if self.last.is_none_or(|t| !(0.0..=0.4).contains(&(now - t))) {
            *self = Self::default();
        }
        if let Some(hp) = hp {
            self.last = Some(now);
            if hp < 0.4 || (hp < 0.65 && conserve) {
                let start = *self.hurt.get_or_insert(now);
                self.healing |= now - start >= 0.04;
            } else {
                self.hurt = None;
            }
            if hp >= 0.9 {
                self.healing = false;
            }
        }
        if conserve && hp.is_some_and(|v| v < 0.9) {
            self.empty = true;
        } else if ammo == Some(3) || hp.is_some_and(|v| v >= 0.9 && ammo.is_some_and(|n| n > 0)) {
            self.empty = false;
        }
        if self.healing || self.empty {
            now - *self.resting_since.get_or_insert(now) < 5.
        } else {
            self.resting_since = None;
            false
        }
    }
}

pub(super) fn urgent(scene: &Scene, tick: &Tick, target: &Detection, mode: &str) -> bool {
    let hp = |actor: &Detection| {
        let [x, y] = actor.point;
        badge(tick.frame, [x * scene.ratio, y], actor.label).map(|b| b.0)
    };
    if hp(target).is_some_and(|v| v <= 0.25) {
        return true;
    }
    let required = match mode {
        crate::settings::DUO => 1,
        crate::settings::TRIO => 2,
        _ => return false,
    };
    let mut hurt = scene.objects.iter().filter(|a| {
        a.label == "teammate"
            && a.score >= 0.55
            && scene.distance(a.point) < 0.65
            && hp(a).is_some_and(|v| v < 0.4)
    });
    let Some(first) = hurt.next() else {
        return false;
    };
    required == 1
        || hurt.any(|a| super::norm(super::relative(first.point, a.point, scene.ratio)) >= 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_low_readings_cannot_hold_position_forever() {
        let mut r = Reserve::default();
        for n in 0..80 {
            let resting = r.update(n as f64 / 10., Some(0.35), Some(0), true);
            assert_eq!(resting, n < 50);
        }
        assert!(!r.update(8., Some(1.), Some(3), false));
        assert!(r.update(8.1, Some(0.25), Some(0), true));
    }

    #[test]
    fn recovered_player_can_use_a_partial_reload() {
        let mut r = Reserve::default();
        assert!(r.update(1., Some(0.42), Some(0), true));
        assert!(!r.update(1.2, Some(0.96), Some(2), false));
    }
    #[test]
    fn no_single_round_spam_or_permanent_lock_after_losing_the_hud() {
        let mut state = Reserve::default();
        assert!(state.update(1., Some(0.3), Some(0), true));
        assert!(state.update(1.1, Some(0.3), Some(1), false));
        assert!(state.update(1.2, Some(0.7), Some(2), false));
        assert!(!state.update(1.3, Some(0.95), Some(3), false));
        assert!(state.update(1.4, Some(0.3), Some(0), true));
        assert!(state.update(1.5, None, None, false));
        assert!(!state.update(2., None, None, false));
    }
}
