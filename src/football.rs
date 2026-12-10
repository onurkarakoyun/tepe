//! Live football scores for the leagues and teams you follow, from ESPN's
//! public scoreboard (no key). Goals, kick-offs and final whistles of your
//! teams pop up as notifications, red cards and missed penalties too, and
//! a goal plays a little animation on the island. A match opens into its
//! events and statistics, a team into its results and fixtures.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Goal,
    OwnGoal,
    PenGoal,
    PenMiss,
    Yellow,
    Red,
    Sub,
    Other,
}

/// Something that happened in a match.
#[derive(Clone, PartialEq)]
pub struct Ev {
    /// "67'"
    pub min: String,
    pub kind: Kind,
    /// the home side's
    pub home: bool,
    pub player: String,
}

impl Kind {
    pub fn goal(self) -> bool {
        matches!(self, Kind::Goal | Kind::OwnGoal | Kind::PenGoal)
    }
}

fn kind_of(text: &str, scoring: bool, red: bool) -> Kind {
    let t = text.to_lowercase();
    if red || t.contains("red card") {
        Kind::Red
    } else if t.contains("own goal") {
        Kind::OwnGoal
    } else if t.contains("penalty") && scoring {
        Kind::PenGoal
    } else if t.contains("penalty") && (t.contains("miss") || t.contains("saved")) {
        Kind::PenMiss
    } else if scoring || t.contains("goal") {
        Kind::Goal
    } else if t.contains("yellow") {
        Kind::Yellow
    } else if t.contains("substitution") {
        Kind::Sub
    } else {
        Kind::Other
    }
}

/// The goal animation on the island: who scored, the new score.
#[derive(Clone)]
pub struct GoalFx {
    pub home: String,
    pub away: String,
    /// crests, by team id
    pub home_id: String,
    pub away_id: String,
    pub hs: i32,
    pub aws: i32,
    pub home_scored: bool,
    pub at: Instant,
}

pub static GOAL_FX: Mutex<Option<GoalFx>> = Mutex::new(None);

/// A sample goal, to see the effect (settings › Futbol).
pub fn demo_goal() {
    // a real match from the scoreboard when there is one, so the crests show
    let m = MATCHES.lock().unwrap().as_ref().and_then(|v| {
        v.iter().find(|m| m.fav && !m.home_id.is_empty()).or_else(|| v.iter().find(|m| !m.home_id.is_empty())).cloned()
    });
    let fx = match &m {
        Some(m) => GoalFx { home: m.home_abbr.clone(), away: m.away_abbr.clone(), home_id: m.home_id.clone(), away_id: m.away_id.clone(), hs: m.hs, aws: m.aws + 1, home_scored: false, at: Instant::now() },
        None => GoalFx { home: "AEK".into(), away: "GS".into(), home_id: String::new(), away_id: String::new(), hs: 0, aws: 1, home_scored: false, at: Instant::now() },
    };
    let (who, line) = match &m {
        Some(m) => (m.away.clone(), format!("{} {}-{} {}", m.home, fx.hs, fx.aws, m.away)),
        None => ("Galatasaray".into(), "AEK Athens 0-1 Galatasaray   23'".into()),
    };
    // load the crests now, so they are there when the score shows
    logo(&fx.home_id);
    logo(&fx.away_id);
    *GOAL_FX.lock().unwrap() = Some(fx);
    crate::notifs::push(crate::notifs::Icon::Goal, &format!("⚽ GOL! {who} (örnek)"), &line, None);
    state::post(state::WM_APP_UPDATE);
}
pub const GOAL_FX_SECS: f32 = 8.0;

