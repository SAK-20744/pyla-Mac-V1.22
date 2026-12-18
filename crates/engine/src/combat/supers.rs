use super::{Point, Result, Tick, Touch, drag_end, hud};
use crate::{
    settings::brawler_key,
    strategy::{safe_landing, super_offset},
};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    #[default]
    Legacy,
    Direction,
    Place,
    Deploy,
    SelfCast,
    Support,
    Escape,
    Frogs,
    Rey,
    Melodie,
}

impl Kind {
    pub(super) fn from_name(name: &str) -> Self {
        use Kind::*;
        match brawler_key(name).as_str() {
            "thunderfrogs" => Frogs,
            "rey" => Rey,
            "melodie" => Melodie,
            "piper" => Escape,
            "poco" | "gus" | "doug" => Support,
            "pam" | "penny" | "8bit" | "mrp" | "eve" | "wendy" => Deploy,
            "tick" | "leon" | "rosa" | "carl" | "emz" | "max" | "jacky" | "meg" | "janet"
            | "rt" | "maisie" | "hank" | "pearl" | "mico" | "angelo" | "draco" | "alli"
            | "jaeyong" | "pierce" | "sirius" | "bolt" => SelfCast,
            "brock" | "spike" | "barley" | "jessie" | "nita" | "dynamike" | "elprimo" | "crow"
            | "bo" | "tara" | "sandy" | "sprout" | "surge" | "amber" | "lou" | "byron"
            | "edgar" | "squeak" | "grom" | "ash" | "lola" | "bonnie" | "gray" | "chuck"
            | "kit" | "moe" | "ruffs" | "juju" | "larrylawrie" | "kenji" | "meeple" | "finx"
            | "kaze" | "ziggy" | "gigi" | "glowy" | "najia" | "damian" | "nori" | "ruby" => Place,
            "shelly" | "colt" | "bull" | "rico" | "mortis" | "darryl" | "frank" | "bibi"
            | "bea" | "gale" | "nani" | "colette" | "stu" | "belle" | "buzz" | "griff" | "fang"
            | "otis" | "buster" | "chester" | "mandy" | "willow" | "cordelius" | "lily"
            | "berry" | "clancy" | "sam" | "gene" | "ollie" | "lumi" | "shade" | "trunk"
            | "mina" | "starrnova" | "cosmo" | "vince" | "charlie" => Direction,
            _ => Legacy,
        }
    }
}

#[derive(Default)]
pub(super) struct Supers {
    name: String,
    kind: Kind,
    sequence: Option<(f64, u8)>,
}

impl Supers {
    pub fn select(&mut self, name: &str) {
        if name != self.name {
            self.name.clear();
            self.name.push_str(name);
            self.kind = Kind::from_name(name);
            self.sequence = None;
        }
    }

    pub fn active(&self) -> bool {
        self.sequence.is_some()
    }

    pub fn reset(&mut self) {
        self.sequence = None;
    }

    pub fn aim(&self, t: &Tick) -> Option<Point> {
        if t.settings.read_badges
            && ["Poco", "Gus", "Doug", "Pam", "Wendy", "Byron"]
                .iter()
                .any(|n| self.name.trim().eq_ignore_ascii_case(n))
        {
            let heal = crate::strategy::support_super(t);
            if heal.is_some() || self.kind == Kind::Support {
                return heal;
            }
        }
        let offset = super_offset(
            t.objects,
            t.terrain?,
            t.frame.ratio(),
            t.entry,
            t.mode.showdown(),
        )?;
        let range = t.entry.super_reach;
        let distance = offset[0].hypot(offset[1]);
        let dir = offset.map(|v| v / distance);
        match self.kind {
            Kind::Place | Kind::Frogs => Some(offset.map(|v| v / range)),
            Kind::Escape => safe_landing(t, dir.map(|v| -v)),
            Kind::Deploy => safe_landing(t, dir.map(|v| -0.32 * v)),
            Kind::Support => {
                let player = crate::strategy::player(t.objects)?;
                t.objects
                    .iter()
                    .filter(|o| o.label == "teammate")
                    .filter_map(|o| {
                        let dx = (o.point[0] - player.point[0]) * t.frame.ratio();
                        let dy = o.point[1] - player.point[1];
                        let d = dx.hypot(dy);
                        (d > 0.001
                            && d <= range
                            && t.terrain?.super_clear(player.point, o.point, t.entry))
                        .then(|| (d, [dx / d, dy / d]))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, p)| p)
                    .or(Some([0., 0.]))
            }
            _ => Some(dir),
        }
    }

