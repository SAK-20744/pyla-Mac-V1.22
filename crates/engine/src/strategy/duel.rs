// Estimate damage as a fraction of this opponent's bar. Only isolated
// single-round exchanges are samples. Never transfer estimates across tracks.
use super::{
    Scene, Tick,
    perception::{Perception, badge},
};

#[derive(Default)]
pub(super) struct Duel {
    last: Option<(u64, f64, u8, f64)>,
    pending: Option<(f64, f64)>,
    damage: Option<(f64, f64)>,
    incoming: Option<(u64, f64, f64)>,
    recent_hit: Option<(f64, f64)>,
}

#[derive(Default, Debug, PartialEq)]
pub(super) enum Outlook {
    #[default]
    Unknown,
    Finish,
    Withdraw,
}

impl Duel {
    fn observe(&mut self, id: u64, now: f64, ammo: u8, hp: f64, travel: f64) -> Outlook {
        let previous = self.last.replace((id, now, ammo, hp));
        let Some((_, _, rounds, old_hp)) =
            previous.filter(|(track, at, _, _)| *track == id && (0.0..=0.25).contains(&(now - at)))
        else {
            self.pending = None;
            self.damage = None;
            return Outlook::Unknown;
        };
        if hp > old_hp + 0.04 || self.damage.is_some_and(|(at, _)| now - at > 2.) {
            self.damage = None;
            self.pending = None;
        }
        if ammo < rounds {
            self.pending = if rounds - ammo == 1 && self.pending.is_none() {
                Some((now + travel, old_hp))
            } else {
                None
            };
        }
        if let Some((impact, start)) = self.pending {
            let loss = start - hp;
            if now > impact + 0.22 || (now < impact - 0.15 && loss > 0.04) {
                self.pending = None;
            } else if (0.06..=0.5).contains(&loss) {
                self.damage = Some((now, self.damage.map_or(loss, |(_, old)| old.min(loss))));
                self.pending = None;
            }
        }
        if let Some((_, hit)) = self.damage {
            if ammo > 0 && hp <= hit * 0.85 {
                return Outlook::Finish;
            }
            if ammo <= 1 && hp > hit * 2. {
                return Outlook::Withdraw;
            }
        }
        Outlook::Unknown
    }

    fn risk(&mut self, id: u64, now: f64, hp: Option<f64>, outlook: Outlook) -> Outlook {
        let Some(hp) = hp else {
            self.incoming = None;
            self.recent_hit = None;
            return outlook;
        };
        if let Some((previous, at, old_hp)) = self.incoming.replace((id, now, hp))
            && previous == id
            && (0.0..=0.25).contains(&(now - at))
        {
            let loss = old_hp - hp;
            if (0.06..=0.65).contains(&loss) {
                self.recent_hit = Some((now, loss));
            }
        } else {
            self.recent_hit = None;
        }
        if outlook != Outlook::Finish
            && self
                .recent_hit
                .is_some_and(|(at, loss)| now - at < 0.85 && hp <= loss * 1.25)
        {
            Outlook::Withdraw
        } else {
            outlook
        }
    }

    pub fn assess(
        &mut self,
        scene: &Scene,
        t: &Tick,
        senses: &Perception,
        target: super::Point,
    ) -> Outlook {
        // A second visible opponent need not invalidate the selected track.
        // Ignore exchanges when somebody else could be causing the loss.
        let pos = [target[0] * scene.ratio, target[1]];
        if let Some(foe) = senses.enemies.iter().find(|track| track.pos == pos)
            && foe.hits >= 2
            && t.entry.projectile_speed > 0.
            && !scene.objects.iter().any(|o| match o.label {
                "teammate" => super::norm(super::relative(o.point, target, scene.ratio)) < 0.75,
                "enemy" => {
                    o.point != target
                        && super::norm(super::relative(o.point, target, scene.ratio)) < 0.12
                }
                _ => false,
            })
            && !super::damage::marked(scene, target)
            && let Some(ammo) = senses.ammo
            && let Some((hp, _)) = badge(t.frame, foe.pos, "enemy")
        {
            let p = [foe.pos[0] / scene.ratio, foe.pos[1]];
            let distance = scene.distance(p);
            if distance <= t.entry.reach
                && (t.entry.lob || scene.mask.clear(scene.player.point, p, false))
            {
                let outlook = self.observe(
                    foe.id,
                    t.captured_at,
                    ammo,
                    hp,
                    distance / t.entry.projectile_speed,
                );
                return self.risk(foe.id, t.captured_at, senses.health, outlook);
            }
        }
        *self = Self::default();
        Outlook::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn healing_invalidates_prior_damage() {
        let mut d = Duel::default();
        d.observe(1, 1., 3, 0.6, 0.2);
        d.observe(1, 1.1, 2, 0.6, 0.2);
        assert_eq!(d.observe(1, 1.3, 2, 0.25, 0.2), Outlook::Finish);
        assert_eq!(d.observe(1, 1.4, 2, 0.32, 0.2), Outlook::Unknown);
        assert_eq!(d.observe(1, 1.5, 2, 0.15, 0.2), Outlook::Unknown);
    }

    #[test]
    fn recent_incoming_damage_is_local_to_one_trade() {
        let mut d = Duel::default();
        assert_eq!(
            d.risk(1, 1., Some(0.84), Outlook::Unknown),
            Outlook::Unknown
        );
        assert_eq!(
            d.risk(1, 1.1, Some(0.45), Outlook::Unknown),
            Outlook::Withdraw
        );
        assert_eq!(d.risk(1, 1.2, Some(0.45), Outlook::Finish), Outlook::Finish);
        assert_eq!(
            d.risk(2, 1.3, Some(0.45), Outlook::Unknown),
            Outlook::Unknown
        );
    }
    #[test]
    fn observed_loss_requires_a_round_and_same_enemy() {
        let mut d = Duel::default();
        assert_eq!(d.observe(1, 1., 3, 0.8, 0.2), Outlook::Unknown);
        assert_eq!(d.observe(1, 1.1, 3, 0.42, 0.2), Outlook::Unknown);
        assert_eq!(d.observe(1, 1.2, 2, 0.42, 0.2), Outlook::Unknown);
        assert_eq!(d.observe(1, 1.4, 2, 0.16, 0.2), Outlook::Finish);
        assert_eq!(d.observe(2, 1.5, 2, 0.16, 0.2), Outlook::Unknown);
    }
    #[test]
    fn avoid_unfavorable_trade_and_forget_on_gap() {
        let mut d = Duel::default();
        d.observe(4, 1., 2, 1., 0.2);
        d.observe(4, 1.1, 1, 1., 0.2);
        assert_eq!(d.observe(4, 1.3, 1, 0.83, 0.2), Outlook::Withdraw);
        assert_eq!(d.observe(4, 2., 1, 0.83, 0.2), Outlook::Unknown);
    }
}
