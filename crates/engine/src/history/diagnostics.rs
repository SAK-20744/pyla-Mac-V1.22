use crate::i18n::Language;
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const STATES: [&str; 9] = [
    "Locating player",
    "Reading menu",
    "Waiting to respawn",
    "Match in progress",
    "Waiting for match to start",
    "Finding a match",
    "Reading trophies",
    "Reading post-match trophies",
    "Waiting for a fresh Android frame",
];

fn result(message: &str) -> bool {
    matches!(message, "win" | "loss" | "draw")
        || message
            .strip_prefix("rank-")
            .is_some_and(|rank| matches!(rank.parse::<u8>(), Ok(1..=10)))
        || matches!(
            message,
            "trio-rank-1" | "trio-rank-2" | "trio-rank-3" | "trio-rank-4"
        )
}

pub(super) fn summary(db: &Connection, run: &str, language: Language) -> Result<Value> {
    let mut stmt = db.prepare_cached(
        "SELECT coalesce(message,''),coalesce(level,'') FROM session_events WHERE run=? ORDER BY id",
    )?;
    let mut rows = stmt.query([run])?;
    let mut events = 0;
    let mut errors = 0;
    let mut trophy_errors = 0;
    let mut results = BTreeMap::<String, usize>::new();
    let mut transitions = BTreeMap::new();
    let mut previous = None;
    while let Some(row) = rows.next()? {
        let message = row.get_ref(0)?.as_str()?.trim();
        if message.is_empty() {
            continue;
        }
        events += 1;
        errors += usize::from(row.get_ref(1)?.as_str()? == "error");
        trophy_errors += usize::from(message.starts_with("Cannot read trophies"));
        if result(message) {
            *results.entry(message.to_owned()).or_default() += 1;
        }
        let state = STATES.iter().copied().find(|&s| s == message);
        if let (Some(from), Some(to)) = (previous, state)
            && from != to
        {
            *transitions.entry((from, to)).or_insert(0usize) += 1;
        }
        previous = state;
    }
    let mut transitions: Vec<_> = transitions.into_iter().filter(|(_, n)| *n > 1).collect();
    transitions.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let frequent: Vec<_> = transitions.into_iter().take(5).map(|((from, to), n)| {
        json!({"from":language.event(from), "to":language.event(to), "count":n})
    }).collect();
    let mut results: Vec<_> = results.into_iter().collect();
    results.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let outcomes: Vec<_> = results
        .into_iter()
        .map(|(name, n)| json!({"label":language.event(&name), "count":n}))
        .collect();
    Ok(json!({
        "events":events, "errors":errors, "trophy_errors":trophy_errors,
        "results":outcomes, "transitions":frequent
    }))
}

#[cfg(test)]
mod tests {
    use super::super::events::query;
    use super::*;

    #[test]
    fn summary_uses_raw_messages_across_pages_only_for_the_requested_session() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = super::super::open(dir.path())?;
        let fr = Language::from_code("fr").unwrap();
        let data = json!({"summary":"a"});
        assert_eq!(query(&db, &data, fr)?["events"], 0);
        db.execute_batch(
            "INSERT INTO session_events(run,level,message) VALUES
            ('a','info','win'),('a','info','trio-rank-2'),('a','info','rank-3'),
            ('a','info','Locating player'),('b','error','loss'),('a','info','Match in progress'),
            ('a','info','Locating player'),('a','info','Match in progress'),
            ('a','error','Cannot read trophies. Check settings.'),('a','info','rank-300');
            WITH RECURSIVE items(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM items WHERE n < 201)
            INSERT INTO session_events(run,level,message) SELECT 'a','info','Event ' || n FROM items;
            INSERT INTO session_events(run,level,message) VALUES ('b','info','rank-5')"
        )?;
        let report = query(&db, &data, fr)?;
        assert_eq!(report["events"], 210);
        assert_eq!(report["errors"], 1);
        assert_eq!(report["trophy_errors"], 1);
        assert_eq!(report["results"].as_array().unwrap().len(), 3);
        assert_eq!(report["results"][2]["label"], "Victoire");
        assert_eq!(
            report["transitions"],
            json!([{
                "from":fr.event("Locating player"), "to":fr.event("Match in progress"), "count":2
            }])
        );
        let en = Language::from_code("en").unwrap();
        let second = query(&db, &json!({"summary":"b"}), en)?;
        assert_eq!(second["events"], 2);
        assert_eq!(second["results"][0]["label"], "Loss");
        assert!(query(&db, &json!({"summary":true}), fr).is_err());
        Ok(())
    }
}
