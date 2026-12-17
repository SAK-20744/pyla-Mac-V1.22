use crate::settings::{BRAWL_BALL, DUO, Point, Region, SOLO, TRIO, TROPHY_REGION};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub const ALL: Region = [0., 0., 1., 1.];
pub const COLLECTION: [&str; 4] = [
    "brawlers",
    "combattants",
    "brawler collection",
    "collection de combattants",
];
pub const SEARCH: [&str; 4] = [
    "search",
    "rechercher",
    "search brawlers",
    "rechercher un combattant",
];
pub const DISMISS: [&str; 14] = [
    "continue",
    "proceed",
    "continuer",
    "suivant",
    "next",
    "exit",
    "quitter",
    "passer",
    "skip",
    "collect",
    "recuperer",
    "reclamer",
    "claim",
    "ok",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Word {
    pub text: String,
    pub point: Point,
    pub bounds: Region,
}

impl Word {
    pub fn inside(&self, [x1, y1, x2, y2]: Region) -> bool {
        (x1..=x2).contains(&self.point[0]) && (y1..=y2).contains(&self.point[1])
    }
    fn key(&self) -> String {
        self.text.replace(' ', "")
    }
    fn width(&self) -> f64 {
        self.bounds[2] - self.bounds[0]
    }
}

pub fn normalize(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut space = false;
    for ch in s.nfkd().flat_map(char::to_lowercase) {
        if is_combining_mark(ch) {
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == 'ß' {
            if space && !result.is_empty() {
                result.push(' ');
            }
            if ch == 'ß' {
                result.push_str("ss");
            } else {
                result.push(ch);
            }
            space = false;
        } else {
            space = true;
        }
    }
    result
}

pub fn find<'a>(words: &'a [Word], values: &[&str], bounds: Region) -> Option<&'a Word> {
    words
        .iter()
        .find(|w| values.contains(&w.text.as_str()) && w.inside(bounds))
}

pub fn intro(words: &[Word]) -> bool {
    let area = [0.73, 0.81, 1., 1.];
    if find(words, &["match starts in", "le match commence dans"], area).is_some()
        || find(words, &["match", "le match"], area).is_some()
            && find(words, &["starts in", "commence dans"], area).is_some()
    {
        return true;
    }
    let center = || words.iter().filter(|w| (0.38..=0.62).contains(&w.point[0]));
    center().any(|w| {
        let [x, y] = w.point;
        if !(0.40..=0.53).contains(&y) || w.bounds[3] - w.bounds[1] < 0.026 {
            return false;
        }
        let width = w.width();
        w.text == "vs" && width >= 0.035
            || width >= 0.28
                && matches!(
                    w.text.as_str(),
                    "brawl" | "braw1" | "brawi" | "braw" | "combat"
                )
            || width >= 0.10
                && center().any(|s| {
                    (y + 0.04..=y + 0.12).contains(&s.point[1])
                        && (s.point[0] - x).abs() <= 0.08
                        && s.width() >= 0.14
                        && s.text
                            .as_bytes()
                            .windows(3)
                            .any(|s| s.iter().all(u8::is_ascii_lowercase))
                })
    })
}

pub fn respawn(words: &[Word]) -> bool {
    static PROMPT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"^(?:back\s*in|respawning in|retour dans|reapparition dans)(?:\s*\d{1,2})?$",
        )
        .unwrap()
    });
    words
        .iter()
        .any(|w| w.inside([0.40, 0.30, 0.6, 0.49]) && PROMPT.is_match(&w.text))
}

fn ordered<'a>(words: impl Iterator<Item = &'a Word>) -> Vec<&'a Word> {
    let mut rows: Vec<_> = words.collect();
    rows.sort_by(|a, b| a.bounds[0].total_cmp(&b.bounds[0]));
    rows
}

fn following<'a>(first: &'a Word, words: &[&'a Word], overlap: f64) -> Vec<&'a Word> {
    let mut prev = first;
    let mut line = vec![];
    for &w in words {
        let [l, t, _, b] = w.bounds;
        if w.text.is_empty() || l <= first.bounds[0] {
            continue;
        }
        let [x, y, r, d] = prev.bounds;
        let h = (d - y).max(b - t);
        if h <= 0. || d.min(b) - y.max(t) < 0.65 * h {
            continue;
        }
        let width = (r - x) / prev.text.len().max(1) as f64;
        if !(-overlap * width..=2.5 * width).contains(&(l - r)) {
            break;
        }
        line.push(w);
        prev = w;
    }
    line
}

fn label<'a>(words: &'a [Word], keys: &[&str], area: Region) -> Option<&'a Word> {
    let words = words
        .iter()
        .filter(|w| w.inside(area) && !w.text.is_empty());
    let mut candidates = Vec::new();
    for w in words {
        let key = w.key();
        if keys.contains(&key.as_str()) {
            return Some(w);
        }
        candidates.push(w);
    }
    let mut sorted = None;
    for &first in &candidates {
        let mut prefix = first.key();
        if !keys.iter().any(|key| key.starts_with(&prefix)) {
            continue;
        }
        let row = sorted.get_or_insert_with(|| ordered(candidates.iter().copied()));
        for next in following(first, row, 0.5) {
            prefix.push_str(&next.key());
            if keys.contains(&prefix.as_str()) {
                return Some(first);
            }
            if !keys.iter().any(|key| key.starts_with(&prefix)) {
                break;
            }
        }
    }
    None
}

