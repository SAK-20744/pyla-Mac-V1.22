// Analyze the newest run on demand, outside capture and inference. Sessions
// are stored newest first in exports but transitions must be chronological.
use anyhow::Result;
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::LazyLock};

const STATES: [&str; 8] = [
    "Locating player",
    "Reading menu",
    "Waiting to respawn",
    "Match in progress",
    "Waiting for match to start",
    "Finding a match",
    "Reading trophies",
    "Reading post-match trophies",
];
static RANK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[\w-]+-)?rank-[0-9]+$").unwrap());

pub(super) fn latest(db: &Connection) -> Result<Value> {
    let mut stmt = db.prepare_cached(
        "SELECT recorded,message FROM session_events
        WHERE run=(SELECT run FROM session_events WHERE run IS NOT NULL ORDER BY id DESC LIMIT 1)
        ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    let mut counts = BTreeMap::<String, usize>::new();
    let mut seconds = BTreeMap::<String, usize>::new();
    let mut transitions = BTreeMap::new();
    let mut previous = None;
    let mut total = 0;
    let mut errors = 0;
    let mut ranks = BTreeMap::<String, usize>::new();
    let mut completed = 0;
    while let Some(row) = rows.next()? {
        let Some(raw) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        let message = raw.trim();
        if message.is_empty() {
            continue;
        }
        total += 1;
        *counts.entry(message.to_owned()).or_default() += 1;
        if RANK.is_match(message) {
            *ranks.entry(message.to_owned()).or_default() += 1;
            completed += 1;
        } else if matches!(message, "win" | "loss" | "draw") {
            completed += 1;
        }
        if message.starts_with("Cannot read trophies") {
            errors += 1;
        }
        if let Some(t) = row.get::<_, Option<String>>(0)?
            && let Some(second) = t.get(..19)
        {
            *seconds.entry(second.to_owned()).or_default() += 1;
        }
        if let Some(from) = previous.replace(message.to_owned())
            && from != message
        {
            *transitions
                .entry((from, message.to_owned()))
                .or_insert(0usize) += 1;
        }
    }
    let recognition = STATES
        .map(|s| (s, counts.get(s).copied().unwrap_or_default()))
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    seconds.retain(|_, v| *v >= 4);
    let mut transitions: Vec<_> = transitions.into_iter().collect();
    transitions.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let top: Vec<_> = transitions
        .into_iter()
        .take(5)
        .map(|((a, b), n)| json!({"from":a,"to":b,"count":n}))
        .collect();
    Ok(
        json!({"events":total,"completed_matches":completed,"rank_results":ranks,"trophy_read_errors":errors,
        "recognition_statuses":recognition,"busy_seconds":seconds.len(),"transitions":top}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_run_only_in_chronological_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = super::super::open(dir.path())?;
        assert_eq!(latest(&db)?["events"], 0);
        db.execute_batch(
            "INSERT INTO session_events(run,recorded,message) VALUES
        ('old','2026-01-01T10:00:00','trio-rank-2'),
        ('new','2026-01-02T10:00:00.1','Locating player'),
        ('new','2026-01-02T10:00:00.2','Match in progress'),
        ('new','2026-01-02T10:00:00.3','Locating player'),
        ('new','2026-01-02T10:00:00.4','Match in progress'),
        ('new','2026-01-02T10:00:01','Cannot read trophies. Check settings.'),
        ('new','2026-01-02T10:00:02','trio-rank-1'),
        ('new','2026-01-02T10:00:03','rank-3');",
        )?;
        let d = latest(&db)?;
        assert_eq!(d["events"], 7);
        assert_eq!(d["busy_seconds"], 1);
        assert_eq!(d["completed_matches"], 2);
        assert_eq!(d["trophy_read_errors"], 1);
        assert_eq!(d["rank_results"], json!({"trio-rank-1":1,"rank-3":1}));
        assert_eq!(d["recognition_statuses"]["Locating player"], 2);
        assert_eq!(
            d["transitions"][0],
            json!({"from":"Locating player","to":"Match in progress","count":2})
        );
        Ok(())
    }
}
