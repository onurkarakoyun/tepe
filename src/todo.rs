//! Yapılacaklar: a to-do list with optional dates and times, not tied to one
//! day. A date goes at the end of the line: "Faturayı öde 15.12", "Ara yarın
//! 14:30", "Spor cuma". Due ones are announced (date only: at 09:00).

use serde_json::{json, Value};

use crate::extras;
use crate::state;

#[derive(Clone)]
pub struct Todo {
    pub text: String,
    /// local day since 1970
    pub due: Option<i64>,
    /// minutes after midnight
    pub time: Option<i32>,
    pub done: bool,
    pub told: bool,
}

fn path() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("Tepe");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("yapilacaklar.json"))
}

pub fn all() -> Vec<Todo> {
    let Some(s) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&s) else { return Vec::new() };
    a.iter()
        .map(|v| Todo {
            text: v["text"].as_str().unwrap_or("").to_string(),
            due: v["due"].as_i64(),
            time: v["time"].as_i64().map(|t| t as i32),
            done: v["done"].as_bool().unwrap_or(false),
            told: v["told"].as_bool().unwrap_or(false),
        })
        .collect()
}

fn save(ts: &[Todo]) {
    let a: Vec<Value> = ts.iter().map(|t| json!({"text": t.text, "due": t.due, "time": t.time, "done": t.done, "told": t.told})).collect();
    if let Some(p) = path() {
        // written aside, then swapped in: a kill mid-write can't empty the list
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string_pretty(&a).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
    state::post(state::WM_APP_UPDATE);
}

const DAYS: [(&str, &str); 7] = [("pazartesi", "pzt"), ("salı", "sal"), ("çarşamba", "çar"), ("perşembe", "per"), ("cuma", "cum"), ("cumartesi", "cmt"), ("pazar", "paz")];

/// Splits a date and time off the end of the line.
pub fn parse(line: &str) -> (String, Option<i64>, Option<i32>) {
    let (today, now) = extras::today();
    let mut words: Vec<&str> = line.split_whitespace().collect();
    let (mut due, mut time) = (None, None);
    while let Some(w) = words.last() {
        let l = w.trim_start_matches('@').to_lowercase();
        let l = l.trim_end_matches([',', '.']);
        if let Some((h, m)) = l.split_once(':').and_then(|(h, m)| Some((h.parse::<i32>().ok()?, m.parse::<i32>().ok()?))) {
            if time.is_none() && (0..24).contains(&h) && (0..60).contains(&m) {
                time = Some(h * 60 + m);
                words.pop();
                continue;
            }
        }
        let day = match l {
            "bugün" => Some(today),
            "yarın" => Some(today + 1),
            "öbürgün" => Some(today + 2),
            _ => {
                if let Some(i) = DAYS.iter().position(|(a, b)| l == *a || l == *b) {
                    Some(today + (i as i64 - extras::weekday(today) as i64).rem_euclid(7))
                } else {
                    let parts: Vec<i64> = l.split(['.', '/']).filter_map(|p| p.parse().ok()).collect();
                    match parts.as_slice() {
                        [d, m] if (1..=31).contains(d) && (1..=12).contains(m) => {
                            let (y, _, _) = extras::civil_from_days(today);
                            let mut day = extras::days_from_civil(y, *m, *d);
                            if day < today {
                                day = extras::days_from_civil(y + 1, *m, *d);
                            }
                            Some(day)
                        }
                        [d, m, y] if (1..=31).contains(d) && (1..=12).contains(m) => Some(extras::days_from_civil(if *y < 100 { 2000 + y } else { *y }, *m, *d)),
                        _ => None,
                    }
                }
            }
        };
        match day {
            Some(d) if due.is_none() => {
                due = Some(d);
                words.pop();
            }
            _ => break,
        }
    }
    // a time alone means today, or tomorrow once it has passed
    if let (None, Some(t)) = (due, time) {
        due = Some(if t > now { today } else { today + 1 });
    }
    (words.join(" "), due, time)
}

/// Adds one with the date and time picked in the island.
pub fn add_item(text: &str, due: Option<i64>, time: Option<i32>) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let mut ts = all();
    ts.push(Todo { text: text.to_string(), due, time, done: false, told: false });
    save(&ts);
}

#[allow(dead_code)]
pub fn add(line: &str) {
    let (text, due, time) = parse(line.trim());
    if text.is_empty() {
        return;
    }
    let mut ts = all();
    ts.push(Todo { text, due, time, done: false, told: false });
    save(&ts);
}

pub fn toggle(i: usize) {
    let mut ts = all();
    if let Some(t) = ts.get_mut(i) {
        t.done = !t.done;
    }
    save(&ts);
}

pub fn remove(i: usize) {
    let mut ts = all();
    if i < ts.len() {
        ts.remove(i);
    }
    save(&ts);
}

/// Indexes in showing order: open ones by date (undated last), done ones after.
pub fn sorted(ts: &[Todo]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..ts.len()).collect();
    idx.sort_by_key(|&i| {
        let t = &ts[i];
        (t.done, t.due.unwrap_or(i64::MAX), t.time.unwrap_or(-1))
    });
    idx
}

/// Announces what is due now; called every few seconds.
pub fn check_due() {
    // the file is small, but there's no need to read it every second
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    {
        let mut l = LAST.lock().unwrap();
        if l.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(20)) {
            return;
        }
        *l = Some(std::time::Instant::now());
    }
    let (today, now) = extras::today();
    let mut ts = all();
    let mut changed = false;
    for t in ts.iter_mut().filter(|t| !t.done && !t.told) {
        let Some(d) = t.due else { continue };
        let at = t.time.unwrap_or(9 * 60);
        if d < today || (d == today && now >= at) {
            t.told = true;
            changed = true;
            let when = t.time.map(|m| format!("{:02}:{:02}", m / 60, m % 60)).unwrap_or_else(|| "Bugün".into());
            crate::tray::notify_with(state::overlay(), &format!("Yapılacak · {when}"), &t.text, crate::notifs::Icon::Todo, None);
        }
    }
    if changed {
        save(&ts);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        let (today, _) = crate::extras::today();
        let (t, d, m) = super::parse("Faturayı öde yarın 14:30");
        assert_eq!(t, "Faturayı öde");
        assert_eq!(d, Some(today + 1));
        assert_eq!(m, Some(14 * 60 + 30));
        let (t, d, _) = super::parse("Doktor");
        assert_eq!((t.as_str(), d), ("Doktor", None));
    }
}