#[derive(Clone)]
pub struct Match {
    pub id: String,
    pub league: usize,
    pub home: String,
    pub away: String,
    /// short names for tight spots ("GAL")
    pub home_abbr: String,
    pub away_abbr: String,
    pub home_id: String,
    pub away_id: String,
    pub events: Vec<Ev>,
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
        let hid = h["team"]["id"].as_str().unwrap_or("").to_string();
        let events = comp["details"]
            .as_array()
            .map(|ds| {
                ds.iter()
                    .map(|d| Ev {
                        min: d["clock"]["displayValue"].as_str().unwrap_or("").to_string(),
                        kind: kind_of(d["type"]["text"].as_str().unwrap_or(""), d["scoringPlay"].as_bool().unwrap_or(false), d["redCard"].as_bool().unwrap_or(false)),
                        home: d["team"]["id"].as_str() == Some(hid.as_str()),
                        player: d["athletesInvolved"][0]["displayName"].as_str().unwrap_or("").to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let abbr = |t: &Value| t["team"]["abbreviation"].as_str().map(str::to_string).unwrap_or_else(|| name(t).chars().take(3).collect::<String>().to_uppercase());
        let fav = [h, a].iter().any(|t| {
            is_fav(t["team"]["displayName"].as_str().unwrap_or(""), t["team"]["shortDisplayName"].as_str().unwrap_or(""), favs)
        });
        out.push(Match {
            id: e["id"].as_str().unwrap_or("").to_string(),
            league,
            home: name(h),
            away: name(a),
            home_abbr: abbr(h),
            away_abbr: abbr(a),
            home_id: hid,
            away_id: a["team"]["id"].as_str().unwrap_or("").to_string(),
            events,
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
    let follow = m.fav || all_goals;
    let link = Some(format!("match:{}", m.id));
    // cards and penalties that are new since the last look
    for ev in m.events.iter().filter(|e| !o.events.contains(e)) {
        let team = if ev.home { &m.home } else { &m.away };
        let who = if ev.player.is_empty() { team.clone() } else { format!("{} ({team})", ev.player) };
        match ev.kind {
            Kind::Red if follow => crate::tray::notify_with(h, &format!("Kırmızı kart {}", ev.min), &format!("{who}\n{line}"), crate::notifs::Icon::Red, link.clone()),
            Kind::PenMiss if follow => crate::tray::notify_with(h, &format!("Penaltı kaçtı {}", ev.min), &format!("{who}\n{line}"), crate::notifs::Icon::Match, link.clone()),
            _ => {}
        }
    }
    if m.hs + m.aws > o.hs + o.aws && follow {
        let home_scored = m.hs > o.hs;
        let who = if home_scored { &m.home } else { &m.away };
        let scorer = m.events.iter().rev().find(|e| e.kind.goal()).map(|e| e.player.clone()).unwrap_or_default();
        let extra = if scorer.is_empty() { String::new() } else { format!("  ·  {scorer}") };
        logo(&m.home_id);
        logo(&m.away_id);
        crate::tray::notify_with(h, &format!("⚽ GOL! {who}"), &format!("{line}   {}{extra}", m.clock), crate::notifs::Icon::Goal, link.clone());
        *GOAL_FX.lock().unwrap() = Some(GoalFx {
            home: m.home_abbr.clone(),
            away: m.away_abbr.clone(),
            home_id: m.home_id.clone(),
            away_id: m.away_id.clone(),
            hs: m.hs,
            aws: m.aws,
            home_scored,
            at: Instant::now(),
        });
        state::post(state::WM_APP_UPDATE);
    } else if m.fav && o.phase == Phase::Pre && m.phase == Phase::Live {
        crate::tray::notify_with(h, "Maç başladı", &format!("{} - {}", m.home, m.away), crate::notifs::Icon::Match, link.clone());
    } else if m.fav && o.phase == Phase::Live && m.phase == Phase::Done {
        crate::tray::notify_with(h, "Maç bitti", &line, crate::notifs::Icon::Match, link);
    }
}

/// Checks the scores: every minute while a followed match is on, else every 10.
pub fn spawn() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *WAKE.lock().unwrap() = Some(tx);
    crate::http::when_online(refresh);
    crate::http::when_online(retry_logos);
    std::thread::spawn(move || {
        let mut seen: HashMap<String, Match> = HashMap::new();
        loop {
            let set = state::settings();
            let mut live = false;
            let mut soon = false;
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
                check_lineups(&all);
                let (today, now) = extras::today();
                soon = all.iter().any(|m| m.fav && m.phase == Phase::Pre && (m.day * 1440 + m.min as i64) - (today * 1440 + now as i64) < 90);
                seen = all.iter().map(|m| (m.id.clone(), m.clone())).collect();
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
            // ESPN updates within seconds; look often while a match is on
            let wait = if live { 20 } else if soon { 60 } else { 300 };
            if rx.recv_timeout(Duration::from_secs(wait)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
        }
    });
}

// ---- crests ------------------------------------------------------------------------

type Logos = std::collections::HashMap<String, Option<std::sync::Arc<state::Cover>>>;
static LOGOS: Mutex<Option<Logos>> = Mutex::new(None);

/// Crests that failed (no internet yet) are asked for again.
fn retry_logos() {
    if let Some(m) = LOGOS.lock().unwrap().as_mut() {
        m.retain(|_, v| v.is_some());
    }
    state::post(state::WM_APP_UPDATE);
}

/// A team's crest, once loaded; the first ask starts the download.
pub fn logo(id: &str) -> Option<std::sync::Arc<state::Cover>> {
    if id.is_empty() {
        return None;
    }
    let mut g = LOGOS.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    if let Some(v) = m.get(id) {
        return v.clone();
    }
    m.insert(id.to_string(), None);
    let id = id.to_string();
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
        if let Some(c) = fetch_logo(&id) {
            LOGOS.lock().unwrap().get_or_insert_with(Default::default).insert(id, Some(std::sync::Arc::new(c)));
            state::post(state::WM_APP_UPDATE);
        }
    });
    None
}

fn fetch_logo(id: &str) -> Option<state::Cover> {
    use windows::Graphics::Imaging::*;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    const N: u32 = 96;
    let path = format!("/combiner/i?img=/i/teamlogos/soccer/500/{id}.png&w={N}&h={N}");
    let (status, bytes) = crate::http::request_bytes("GET", "a.espncdn.com", &path, "", &[]).ok()?;
    if status != 200 || bytes.is_empty() {
        return None;
    }
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let w = DataWriter::CreateDataWriter(&stream).ok()?;
    w.WriteBytes(&bytes).ok()?;
    w.StoreAsync().ok()?.join().ok()?;
    let _ = w.DetachStream();
    stream.Seek(0).ok()?;
    let dec = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(N).ok()?;
    t.SetScaledHeight(N).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    let data = dec
        .GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)
        .ok()?
        .join()
        .ok()?
        .DetachPixelData()
        .ok()?;
    let n = N as usize;
    if data.len() < n * n * 4 {
        return None;
    }
    let px = data.chunks_exact(4).take(n * n).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    Some(state::Cover { n, px, accent: 0 })
}

// ---- one match, one team ------------------------------------------------------------

#[derive(Clone)]
pub struct Stat {
    pub label: &'static str,
    pub home: String,
    pub away: String,
    /// share of the home side, 0..1, for the bar
    pub frac: f32,
}

#[derive(Clone)]
pub struct Player {
    pub num: String,
    pub name: String,
}

/// A starting eleven, as lines from the goalkeeper forward; each line
/// runs from the side's left to its right.
#[derive(Clone)]
pub struct Lineup {
    pub formation: String,
    pub lines: Vec<Vec<Player>>,
}

#[derive(Clone)]
pub struct Detail {
    /// "Trendyol Süper Lig"
    pub comp: String,
    pub home: (String, String),
    pub away: (String, String),
    pub hs: i32,
    pub aws: i32,
    pub phase: Phase,
    pub clock: String,
    pub events: Vec<Ev>,
    pub stats: Vec<Stat>,
    pub lineups: Option<(Lineup, Lineup)>,
}

#[derive(Clone)]
pub struct Game {
    pub id: String,
    pub day: i64,
    pub min: i32,
    pub opp: String,
    pub opp_id: String,
    pub at_home: bool,
    /// competition tag: "SL", "ŞL", "Kupa"…
    pub comp: String,
    /// goals for and against, when played
    pub score: Option<(i32, i32)>,
}

#[derive(Clone)]
pub struct Team {
    pub results: Vec<Game>,
    pub fixtures: Vec<Game>,
}

/// None while loading; Some(Err) when it failed.
pub static DETAIL: Mutex<Option<Result<Detail, String>>> = Mutex::new(None);
pub static TEAM: Mutex<Option<Result<Team, String>>> = Mutex::new(None);
/// the match the island is showing, kept fresh while it is live
static WATCH: Mutex<Option<String>> = Mutex::new(None);

fn get(path: &str) -> Result<Value, String> {
    let (status, body) = crate::http::request("GET", "site.api.espn.com", path, "", &[]).map_err(|_| "Bağlantı yok".to_string())?;
    if status != 200 {
        return Err(format!("ESPN hatası ({status})"));
    }
    serde_json::from_str(&body).map_err(|_| "Veri okunamadı".to_string())
}

const STATS: [(&str, &str); 8] = [
    ("possessionPct", "Topa sahip olma"),
    ("totalShots", "Şut"),
    ("shotsOnTarget", "İsabetli şut"),
    ("wonCorners", "Korner"),
    ("foulsCommitted", "Faul"),
    ("offsides", "Ofsayt"),
    ("yellowCards", "Sarı kart"),
    ("saves", "Kurtarış"),
];

/// Where a position sits: (line from the goal forward, side 0 left .. 2 right).
fn place(pos: &str) -> (u8, u8) {
    let p = pos.to_uppercase();
    let line = match p.as_str() {
        "G" | "GK" => 0,
        s if s.starts_with("DM") => 2,
        s if s.starts_with("AM") => 4,
        s if s.starts_with("CD") || s.ends_with('B') || s == "D" || s == "SW" => 1,
        s if s.starts_with('F') || s.starts_with("CF") || s == "LF" || s == "RF" || s == "S" || s == "LW" || s == "RW" => 5,
        _ => 3,
    };
    let side = if p.ends_with("-L") || (p.starts_with('L') && p.len() <= 3) {
        0
    } else if p.ends_with("-R") || (p.starts_with('R') && p.len() <= 3) {
        2
    } else {
        1
    };
    (line, side)
}

fn lineup(r: &Value) -> Option<Lineup> {
    let formation = r["formation"].as_str().unwrap_or("").to_string();
    let mut xi: Vec<((u8, u8), Player)> = r["roster"]
        .as_array()?
        .iter()
        .filter(|p| p["starter"].as_bool() == Some(true))
        .map(|p| {
            let full = p["athlete"]["displayName"].as_str().unwrap_or("?");
            // "Baris Alper Yilmaz" -> "Yilmaz"
            let name = full.rsplit(' ').next().unwrap_or(full).to_string();
            (place(p["position"]["abbreviation"].as_str().unwrap_or("")), Player { num: p["jersey"].as_str().unwrap_or("").to_string(), name })
        })
        .collect();
    if xi.len() < 11 {
        return None;
    }
    xi.sort_by_key(|(pl, _)| *pl);
    let counts: Vec<usize> = formation.split('-').filter_map(|n| n.parse().ok()).collect();
    let mut lines: Vec<Vec<((u8, u8), Player)>> = vec![vec![xi.remove(0)]];
    if counts.iter().sum::<usize>() == xi.len() {
        for n in counts {
            lines.push(xi.drain(..n).collect());
        }
    } else {
        // no usable formation: one line per kind of position
        for p in xi {
            match lines.last_mut() {
                Some(l) if l[0].0 .0 == p.0 .0 && l[0].0 .0 != 0 => l.push(p),
                _ => lines.push(vec![p]),
            }
        }
    }
    let lines = lines
        .into_iter()
        .map(|mut l| {
            l.sort_by_key(|(pl, _)| pl.1);
            l.into_iter().map(|(_, p)| p).collect()
        })
        .collect();
    Some(Lineup { formation, lines })
}

fn fetch_detail(id: &str) -> Result<Detail, String> {
    let v = get(&format!("/apis/site/v2/sports/soccer/all/summary?event={id}"))?;
    let comp = &v["header"]["competitions"][0];
    let teams = comp["competitors"].as_array().ok_or("Maç bulunamadı")?;
    let side = |w: &str| teams.iter().find(|t| t["homeAway"] == w);
    let (h, a) = (side("home").ok_or("Maç bulunamadı")?, side("away").ok_or("Maç bulunamadı")?);
    let nm = |t: &Value| {
        (
            t["team"]["id"].as_str().unwrap_or("").to_string(),
            t["team"]["shortDisplayName"].as_str().or(t["team"]["displayName"].as_str()).unwrap_or("?").to_string(),
        )
    };
    let sc = |t: &Value| t["score"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    let st = &comp["status"]["type"];
    let phase = match st["state"].as_str() {
        Some("in") => Phase::Live,
        Some("post") => Phase::Done,
        _ => Phase::Pre,
    };
    let clock = match phase {
        Phase::Live if st["shortDetail"] == "HT" => "Devre arası".to_string(),
        Phase::Live => comp["status"]["displayClock"].as_str().unwrap_or("").to_string(),
        Phase::Done => "Maç sonu".to_string(),
        Phase::Pre => {
            let (day, min) = parse_time(comp["date"].as_str().unwrap_or(""));
            let (_, mo, d) = extras::civil_from_days(day);
            format!("{d:02}.{mo:02} · {:02}:{:02}", min / 60, min % 60)
        }
    };
    let hid = nm(h).0;
    let aid = nm(a).0;
    let events = v["keyEvents"]
        .as_array()
        .map(|es| {
            es.iter()
                .map(|e| Ev {
                    min: e["clock"]["displayValue"].as_str().unwrap_or("").to_string(),
                    kind: kind_of(e["type"]["text"].as_str().unwrap_or(""), e["scoringPlay"].as_bool().unwrap_or(false), false),
                    home: e["team"]["id"].as_str() == Some(hid.as_str()),
                    player: e["participants"][0]["athlete"]["displayName"].as_str().unwrap_or("").to_string(),
                })
                .filter(|e| e.kind != Kind::Other)
                .collect()
        })
        .unwrap_or_default();
    // statistics: the box score lists the two teams in its own order
    let mut stats = Vec::new();
    if let Some(bt) = v["boxscore"]["teams"].as_array() {
        let of = |tid: &str, key: &str| -> Option<String> {
            bt.iter().find(|t| t["team"]["id"].as_str() == Some(tid))?["statistics"]
                .as_array()?
                .iter()
                .find(|s| s["name"] == key)?["displayValue"]
                .as_str()
                .map(str::to_string)
        };
        for (key, label) in STATS {
            let (Some(hv), Some(av)) = (of(&hid, key), of(&aid, key)) else { continue };
            let (x, y) = (hv.parse::<f32>().unwrap_or(0.0), av.parse::<f32>().unwrap_or(0.0));
            let pct = key == "possessionPct";
            stats.push(Stat {
                label,
                home: if pct { format!("%{}", x.round()) } else { hv },
                away: if pct { format!("%{}", y.round()) } else { av },
                frac: if x + y > 0.0 { x / (x + y) } else { 0.5 },
            });
        }
    }
    let roster = |tid: &str| v["rosters"].as_array()?.iter().find(|r| r["team"]["id"].as_str() == Some(tid)).and_then(lineup);
    let lineups = roster(&hid).zip(roster(&aid));
    let comp_name = v["header"]["league"]["name"].as_str().unwrap_or("").to_string();
    Ok(Detail { comp: comp_name, home: nm(h), away: nm(a), hs: sc(h), aws: sc(a), phase, clock, events, stats, lineups })
}

/// Opens a match: loads it now and keeps it fresh every 15 s while it is live
/// (and every minute before kick-off, for the line-ups).
pub fn open_match(id: &str) {
    *DETAIL.lock().unwrap() = None;
    *WATCH.lock().unwrap() = Some(id.to_string());
    let id = id.to_string();
    std::thread::spawn(move || loop {
        let r = fetch_detail(&id);
        let wait = match &r {
            Ok(d) if d.phase == Phase::Live => 15,
            Ok(d) if d.phase == Phase::Pre && d.lineups.is_none() => 60,
            _ => 0,
        };
        if WATCH.lock().unwrap().as_deref() != Some(id.as_str()) {
            return;
        }
        *DETAIL.lock().unwrap() = Some(r);
        state::post(state::WM_APP_UPDATE);
        if wait == 0 {
            return;
        }
        std::thread::sleep(Duration::from_secs(wait));
        if WATCH.lock().unwrap().as_deref() != Some(id.as_str()) {
            return;
        }
    });
}

pub fn close_match() {
    *WATCH.lock().unwrap() = None;
}

/// A short tag for a competition: ours if we know it, else from its name.
fn comp_tag(slug: &str, name: &str) -> String {
    if let Some(l) = LEAGUES.iter().find(|l| l.0 == slug) {
        return l.2.to_string();
    }
    if slug.contains("friendly") {
        "Hz".into()
    } else if slug.contains("cup") || slug.contains("fa") && slug.contains("cup") {
        "Kupa".into()
    } else {
        name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect::<String>().to_uppercase()
    }
}

fn games(v: &Value, tid: &str) -> Vec<Game> {
    let mut out = Vec::new();
    for e in v["events"].as_array().into_iter().flatten() {
        let comp = &e["competitions"][0];
        let Some(cs) = comp["competitors"].as_array() else { continue };
        let (Some(me), Some(opp)) = (cs.iter().find(|c| c["team"]["id"].as_str() == Some(tid)), cs.iter().find(|c| c["team"]["id"].as_str() != Some(tid))) else {
            continue;
        };
        let (day, min) = parse_time(e["date"].as_str().unwrap_or(""));
        let done = comp["status"]["type"]["state"] == "post";
        let goals = |c: &Value| c["score"]["displayValue"].as_str().or(c["score"].as_str()).and_then(|s| s.parse().ok());
        let score = if done { goals(me).zip(goals(opp)) } else { None };
        out.push(Game {
            id: e["id"].as_str().unwrap_or("").to_string(),
            day,
            min,
            opp: opp["team"]["shortDisplayName"].as_str().or(opp["team"]["displayName"].as_str()).unwrap_or("?").to_string(),
            opp_id: opp["team"]["id"].as_str().unwrap_or("").to_string(),
            at_home: me["homeAway"] == "home",
            comp: comp_tag(e["league"]["slug"].as_str().unwrap_or(""), e["league"]["name"].as_str().unwrap_or("")),
            score,
        });
    }
    out
}

/// Opens a team: its results and next matches in every competition.
pub fn open_team(tid: &str, name: &str) {
    *TEAM.lock().unwrap() = None;
    let tid = tid.to_string();
    let _ = name;
    std::thread::spawn(move || {
        let base = format!("/apis/site/v2/sports/soccer/all/teams/{tid}/schedule");
        let r = (|| {
            let mut results = games(&get(&base)?, &tid);
            results.retain(|g| g.score.is_some());
            results.sort_by_key(|g| -(g.day * 1440 + g.min as i64));
            results.truncate(20);
            let mut fixtures = games(&get(&format!("{base}?fixture=true"))?, &tid);
            fixtures.sort_by_key(|g| g.day * 1440 + g.min as i64);
            fixtures.truncate(20);
            Ok(Team { results, fixtures })
        })();
        *TEAM.lock().unwrap() = Some(r);
        state::post(state::WM_APP_UPDATE);
    });
}

/// Line-ups of the followed teams' next matches, once they are out.
static LINEUP_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn check_lineups(ms: &[Match]) {
    let (today, now) = extras::today();
    let now = today * 1440 + now as i64;
    for m in ms.iter().filter(|m| m.fav && m.phase == Phase::Pre) {
        let ko = m.day * 1440 + m.min as i64;
        if ko - now > 80 || LINEUP_SEEN.lock().unwrap().contains(&m.id) {
            continue;
        }
        let Ok(d) = fetch_detail(&m.id) else { continue };
        if let Some((h, a)) = &d.lineups {
            LINEUP_SEEN.lock().unwrap().push(m.id.clone());
            crate::tray::notify_with(
                state::overlay(),
                "İlk 11'ler açıklandı",
                &format!("{} ({}) - {} ({})  ·  {:02}:{:02}", m.home, h.formation, m.away, a.formation, m.min / 60, m.min % 60),
                crate::notifs::Icon::Lineup,
                Some(format!("lineup:{}", m.id)),
            );
        }
    }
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
    #[test]
    fn kinds() {
        assert!(kind_of("Goal", true, false) == Kind::Goal);
        assert!(kind_of("Penalty - Scored", true, false) == Kind::PenGoal);
        assert!(kind_of("Red Card", false, true) == Kind::Red);
        assert!(kind_of("Yellow Card", false, false) == Kind::Yellow);
    }
}
