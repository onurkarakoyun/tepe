//! Live football scores for the leagues and teams you follow, from ESPN's
//! public scoreboard (no key). Goals, kick-offs and final whistles of your
//! teams pop up as notifications.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

use crate::extras;
use crate::state::{self, KEY};

/// (ESPN code, name in the settings, short tag in the list)
pub const LEAGUES: [(&str, &str, &str); 10] = [
    ("tur.1", "Süper Lig", "SL"),
    ("uefa.champions", "Şampiyonlar Ligi", "ŞL"),
    ("uefa.europa", "Avrupa Ligi", "AL"),
    ("uefa.europa.conf", "Konferans Ligi", "KL"),
    ("eng.1", "Premier Lig", "PL"),
    ("esp.1", "La Liga", "LL"),
    ("ita.1", "Serie A", "SA"),
    ("ger.1", "Bundesliga", "BL"),
    ("fra.1", "Ligue 1", "L1"),
    ("fifa.world", "Dünya Kupası", "DK"),
];

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Pre,
    Live,
    Done,
}

#[derive(Clone)]
pub struct Match {
    id: String,
    pub league: usize,
    pub home: String,
    pub away: String,
    pub hs: i32,
    pub aws: i32,
    pub phase: Phase,
    /// minute while live ("67'"), "HT", "FT"…
    pub clock: String,
    /// local kick-off: days since 1970, minutes after midnight
    pub day: i64,
    pub min: i32,
    pub fav: bool,
}

pub static MATCHES: Mutex<Option<Vec<Match>>> = Mutex::new(None);
static WAKE: Mutex<Option<std::sync::mpsc::Sender<()>>> = Mutex::new(None);

pub fn refresh() {
    if let Some(tx) = &*WAKE.lock().unwrap() {
        let _ = tx.send(());
    }
}

// ---- favourite teams (a comma separated list in HKCU) ---------------------------

pub fn teams() -> Vec<String> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        if RegGetValueW(HKEY_CURRENT_USER, KEY, w!("FavTeams"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut size))
            != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..n]).split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
    }
}

pub fn set_teams(s: &str) {
    let clean: Vec<String> = s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    let v: Vec<u16> = clean.join(", ").encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, w!("FavTeams"), REG_SZ.0, Some(v.as_ptr() as *const c_void), (v.len() * 2) as u32);
    }
    refresh();
}

/// "Beşiktaş" and ESPN's "Besiktas" should meet.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ç' | 'Ç' => 'c',
            'ğ' | 'Ğ' => 'g',
            'ı' | 'I' | 'İ' => 'i',
            'ö' | 'Ö' => 'o',
            'ş' | 'Ş' => 's',
            'ü' | 'Ü' => 'u',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

fn is_fav(name: &str, short: &str, favs: &[String]) -> bool {
    let (n, s) = (fold(name), fold(short));
    favs.iter().any(|f| {
        let f = fold(f);
        f.len() >= 3 && (n.contains(&f) || s.contains(&f) || f.contains(&s) && s.len() >= 4)
    })
}

// ---- fetching -------------------------------------------------------------------

fn parse_time(iso: &str) -> (i64, i32) {
    // "2026-12-06T10:30Z" (UTC)
    let n = |a: usize, b: usize| iso.get(a..b).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    let day = extras::days_from_civil(n(0, 4), n(5, 7), n(8, 10));
    let mut min = (n(11, 13) * 60 + n(14, 16)) as i32 + extras::utc_offset();
    let day = day + min.div_euclid(1440) as i64;
    min = min.rem_euclid(1440);
    (day, min)
}