pub fn login(words: &[Word]) -> Option<Option<Point>> {
    const MESSAGES: [&str; 7] = [
        "connectionlost",
        "lostconnection",
        "idledisconnect",
        "connexionperdue",
        "pertedeconnexion",
        "pleasetrylogginginagain",
        "veuillezvousreconnecter",
    ];
    const BUTTONS: [&str; 8] = [
        "retrylogin",
        "reessayerlaconnexion",
        "sereconnecter",
        "reessayer",
        "reconnect",
        "reload",
        "reconnexion",
        "recharger",
    ];
    label(words, &MESSAGES, [0.2, 0.3, 0.78, 0.72])?;
    Some(label(words, &BUTTONS, [0.2, 0.49, 0.78, 0.72]).map(|w| w.point))
}

fn ambiguous_name<'a>(words: &'a [Word], key: &str, area: Region) -> Option<&'a Word> {
    let line = ordered(
        words
            .iter()
            .filter(|w| w.inside(area) && !w.text.is_empty()),
    );
    for &first in &line {
        let mut candidate = first.key();
        if !key.starts_with(&candidate) {
            continue;
        }
        let mut matched = candidate == key;
        for next in following(first, &line, 0.5) {
            candidate.push_str(&next.key());
            if candidate.len() > key.len() && crate::settings::CATALOG.contains_key(&candidate) {
                matched = false;
                break;
            }
            matched |= candidate == key;
        }
        if matched {
            return Some(first);
        }
    }
    None
}

pub fn brawler<'a>(words: &'a [Word], name: &str, area: Region, skin: bool) -> Option<&'a Word> {
    let key = normalize(name).replace(' ', "");
    if key.is_empty() {
        return None;
    }
    let exact = if crate::settings::CATALOG
        .keys()
        .any(|other| other.len() > key.len() && other.starts_with(&key))
    {
        ambiguous_name(words, &key, area)
    } else {
        label(words, &[&key], area)
    };
    exact.or_else(|| {
        if !skin {
            return None;
        }
        let suffix = format!(" {key}");
        words.iter().find(|w| {
            w.inside(area)
                && (w.text.ends_with(&suffix) || key.len() >= 4 && w.key().ends_with(&key))
        })
    })
}

pub fn friendly(words: &[Word]) -> bool {
    label(
        words,
        &["friendlybattle", "combatamical"],
        [0.25, 0.12, 0.75, 0.35],
    )
    .is_some()
}

pub fn play_again(words: &[Word]) -> Option<Point> {
    let buttons = [0., 0.5, 1., 1.];
    if let Some(w) = find(words, &["play again", "playagain", "rejouer"], buttons) {
        return Some(w.point);
    }
    let play = find(words, &["play"], buttons)?;
    let [x, y] = play.point;
    let again = words.iter().find(|w| {
        w.text == "again"
            && w.inside(buttons)
            && (-0.04..=0.15).contains(&(w.point[0] - x))
            && (-0.03..=0.08).contains(&(w.point[1] - y))
    })?;
    Some([(x + again.point[0]) / 2., (y + again.point[1]) / 2.])
}

pub(super) fn trophy_number(text: &str) -> Option<u64> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((a, b)) = text.split_once(' ') {
        if a.len() > 2 || b.len() != 3 || !digits(a) || !digits(b) {
            return None;
        }
        return Some(a.parse::<u64>().ok()? * 1000 + b.parse::<u64>().ok()?);
    }
    if text.len() > 5 || !digits(text) {
        return None;
    }
    text.parse().ok()
}

fn split_thousands(left: &Word, right: &Word) -> bool {
    let h = left.bounds[3] - left.bounds[1];
    let other_h = right.bounds[3] - right.bounds[1];
    let gap = right.bounds[0] - left.bounds[2];
    let digit = right.width() / 3.;
    left.text.len() <= 2
        && !left.text.starts_with('0')
        && right.text.len() == 3
        && h.min(other_h) >= 0.7 * h.max(other_h)
        && (left.point[1] - right.point[1]).abs() <= 0.25 * h.min(other_h)
        && (-0.25 * digit..=digit).contains(&gap)
}

