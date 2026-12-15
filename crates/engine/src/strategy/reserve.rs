use super::{Detection, Scene, Tick, perception::badge};

#[derive(Default)]
pub(super) struct Reserve {
    hurt: Option<f64>,
    last: Option<f64>,
    healing: bool,
    empty: Option<f64>,
}

impl Reserve {
    pub fn update(&mut self, now: f64, hp: Option<f64>, ammo: Option<u8>) -> bool {
        if self.last.is_none_or(|t| !(0.0..=0.4).contains(&(now - t))) {
            *self = Self::default();
        }
        if let Some(hp) = hp {
            self.last = Some(now);
            if hp < 0.4 || (hp < 0.65 && ammo == Some(0)) {
                let start = *self.hurt.get_or_insert(now);
                self.healing |= now - start >= 0.04;
            } else {
                self.hurt = None;
            }
            if hp >= 0.9 {
                self.healing = false;
            }
        }
        if ammo == Some(0) && hp.is_some_and(|v| v < 0.9) {
            self.empty.get_or_insert(now);
        } else if ammo == Some(3)
            || hp.is_some_and(|v| v >= 0.9 && ammo.is_some_and(|n| n > 0))
            || self.empty.is_some_and(|t| now - t > 5.)
        {
            self.empty = None;
        }
        self.healing || self.empty.is_some_and(|t| now - t <= 5.)
    }
}

// Only actual visible actors have bars. Indicators and unreadable badges
// cannot establish that the whole team is hurt.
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
    fn recovered_player_can_use_a_partial_reload() {
        let mut r = Reserve::default();
        assert!(r.update(1., Some(0.42), Some(0)));
        assert!(!r.update(1.2, Some(0.96), Some(2)));
    }
    #[test]
    fn no_single_round_spam_or_permanent_lock_after_losing_the_hud() {
        let mut state = Reserve::default();
        assert!(state.update(1., Some(0.3), Some(0)));
        assert!(state.update(1.1, Some(0.3), Some(1)));
        assert!(state.update(1.2, Some(0.7), Some(2)));
        assert!(!state.update(1.3, Some(0.95), Some(3)));
        assert!(state.update(1.4, Some(0.3), Some(0)));
        assert!(state.update(1.5, None, None));
        assert!(!state.update(2., None, None));
    }
}