    pub fn scripted(&self, t: &Tick, dir: Option<Point>, length: Option<f64>) -> Option<Point> {
        if let Some(dir) = dir {
            if let Some(distance) = length.filter(|v| *v > 1.)
                && let Some(mask) = t.terrain
                && let Some(player) = crate::strategy::player(t.objects)
                && !matches!(self.kind, Kind::SelfCast | Kind::Legacy)
            {
                let d = (distance / 1080.).min(t.entry.super_reach);
                let [x, y] = player.point;
                let end = [x + dir[0] * d / t.frame.ratio(), y + dir[1] * d];
                if !mask.super_clear(player.point, end, t.entry) {
                    return None;
                }
            }
            if matches!(self.kind, Kind::Place | Kind::Deploy | Kind::Frogs)
                && let Some(length) = length.filter(|v| *v > 1.)
            {
                let scale = (length / (t.entry.super_reach * 1080.)).min(1.);
                let aim = dir.map(|v| v * scale);
                return if self.kind == Kind::Deploy {
                    safe_landing(t, aim)
                } else {
                    Some(aim)
                };
            }
            return Some(dir);
        }
        self.aim(t)
            .or_else(|| matches!(self.kind, Kind::Legacy | Kind::SelfCast).then_some([0., 0.]))
    }

    fn send(&self, touch: &mut dyn Touch, start: Point, t: &Tick, aim: Point) -> Result<bool> {
        if matches!(self.kind, Kind::SelfCast | Kind::Rey) || aim == [0., 0.] {
            touch.tap(start, None)?;
        } else if matches!(self.kind, Kind::Place | Kind::Deploy | Kind::Frogs) {
            let Some(end) = drag_end(start, aim, t.frame.ratio()) else {
                return Ok(false);
            };
            touch.swipe(start, end, 72)?;
        } else {
            touch.tap(start, Some(aim))?;
        }
        Ok(true)
    }

    pub fn cast(
        &mut self,
        touch: &mut dyn Touch,
        start: Point,
        t: &Tick,
        aim: Point,
    ) -> Result<bool> {
        if !self.send(touch, start, t, aim)? {
            return Ok(false);
        }
        if matches!(self.kind, Kind::Rey | Kind::Frogs | Kind::Melodie) {
            self.sequence = Some((t.now, 1));
        }
        Ok(true)
    }

    pub fn follow(
        &mut self,
        touch: &mut dyn Touch,
        start: Point,
        t: &Tick,
        holding_ball: bool,
    ) -> Result<Option<&'static str>> {
        let Some((at, count)) = self.sequence else {
            return Ok(None);
        };
        let elapsed = t.now - at;
        if holding_ball || elapsed < 0. || !t.entry.abilities.iter().any(|a| a == "super") {
            self.reset();
            return Ok(None);
        }
        if self.kind == Kind::Rey {
            if elapsed >= 3. {
                self.reset();
                return Ok(None);
            }
            if elapsed >= 1.5
                && t.captured_at > at
                && hud::charged(t.frame, start, [17, 35])
                && let Some(mask) = t.terrain
                && let Some([x, y]) =
                    super_offset(t.objects, mask, t.frame.ratio(), t.entry, t.mode.showdown())
                && x.hypot(y) >= 0.9 * t.entry.super_reach
            {
                touch.tap(start, None)?;
                self.reset();
                return Ok(Some("super"));
            }
            return Ok(Some("Marking targets"));
        }
        if elapsed > 2.5 {
            self.reset();
            return Ok(None);
        }
        let gap = if self.kind == Kind::Melodie {
            0.5
        } else {
            0.85
        };
        if elapsed < gap || t.captured_at <= at || !hud::charged(t.frame, start, [17, 35]) {
            return Ok(None);
        }
        let Some(aim) = self.aim(t) else {
            return Ok(None);
        };
        if !self.send(touch, start, t, aim)? {
            return Ok(None);
        }
        self.sequence = (count < 2).then_some((t.now, count + 1));
        Ok(Some("super"))
    }

    pub fn delay(&self, normal: f64) -> f64 {
        match self.kind {
            Kind::Rey => 3.2,
            Kind::Frogs | Kind::Melodie => 2.6,
            _ => normal,
        }
    }
}