pub(super) fn trophy_candidate(words: &[Word], region: Region) -> Option<(Cow<'_, Word>, u64)> {
    let mut numbers = words
        .iter()
        .filter(|w| w.inside(region))
        .filter_map(|w| Some((w, trophy_number(&w.text)?)));
    let mut parts = [numbers.next()?; 3];
    let mut len = 1;
    for pair in numbers {
        *parts.get_mut(len)? = pair;
        len += 1;
    }
    let numbers = &mut parts[..len];
    numbers.sort_unstable_by(|a, b| a.0.point[0].total_cmp(&b.0.point[0]));
    let (&(first, mut count), mut rest) = numbers.split_first()?;
    let mut word = Cow::Borrowed(first);
    if let Some((&(suffix, units), remaining)) = rest.split_first()
        && split_thousands(first, suffix)
    {
        let [l, t, _, b] = first.bounds;
        let [_, top, r, bottom] = suffix.bounds;
        word = Cow::Owned(Word {
            text: format!("{}{}", first.text, suffix.text),
            bounds: [l, t.min(top), r, b.max(bottom)],
            point: [(l + r) / 2., (first.point[1] + suffix.point[1]) / 2.],
        });
        count = count * 1000 + units;
        rest = remaining;
    }
    if region != TROPHY_REGION {
        return rest.is_empty().then_some((word, count));
    }
    let [x, y] = word.point;
    if let Some(&(other, power)) = rest.first() {
        let [bx, by] = other.point;
        if rest.len() != 1
            || !(0.44..=0.55).contains(&x)
            || !(0.52..=0.61).contains(&bx)
            || !(0.04..=0.14).contains(&(bx - x))
            || (y - by).abs() > 0.04
            || !(1..=11).contains(&power)
        {
            return None;
        }
    } else if (0.52..=0.61).contains(&x) && (1..=11).contains(&count) {
        return None;
    }
    let labeled = words.iter().any(|w| {
        matches!(
            w.text.as_str(),
            "tier" | "rank" | "rang" | "power" | "pouvoir"
        ) && (x - w.point[0]).abs() < 0.02
            && (0.0..0.05).contains(&(y - w.point[1]))
    });
    (!labeled).then_some((word, count))
}

pub fn result(words: &[Word], showdown: bool) -> Option<String> {
    for w in words.iter().filter(|w| w.point[1] <= 0.55) {
        let s = w.text.as_str();
        match s {
            "victory" | "victoire" => return Some("win".into()),
            "defeat" | "defaite" => return Some("loss".into()),
            "draw" | "egalite" | "match nul" => return Some("draw".into()),
            _ => {}
        }
        let number = |keys: &[&str]| keys.iter().find_map(|k| s.strip_prefix(k)).map(str::trim);
        if let Some(raw) = number(&["rank", "rang", "classement"]) {
            let digits = if raw.is_empty() {
                let row = ordered(words.iter().filter(|w| w.point[1] <= 0.55));
                following(w, &row, 0.5)
                    .first()
                    .map_or("", |w| w.text.as_str())
            } else {
                raw
            };
            if digits.len() <= 2
                && let Ok(rank @ 1..=99) = digits.parse::<u8>()
            {
                return Some(format!("rank-{rank}"));
            }
        }
        if showdown
            && w.inside([0.02, 0., 0.30, 0.15])
            && let Some(n) = number(&["ank", "nk", "k"])
            && (n == "10" || n.len() == 1 && matches!(n.parse::<u8>(), Ok(1..=9)))
            && find(words, &["exit", "quitter"], [0.75, 0.8, 1., 1.]).is_some()
        {
            return Some(format!("rank-{n}"));
        }
    }
    None
}

fn title(s: &str) -> Option<&'static str> {
    match s {
        "soloshowdown" | "showdownsolo" | "survivantsolo" => Some(SOLO),
        "duoshowdown" | "showdownduo" | "survivantduo" => Some(DUO),
        "trioshowdown" | "showdowntrio" | "survivanttrio" => Some(TRIO),
        _ => None,
    }
}