fn fetch(league: usize, favs: &[String]) -> Option<Vec<Match>> {
    let path = format!("/apis/site/v2/sports/soccer/{}/scoreboard", LEAGUES[league].0);
    let (status, body) = crate::http::request("GET", "site.api.espn.com", &path, "", &[]).ok()?;
    if status != 200 {
        return None;
    }
    let v: Value = serde_json::from_str(&body).ok()?;
    let mut out = Vec::new();
    for e in v["events"].as_array()? {
        let comp = &e["competitions"][0];
        let teams = comp["competitors"].as_array()?;
        let side = |which: &str| teams.iter().find(|t| t["homeAway"] == which);
        let (Some(h), Some(a)) = (side("home"), side("away")) else { continue };
        let name = |t: &Value| t["team"]["shortDisplayName"].as_str().or(t["team"]["displayName"].as_str()).unwrap_or("?").to_string();
        let score = |t: &Value| t["score"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
        let st = &e["status"]["type"];
        let phase = match st["state"].as_str() {
            Some("in") => Phase::Live,
            Some("post") => Phase::Done,
            _ => Phase::Pre,
        };
        let clock = match phase {
            Phase::Live if st["shortDetail"] == "HT" => "İY".to_string(),
            Phase::Live => e["status"]["displayClock"].as_str().unwrap_or("").to_string(),
            Phase::Done => "MS".to_string(),
            Phase::Pre => String::new(),
        };
        let (day, min) = parse_time(e["date"].as_str().unwrap_or(""));
        let fav = [h, a].iter().any(|t| {
            is_fav(t["team"]["displayName"].as_str().unwrap_or(""), t["team"]["shortDisplayName"].as_str().unwrap_or(""), favs)
        });
        out.push(Match {
            id: e["id"].as_str().unwrap_or("").to_string(),
            league,
            home: name(h),
            away: name(a),
            hs: score(h),
            aws: score(a),
            phase,
            clock,
            day,
            min,
            fav,
        });
    }
    Some(out)
}

/// What changed since last time, for notifications.
fn announce(old: &HashMap<String, Match>, m: &Match, all_goals: bool) {
    let Some(o) = old.get(&m.id) else { return };
    let line = format!("{} {}-{} {}", m.home, m.hs, m.aws, m.away);
    let h = state::overlay();
    if m.hs + m.aws > o.hs + o.aws && (m.fav || all_goals) {
        let who = if m.hs > o.hs { &m.home } else { &m.away };
        crate::tray::notify(h, &format!("⚽ GOL! {who}"), &format!("{line}   {}", m.clock));
    } else if m.fav && o.phase == Phase::Pre && m.phase == Phase::Live {
        crate::tray::notify(h, "Maç başladı", &format!("{} - {}", m.home, m.away));
    } else if m.fav && o.phase == Phase::Live && m.phase == Phase::Done {
        crate::tray::notify(h, "Maç bitti", &line);
    }
}

/// Checks the scores: every minute while a followed match is on, else every 10.
pub fn spawn() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *WAKE.lock().unwrap() = Some(tx);
    std::thread::spawn(move || {
        let mut seen: HashMap<String, Match> = HashMap::new();
        loop {
            let set = state::settings();
            let mut live = false;
            if set.leagues != 0 || !teams().is_empty() {
                let favs = teams();
                let mut all = Vec::new();
                for i in 0..LEAGUES.len() {
                    // favourite teams are looked for in every league
                    if set.leagues & (1 << i) == 0 && favs.is_empty() {
                        continue;
                    }
                    if let Some(ms) = fetch(i, &favs) {
                        let keep = set.leagues & (1 << i) != 0;
                        all.extend(ms.into_iter().filter(|m| keep || m.fav));
                    }
                }
                for m in &all {
                    if !state::paused() {
                        announce(&seen, m, set.all_goals);
                    }
                }
                live = all.iter().any(|m| m.phase == Phase::Live);
                seen = all.iter().map(|m| (m.id.clone(), m.clone())).collect();
                let (today, _) = extras::today();
                // today's and live ones first, then the rest by kick-off
                all.sort_by_key(|m| {
                    let rank = match m.phase {
                        Phase::Live => 0,
                        Phase::Pre if m.day == today => 1,
                        Phase::Done if m.day == today => 2,
                        Phase::Pre => 3,
                        Phase::Done => 4,
                    };
                    (rank, !m.fav, if m.phase == Phase::Done { -(m.day * 1440 + m.min as i64) } else { m.day * 1440 + m.min as i64 })
                });
                *MATCHES.lock().unwrap() = Some(all);
                state::post(state::WM_APP_UPDATE);
            } else {
                *MATCHES.lock().unwrap() = Some(Vec::new());
            }
            let wait = if live { 60 } else { 600 };
            if rx.recv_timeout(Duration::from_secs(wait)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favourites() {
        let f = vec!["Beşiktaş".to_string(), "Galatasaray".to_string()];
        assert!(is_fav("Besiktas", "Besiktas", &f));
        assert!(is_fav("Galatasaray SK", "Galatasaray", &f));
        assert!(!is_fav("Fenerbahce", "Fenerbahce", &f));
    }
}
