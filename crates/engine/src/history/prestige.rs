use super::matches::{MAX_MATCH_CHANGE, TROPHIES_PER_PRESTIGE};
use crate::settings::{brawler_key, valid_name, valid_tag};
use rusqlite::{Connection, OpenFlags, params};
use serde::Deserialize;
use std::{collections::HashMap, path::Path, time::Duration};

#[derive(Deserialize)]
struct Snapshot {
    tag: String,
    roster: Vec<Brawler>,
}

#[derive(Deserialize)]
struct Brawler {
    name: String,
    trophies: u64,
}

fn snapshot(folder: &Path, tag: &str) -> Option<Snapshot> {
    if !valid_tag(tag) {
        return None;
    }
    let db = Connection::open_with_flags(
        folder.join("workspace.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(Duration::ZERO).ok()?;
    let raw: String = db
        .query_row(
            "SELECT snapshot FROM player_rosters WHERE tag=? AND length(snapshot)<=65536",
            [tag],
            |row| row.get(0),
        )
        .or_else(|_| {
            db.query_row(
                "SELECT value FROM workspace WHERE key='pushRoster' AND length(value)<=65536",
                [],
                |row| row.get(0),
            )
        })
        .ok()?;
    let data: Snapshot = serde_json::from_str(&raw).ok()?;
    (data.tag == tag).then_some(data)
}

#[derive(Default)]
pub(crate) struct Prestige(HashMap<String, u64>);

impl Prestige {
    pub(super) fn from_history(db: &Connection, tag: &str) -> rusqlite::Result<Self> {
        let mut levels = Self::default();
        if !valid_tag(tag) {
            return Ok(levels);
        }
        let mut query = db.prepare(
            "SELECT brawler, max(trophies_after) FROM match_trophies
             JOIN matches ON matches.id = match_id JOIN run_accounts USING(run)
             WHERE tag = ?1 AND mode = 'play' AND brawler <> ''
               AND trophies_after BETWEEN ?2 AND 99999
               AND trophies_before BETWEEN trophies_after - ?3 AND trophies_after + ?3
             GROUP BY brawler",
        )?;
        let mut rows = query.query(params![
            tag,
            TROPHIES_PER_PRESTIGE as i64,
            MAX_MATCH_CHANGE as i64
        ])?;
        while let Some(row) = rows.next()? {
            if let (Ok(name), Ok(score)) = (row.get_ref(0)?.as_str(), row.get::<_, u32>(1)) {
                levels.remember(name, score.into());
            }
        }
        Ok(levels)
    }

    pub fn load_roster(&mut self, folder: &Path, tag: &str) {
        if let Some(data) = snapshot(folder, tag) {
            for brawler in data.roster {
                if valid_name(&brawler.name) {
                    self.remember(&brawler.name, brawler.trophies);
                }
            }
        }
    }

    pub fn remember(&mut self, name: &str, total: u64) {
        if !name.is_empty() && (TROPHIES_PER_PRESTIGE..=99_999).contains(&total) {
            let level = self.0.entry(brawler_key(name)).or_default();
            *level = (*level).max(total / TROPHIES_PER_PRESTIGE);
        }
    }

    pub(super) fn total(&self, name: &str, count: u64) -> u64 {
        if count >= TROPHIES_PER_PRESTIGE || self.0.is_empty() {
            return count;
        }
        self.0.get(&brawler_key(name)).copied().unwrap_or_default() * TROPHIES_PER_PRESTIGE + count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_legacy_roster_is_only_used_for_its_owner() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Connection::open(dir.path().join("workspace.sqlite3"))?;
        db.execute_batch("CREATE TABLE workspace(key TEXT PRIMARY KEY, value TEXT)")?;
        db.execute(
            "INSERT INTO workspace VALUES('pushRoster',?)",
            [r#"{"tag":"PPP","roster":[{"name":"Bull","trophies":1234}]}"#],
        )?;
        let mut levels = Prestige::default();
        levels.load_roster(dir.path(), "QQQ");
        assert_eq!(levels.total("Bull", 311), 311);
        levels.load_roster(dir.path(), "PPP");
        assert_eq!(levels.total("Bull", 311), 1311);
        Ok(())
    }

    #[test]
    fn only_a_matching_account_can_supply_a_prestige_level() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path();
        let path = folder.join("workspace.sqlite3");
        let mut levels = Prestige::default();
        levels.load_roster(folder, "PPP");
        assert!(levels.0.is_empty());
        assert!(!path.exists());
        let db = Connection::open(&path)?;
        db.execute_batch("CREATE TABLE player_rosters(tag TEXT PRIMARY KEY, snapshot TEXT)")?;
        let json = r#"{"tag":"PPP","roster":[{"name":"BULL","trophies":1283},{"name":"Colt","trophies":300},{"name":"R-T","trophies":2200}]}"#;
        db.execute(
            "INSERT INTO player_rosters VALUES('PPP',?1),('QQQ',?1),('222','{')",
            [json],
        )?;
        for tag in ["", "QQQ", "222", "999"] {
            levels.load_roster(folder, tag);
            assert!(levels.0.is_empty());
        }
        levels.load_roster(folder, "PPP");
        assert_eq!(levels.total("Bull", 300), 1300);
        assert_eq!(levels.total("Colt", 300), 300);
        assert_eq!(levels.total("RT", 200), 2200);
        levels.remember("bull", 2024);
        levels.load_roster(folder, "PPP");
        assert_eq!(levels.total("Bull", 300), 2300);
        Ok(())
    }
}
