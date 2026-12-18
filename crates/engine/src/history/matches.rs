use super::{hash::digest, is_win, migrate, prestige::Prestige};
use crate::settings::{ABILITIES, CATALOG, Entry, GAME_MODES, Settings, TRIO, brawler_key};
use anyhow::Result;
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) const TROPHIES_PER_PRESTIGE: u64 = 1000;
pub(super) const MAX_MATCH_CHANGE: u64 = 100;

fn align_before(before: u64, after: u64) -> u64 {
    let units = after % TROPHIES_PER_PRESTIGE;
    if before < TROPHIES_PER_PRESTIGE && before.abs_diff(units) <= MAX_MATCH_CHANGE {
        after - units + before
    } else {
        before
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Goal {
    pub id: String,
    pub brawler: String,
    pub metric: &'static str,
    pub target: u64,
}

pub fn goal_message(name: &str, metric: &str, target: u64) -> String {
    let name = if name.is_empty() {
        "Current brawler"
    } else {
        name
    };
    match metric {
        "matches" | "wins" => {
            let action = if metric == "wins" { "won" } else { "played" };
            let unit = if target == 1 { "match" } else { "matches" };
            format!("{name} {action} {target} {unit}")
        }
        "trophies" if target == 1 => format!("{name} reached 1 trophy"),
        _ => format!("{name} reached {target} {metric}"),
    }
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub index: usize,
    pub count: u64,
    pub wins: u64,
}

struct Checkpoint {
    serial: String,
    hash: String,
}

fn targets(settings: &Settings, normalize: bool) -> String {
    let trio = settings.game_mode == TRIO;
    let items = settings
        .queue
        .iter()
        .map(|e| {
            let name = if normalize {
                brawler_key(&e.brawler)
            } else {
                e.brawler.clone()
            };
            json!([name, e.matches, e.wins, e.trophies, trio])
        })
        .collect();
    let prefix = if normalize { "brawlers:" } else { "targets:" };
    format!("{prefix}{}", digest(Value::Array(items)))
}

fn previous_hashes(settings: &Settings) -> Vec<String> {
    let trio = settings.game_mode == TRIO;
    let mut profile = json!(settings.queue);
    for entry in profile.as_array_mut().unwrap() {
        let fields = entry.as_object_mut().unwrap();
        fields.remove("gadget_mode");
        fields.remove("gadget_range");
        entry[TRIO] = trio.into();
        for key in ["projectile_speed", "hold_seconds", "retreat_range"] {
            if entry[key] == 0.0 {
                entry[key] = 0.into();
            }
        }
    }
    let mut hashes = vec![targets(settings, false)];
    let mut add = |mut queue: Value| {
        hashes.push(digest(queue.clone()));
        for entry in queue.as_array_mut().unwrap() {
            if entry["abilities"] == json!(ABILITIES) {
                entry["abilities"] = json!([]);
            }
        }
        hashes.push(digest(queue));
    };
    add(profile.clone());
    let mut had_preset = false;
    for (entry, brawler) in profile
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(&settings.queue)
    {
        let key = brawler_key(&brawler.brawler);
        if brawler.super_lob && matches!(key.as_str(), "dynamike" | "amber") {
            entry["super_lob"] = false.into();
            had_preset = true;
        }
        if brawler.projectile_speed > 0.
            && CATALOG
                .get(&key)
                .is_some_and(|row| row["combat"]["projectile_speed"] == brawler.projectile_speed)
        {
            had_preset = true;
            entry["projectile_speed"] = 0.into();
        }
    }
    if had_preset {
        add(profile);
    }
    hashes
}

impl Checkpoint {
    fn restore(db: &Connection, s: &Settings, serial: &str) -> Result<(Option<Self>, Progress)> {
        let has_saved_queue = || {
            db.prepare(
                "SELECT 1 FROM queue_progress WHERE serial=? AND tag=? AND package=? LIMIT 1",
            )?
            .exists(params![serial, s.player_tag, s.package])
        };
        if !s.resume_queue {
            if has_saved_queue()? {
                db.execute(
                    "DELETE FROM queue_progress WHERE serial=? AND tag=? AND package=?",
                    params![serial, s.player_tag, s.package],
                )?;
            }
            return Ok((None, Progress::default()));
        }
        let checkpoint = Self {
            serial: serial.to_owned(),
            hash: targets(s, true),
        };
        let mut query = db.prepare(
            "SELECT position, matches, wins FROM queue_progress
             WHERE serial = ? AND tag = ? AND package = ? AND queue_hash = ?",
        )?;
        let mut read = |hash: &str| {
            query
                .query_row(params![serial, s.player_tag, s.package, hash], |r| {
                    Ok(Progress {
                        index: r.get::<_, u32>(0)? as usize,
                        count: r.get::<_, u32>(1)?.into(),
                        wins: r.get::<_, u32>(2)?.into(),
                    })
                })
                .optional()
        };
        let mut progress = read(&checkpoint.hash)?;
        if progress.is_none() && has_saved_queue()? {
            for hash in previous_hashes(s) {
                if let Some(record) = read(&hash)? {
                    let tx = db.unchecked_transaction()?;
                    tx.execute(
                        "DELETE FROM queue_progress
                         WHERE serial = ? AND tag = ? AND package = ? AND queue_hash = ?",
                        params![serial, s.player_tag, s.package, hash],
                    )?;
                    if record.index < s.queue.len() {
                        checkpoint.save(&tx, s, record)?;
                        progress = Some(record);
                    }
                    tx.commit()?;
                    break;
                }
            }
        }
        Ok((
            Some(checkpoint),
            progress
                .filter(|p| p.index < s.queue.len())
                .unwrap_or_default(),
        ))
    }

    fn save(&self, db: &Connection, s: &Settings, p: Progress) -> Result<()> {
        if p.index >= s.queue.len() {
            db.execute(
                "DELETE FROM queue_progress WHERE serial=? AND tag=? AND package=?",
                params![self.serial, s.player_tag, s.package],
            )?;
        } else {
            db.execute(
                "INSERT OR REPLACE INTO queue_progress VALUES(?,?,?,?,?,?,?)",
                params![
                    self.serial,
                    s.player_tag,
                    s.package,
                    self.hash,
                    i64::try_from(p.index)?,
                    i64::try_from(p.count)?,
                    i64::try_from(p.wins)?
                ],
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PendingTrophies {
    id: i64,
    pub index: usize,
    before: u64,
    pub won: bool,
    may_gain: bool,
}

impl PendingTrophies {
    pub fn unchanged(self, count: u64) -> bool {
        align_before(self.before, count) == count
    }
}

pub struct Matches {
    pub settings: Arc<Settings>,
    db: Connection,
    serial: Option<String>,
    checkpoint: Option<Checkpoint>,
    pub run: String,
    pub progress: Progress,
    pub start: Option<f64>,
    pub brawler: String,
    pub match_mode: Option<String>,
    pub trophies: Option<u64>,
    pub trophy_recorded: bool,
    lobby_trophies: Option<(String, u64)>,
    before: Option<u64>,
    pub(crate) pending_trophies: Option<PendingTrophies>,
    pub(crate) prestige: Prestige,
    pub goals: Arc<VecDeque<Goal>>,
    pub(crate) on_goal: Option<fn(&Goal)>,
}

impl Matches {
    pub fn replay(s: Arc<Settings>) -> Result<Self> {
        let mut db = Connection::open_in_memory()?;
        migrate(&mut db)?;
        Self::new(s, db, None)
    }

    pub fn new(settings: Arc<Settings>, db: Connection, serial: Option<String>) -> Result<Self> {
        let (checkpoint, progress) = if let Some(id) = &serial {
            Checkpoint::restore(&db, &settings, id)?
        } else {
            (None, Progress::default())
        };
        let prestige = Prestige::from_history(&db, &settings.player_tag)?;
        Ok(Self {
            settings,
            db,
            serial,
            checkpoint,
            run: Uuid::new_v4().simple().to_string(),
            progress,
            start: None,
            brawler: String::new(),
            match_mode: None,
            trophies: None,
            trophy_recorded: false,
            lobby_trophies: None,
            before: None,
            pending_trophies: None,
            prestige,
            goals: Arc::default(),
            on_goal: None,
        })
    }

    pub fn complete(&self) -> bool {
        self.progress.index >= self.settings.queue.len()
    }
    pub fn entry(&self) -> &Entry {
        &self.settings.queue[self.progress.index.min(self.settings.queue.len() - 1)]
    }
    pub fn playing_requested(&self) -> bool {
        let name = &self.entry().brawler;
        name.is_empty() || brawler_key(name) == brawler_key(&self.brawler)
    }

    pub fn battle(&mut self, now: f64, name: &str, game_mode: &str) {
        if self.start.is_some() || self.complete() {
            return;
        }
        self.start = Some(now);
        self.brawler = name.to_owned();
        self.match_mode = GAME_MODES
            .contains(&game_mode)
            .then(|| game_mode.to_owned());
        self.trophy_recorded = false;
        self.before = self
            .lobby_trophies
            .take()
            .filter(|(key, _)| key.is_empty() || *key == brawler_key(name))
            .map(|(_, n)| n);
        self.pending_trophies = None;
    }

    pub fn discard_battle(&mut self) {
        self.start = None;
        self.brawler.clear();
        self.match_mode = None;
        self.trophy_recorded = false;
        self.lobby_trophies = None;
        self.before = None;
        self.pending_trophies = None;
    }

    pub(crate) fn trophy_total(&self, count: u64) -> Option<u64> {
        let pending = self.pending_trophies;
        let Some(before) = pending.map(|p| p.before).or(self.trophies) else {
            return Some(self.prestige.total(&self.entry().brawler, count));
        };
        let mut total = count;
        if count < TROPHIES_PER_PRESTIGE {
            total += before - before % TROPHIES_PER_PRESTIGE;
            if pending.is_some_and(|p| p.may_gain)
                && total < before
                && (total + TROPHIES_PER_PRESTIGE).abs_diff(before) <= MAX_MATCH_CHANGE
            {
                total += TROPHIES_PER_PRESTIGE;
            }
        }
        let before = align_before(before, total);
        if total.abs_diff(before) > MAX_MATCH_CHANGE
            || pending.is_some_and(|p| p.won && total < before)
        {
            return None;
        }
        Some(total)
    }

    pub fn record_trophies(&mut self, count: u64) -> Result<bool> {
        let pending = self.pending_trophies;
        let current = !self.complete()
            && pending.is_none_or(|p| p.index == self.progress.index && self.playing_requested());
        let target = self.entry().trophies;
        let reached = current && target > 0 && count >= target;
        let mut goal = None;
        if pending.is_some() || reached {
            let tx = self.db.unchecked_transaction()?;
            if let Some(p) = pending {
                let before = align_before(p.before, count);
                tx.execute(
                    "UPDATE match_trophies SET trophies_before=?, trophies_after=? WHERE match_id=?",
                    [i64::try_from(before)?, i64::try_from(count)?, p.id],
                )?;
            }
            if reached {
                goal = Some(self.write_goal(&tx, "trophies", target)?);
            }
            tx.commit()?;
            self.pending_trophies = None;
        }
        if current && (!self.trophy_recorded || self.trophies != Some(count)) {
            let key = brawler_key(&self.entry().brawler);
            self.prestige.remember(&key, count);
            self.trophies = Some(count);
            self.trophy_recorded = true;
            self.lobby_trophies = Some((key, count));
        } else if pending.is_some() && !current {
            self.prestige.remember(&self.brawler, count);
        }
        if let Some(goal) = goal {
            return Ok(self.advance(goal));
        }
        Ok(self.complete())
    }

    pub fn finish(&mut self, outcome: &str, now: f64, mode: &str) -> Result<bool> {
        let Some(start) = self.start else {
            return Ok(false);
        };
        let mut p = self.progress;
        let mut goal = None;
        let mode = if GAME_MODES.contains(&mode) {
            Some(mode)
        } else {
            self.match_mode.as_deref()
        };
        let tx = self.db.unchecked_transaction()?;
        if self.serial.is_some() && !self.settings.player_tag.is_empty() {
            tx.execute(
                "INSERT OR IGNORE INTO run_accounts VALUES(?,?)",
                params![self.run, self.settings.player_tag],
            )?;
        }
        tx.execute(
            "INSERT INTO matches(ended, brawler, outcome, seconds, mode, run, game_mode)
             VALUES (?, ?, ?, ?, 'play', ?, ?)",
            params![
                Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false),
                self.brawler,
                outcome,
                now - start,
                self.run,
                mode,
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(score) = self.before {
            tx.execute(
                "INSERT INTO match_trophies(match_id,trophies_before) VALUES(?,?)",
                [id, i64::try_from(score)?],
            )?;
        }
        let won = is_win(outcome);
        if self.playing_requested() {
            p.count += 1;
            p.wins += u64::from(won);
            let e = self.entry();
            if e.wins > 0 && p.wins >= e.wins {
                goal = Some(self.write_goal(&tx, "wins", e.wins)?);
            } else if e.matches > 0 && p.count >= e.matches {
                goal = Some(self.write_goal(&tx, "matches", e.matches)?);
            } else if let Some(checkpoint) = &self.checkpoint {
                checkpoint.save(&tx, &self.settings, p)?;
            }
        }
        tx.commit()?;
        self.start = None;
        self.pending_trophies = self.before.take().map(|before| PendingTrophies {
            id,
            index: self.progress.index,
            before,
            won,
            may_gain: won || matches!(outcome, "unknown" | "rank-2" | "rank-3" | "rank-4"),
        });
        if let Some(goal) = goal {
            return Ok(self.advance(goal));
        }
        self.progress = p;
        Ok(false)
    }

    fn write_goal(&self, db: &Connection, metric: &'static str, target: u64) -> Result<Goal> {
        let p = Progress {
            index: self.progress.index + 1,
            ..Progress::default()
        };
        if let Some(serial) = &self.serial {
            db.execute(
                "INSERT INTO completed_goals(serial, brawler, metric, target, queue_complete)
                 VALUES (?, ?, ?, ?, ?)",
                params![
                    serial,
                    self.entry().brawler,
                    metric,
                    i64::try_from(target)?,
                    p.index == self.settings.queue.len(),
                ],
            )?;
            db.execute(
                "DELETE FROM completed_goals WHERE id<=?",
                [db.last_insert_rowid() - 2000],
            )?;
        }
        if let Some(checkpoint) = &self.checkpoint {
            checkpoint.save(db, &self.settings, p)?;
        }
        Ok(Goal {
            id: format!("{}:{}", self.run, self.progress.index),
            brawler: self.entry().brawler.clone(),
            metric,
            target,
        })
    }

    fn advance(&mut self, goal: Goal) -> bool {
        if let Some(notify) = self.on_goal {
            notify(&goal);
        }
        let goals = Arc::make_mut(&mut self.goals);
        if goals.len() >= 32 {
            goals.pop_front();
        }
        goals.push_back(goal);
        self.progress = Progress {
            index: self.progress.index + 1,
            ..Default::default()
        };
        self.trophies = None;
        self.trophy_recorded = false;
        self.lobby_trophies = None;
        self.complete()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::open;
    #[test]
    fn goal_messages_include_the_brawler_and_the_unit() {
        assert_eq!(
            goal_message("", "matches", 1),
            "Current brawler played 1 match"
        );
        assert_eq!(goal_message("Bull", "wins", 1), "Bull won 1 match");
        assert_eq!(goal_message("Colt", "trophies", 1), "Colt reached 1 trophy");
    }
    #[test]
    fn restores_checkpoint_from_before_gadgets_and_projectile_presets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = open(dir.path())?;
        let expected = Progress {
            index: 0,
            count: 4,
            wins: 2,
        };
        for (name, old_hash) in [
            (
                "Pam",
                "0fd7e2ca6877133d25d6e775cf064f3219653714c5859edc0228d883f5f98695",
            ),
            (
                "Dynamike",
                "0232e34f02d4173c7158c6065d9edc549af1c358deea16bedfc1580f1f5c014e",
            ),
            (
                "Amber",
                "679f0f4a9d85dd6e3b352b61984a978f420f5e25d1084a1a975f40828de16d7e",
            ),
        ] {
            let s = Settings::parse(&format!(
                "resume_queue=true\n[[queue]]\nbrawler='{name}'\nwins=3"
            ))?;
            assert!(s.queue[0].projectile_speed > 0.);
            db.execute(
                "INSERT INTO queue_progress VALUES(?,?,?,?,0,4,2)",
                params![name, s.player_tag, s.package, old_hash],
            )?;
            assert_eq!(Checkpoint::restore(&db, &s, name)?.1, expected, "{name}");
            let stored: String = db.query_row(
                "SELECT queue_hash FROM queue_progress WHERE serial=?",
                [name],
                |row| row.get(0),
            )?;
            assert_eq!(stored, targets(&s, true));
        }
        Ok(())
    }

    #[test]
    fn resumes_legacy_progress_and_stops_at_absolute_trophy_goal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Arc::new(Settings::parse(
            "resume_queue=true\n[[queue]]\nbrawler='Colt'\ntrophies=1000\n[[queue]]\nbrawler='BULL'\nwins=2",
        )?);
        assert_eq!(
            targets(&s, true),
            "brawlers:496463674bad929dc5df8f2eb845a082c3ba06d3c21da7150702bba22d386eb6"
        );
        let new = || Matches::new(s.clone(), open(dir.path())?, Some("test".into()));
        let mut m = new()?;
        m.record_trophies(707)?;
        for i in 0..5 {
            m.battle(0., "COLT", "solo_showdown");
            assert!(!m.finish("win", 10., "auto")?);
            assert!(!m.finish("win", 10., "auto")?);
            m.record_trophies(715 + i * 8)?;
        }
        drop(m);
        let mut m = new()?;
        assert_eq!(m.progress.count, 5);
        assert_eq!(m.progress.index, 0);
        assert!(!m.record_trophies(999)?);
        assert!(!m.record_trophies(1000)?);
        assert_eq!(m.entry().brawler, "BULL");
        assert_eq!(m.goals[0].target, 1000);
        let earlier = m.goals.clone();
        for i in 0..2 {
            m.battle(100., "Bull", "trio_showdown");
            assert_eq!(m.finish("trio-rank-2", 120., "auto")?, i == 1);
        }
        assert!(m.complete());
        assert_eq!(earlier.len(), 1);
        assert_eq!(m.goals.len(), 2);
        assert_eq!(new()?.progress, Progress::default());
        Ok(())
    }
    #[test]
    fn restart_recovers_only_the_same_players_confirmed_prestige() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let start = |tag: &str, name: &str| {
            let profile = Settings::parse(&format!(
                "player_tag='{tag}'\n[[queue]]\nbrawler='{name}'\ntrophies=1300"
            ))?;
            Matches::new(Arc::new(profile), open(dir.path())?, Some("device".into()))
        };
        let mut m = start("PPP", "Bull")?;
        m.record_trophies(996)?;
        m.battle(1., "Bull", "auto");
        m.finish("win", 35., "auto")?;
        m.record_trophies(1006)?;
        drop(m);
        assert_eq!(start("PPP", "BULL")?.trophy_total(300), Some(1300));
        for (tag, brawler) in [("PPP", "Colt"), ("QQQ", "Bull"), ("", "Bull")] {
            assert_eq!(start(tag, brawler)?.trophy_total(300), Some(300));
        }
        Ok(())
    }

    #[test]
    fn goal_and_post_match_total_are_saved_together() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let settings = Arc::new(Settings::parse(
            "resume_queue=true\n[[queue]]\nbrawler='Bull'\ntrophies=1300\n[[queue]]\nbrawler='Colt'\ntrophies=1300",
        )?);
        let start = || Matches::new(settings.clone(), open(dir.path())?, Some("device".into()));
        let mut m = start()?;
        m.record_trophies(1297)?;
        m.battle(1., "Bull", "auto");
        m.finish("win", 35., "auto")?;
        let total = m.trophy_total(307).unwrap();
        assert_eq!(total, 1307);
        m.db.execute_batch(
            "CREATE TRIGGER broken BEFORE INSERT ON completed_goals BEGIN SELECT RAISE(FAIL,'busy');END",
        )?;
        let scores = |db: &Connection| {
            db.query_row(
                "SELECT trophies_before, trophies_after FROM match_trophies",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
            )
        };
        assert!(m.record_trophies(total).is_err());
        assert_eq!(scores(&m.db)?, (1297, None));
        assert_eq!(m.progress.index, 0);
        assert!(m.goals.is_empty());
        m.db.execute_batch("DROP TRIGGER broken")?;
        assert!(!m.record_trophies(total)?);
        assert_eq!(scores(&m.db)?, (1297, Some(1307)));
        assert_eq!(m.goals.len(), 1);
        assert_eq!(m.goals[0].brawler, "Bull");
        assert_eq!(m.entry().brawler, "Colt");
        assert_eq!(m.trophy_total(307), Some(307));
        drop(m);
        assert_eq!(start()?.progress.index, 1);
        Ok(())
    }

    #[test]
    fn a_full_counter_repairs_a_missing_prefix_without_a_thousand_trophy_gain() -> Result<()> {
        let mut m = Matches::replay(Arc::new(Settings::parse(
            "[[queue]]\nbrawler='Bull'\ntrophies=1300",
        )?))?;
        m.record_trophies(290)?;
        m.battle(1., "Bull", "auto");
        m.finish("win", 35., "auto")?;
        assert_eq!(m.trophy_total(1300), Some(1300));
        assert!(m.record_trophies(1300)?);
        let delta: i64 = m.db.query_row(
            "SELECT trophies_after - trophies_before FROM match_trophies",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(delta, 10);
        assert_eq!(align_before(995, 1005), 995);
        Ok(())
    }

    #[test]
    fn a_loss_or_draw_cannot_turn_a_partial_read_into_a_prestige() -> Result<()> {
        for outcome in ["loss", "draw", "rank-10", "trio-rank-4"] {
            let mut m = Matches::replay(Arc::new(Settings::parse(
                "[[queue]]\nbrawler='Bull'\ntrophies=1000",
            )?))?;
            m.record_trophies(996)?;
            m.battle(1., "Bull", "auto");
            m.finish(outcome, 35., "auto")?;
            assert_eq!(m.trophy_total(6), None, "{outcome}");
            assert_eq!(m.trophy_total(986), Some(986));
        }
        Ok(())
    }

    #[test]
    fn confirmed_scores_survive_prestige_rollover_but_not_impossible_drops() -> Result<()> {
        let mut m = Matches::replay(Arc::new(Settings::parse(
            "[[queue]]\nbrawler='Bull'\ntrophies=2300",
        )?))?;
        for (before, shown, total) in [(996, 6, 1006), (1996, 6, 2006), (2290, 300, 2300)] {
            m.record_trophies(before)?;
            m.battle(1., "Bull", "auto");
            m.finish("win", 35., "auto")?;
            assert_eq!(m.trophy_total(shown), Some(total));
            assert_eq!(m.trophy_total(total), Some(total));
            assert_eq!(m.trophy_total(520), None);
            assert_eq!(m.trophy_total(before - 5), None);
            m.record_trophies(total)?;
        }
        assert!(m.complete());
        Ok(())
    }

    #[test]
    fn wrong_brawler_and_failed_writes_do_not_advance_the_queue() -> Result<()> {
        let mut m = Matches::replay(Arc::new(Settings::parse(
            "[[queue]]\nbrawler='Bull'\nmatches=1",
        )?))?;
        m.on_goal = Some(|_| panic!("Uncommitted goal"));
        m.battle(2., "Colt", "auto");
        assert!(!m.finish("win", 5., "auto")?);
        assert_eq!(m.progress, Progress::default());
        m.db.execute_batch(
            "CREATE TRIGGER broken BEFORE INSERT ON matches BEGIN SELECT RAISE(FAIL,'busy');END",
        )?;
        m.battle(6., "Bull", "auto");
        assert!(m.finish("win", 7., "auto").is_err());
        assert_eq!(m.start, Some(6.));
        m.db.execute_batch("DROP TRIGGER broken")?;
        m.on_goal = Some(|goal| assert_eq!((goal.metric, goal.target), ("matches", 1)));
        assert!(m.finish("win", 7., "auto")?);
        Ok(())
    }
}