pub fn showdown(words: &[Word]) -> Option<&'static str> {
    let mut modes = std::collections::BTreeSet::new();
    let mut sorted = None;
    for w in words {
        if let Some(mode) = title(&w.key()) {
            modes.insert(mode);
        }
        let (head, suffix) = w.text.split_once(' ').unwrap_or((&w.text, ""));
        if !matches!(head, "solo" | "duo" | "trio" | "survivant" | "showdown") {
            continue;
        }
        let row = sorted.get_or_insert_with(|| ordered(words.iter()));
        if let Some(next) = following(w, row, suffix.len() as f64 + 0.5).first()
            && (suffix.is_empty() || next.text.starts_with(suffix) && next.bounds[0] < w.bounds[2])
            && let Some(mode) = title(&format!("{head}{}", next.text))
        {
            modes.insert(mode);
        }
    }
    if modes.len() == 1 {
        modes.first().copied()
    } else {
        None
    }
}

pub fn game_mode(words: &[Word]) -> Option<&'static str> {
    if label(words, &["brawlball"], ALL).is_some() {
        Some(BRAWL_BALL)
    } else if label(words, &["brawlhockey"], ALL).is_some() {
        Some(crate::settings::BRAWL_HOCKEY)
    } else {
        showdown(words)
    }
}

pub fn collection(words: &[Word]) -> bool {
    static COUNT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\s*\d+\s+\d+$").unwrap());
    words.iter().any(|w| {
        w.inside([0., 0., 0.65, 0.15]) && COLLECTION.contains(&COUNT.replace(&w.text, "").as_ref())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(s: &str, x: f64, y: f64, w: f64) -> Word {
        Word {
            text: normalize(s),
            point: [x, y],
            bounds: [x - w * 0.5, y - 0.01, x + w * 0.5, y + 0.01],
        }
    }
    #[test]
    fn distinguishes_level_and_trophies() {
        let trophies = |words: &[Word], region| trophy_candidate(words, region).map(|(_, n)| n);
        let mut words = vec![word("8", 0.58, 0.2, 0.02)];
        assert_eq!(trophies(&words, TROPHY_REGION), None);
        words.push(word("1,036", 0.48, 0.2, 0.05));
        assert_eq!(trophies(&words, TROPHY_REGION), Some(1036));
        words.push(word("280", 0.42, 0.19, 0.05));
        assert_eq!(trophies(&words, TROPHY_REGION), None);
        assert_eq!(trophies(&words, [0.55, 0.1, 0.61, 0.3]), Some(8));
        assert_eq!(trophies(&words, [0.45, 0.1, 0.61, 0.3]), None);
        let mut rank = vec![word("Rank", 0.45, 0.13, 0.03), word("18", 0.45, 0.16, 0.02)];
        assert_eq!(trophies(&rank, TROPHY_REGION), None);
        rank.push(word("11", 0.55, 0.16, 0.02));
        assert_eq!(trophies(&rank, TROPHY_REGION), None);
    }

    #[test]
    fn split_thousands_must_share_a_line_and_belong_to_the_same_counter() {
        let total = |words: &[Word]| trophy_candidate(words, TROPHY_REGION).map(|(_, n)| n);
        let prefix = word("1", 0.465, 0.20, 0.010);
        let suffix = word("300", 0.490, 0.20, 0.034);
        let power = word("11", 0.565, 0.20, 0.021);
        assert_eq!(total(&[prefix.clone(), suffix.clone()]), Some(1300));
        assert_eq!(total(&[power, suffix.clone(), prefix.clone()]), Some(1300));
        assert_eq!(
            total(&[prefix.clone(), word("007", 0.490, 0.20, 0.034)]),
            Some(1007)
        );
        assert_eq!(
            total(&[word("1", 0.465, 0.17, 0.010), suffix.clone()]),
            None
        );
        assert_eq!(total(&[word("1", 0.420, 0.20, 0.010), suffix]), None);
        assert_eq!(total(&[prefix, word("11", 0.565, 0.20, 0.021)]), Some(1));
    }

    #[test]
    fn numeric_counters_allow_thousands_but_not_partial_labels() {
        assert_eq!(trophy_number("0"), Some(0));
        assert_eq!(trophy_number(&normalize("10,003")), Some(10_003));
        for value in [
            "", "o", "1l", "plus 9", "2 80", "1 000 0", "999999", "tier 5",
        ] {
            assert_eq!(trophy_number(value), None);
        }
    }
    #[test]
    fn split_titles_and_confirmation() {
        let labels = [
            word("Trio", 0.35, 0.6, 0.1),
            word("Showdown", 0.52, 0.6, 0.2),
        ];
        assert_eq!(game_mode(&labels), Some(TRIO));
        let labels = [
            word("Connexion perdue", 0.5, 0.4, 0.3),
            word("Réessayer", 0.52, 0.55, 0.15),
        ];
        assert_eq!(login(&labels), Some(Some([0.52, 0.55])));
    }
}
