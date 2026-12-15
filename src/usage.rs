//! Claude Code usage, counted from its own session logs (~/.claude/projects).
//!
//! Claude's plans limit use in 5-hour windows that start with the first
//! message, and over the week. The exact limits are not in the logs, so this
//! shows how much went through in the current window, when it renews, and
//! the last seven days. Files are read once, then only their new lines.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::{extras, state};

const WINDOW: i64 = 5 * 3600;
const KEEP: i64 = 8 * 86400;
/// Plan limits in cost units, measured against Claude's own percentages on a
/// Pro plan (65 % of the window, 47 % of the week). Chats on claude.ai count
/// too but are not in these logs, so the percentages are estimates.
const LIMIT_5H: f64 = 66.0;
const LIMIT_WEEK: f64 = 490.0;
/// the weekly limit renews Wednesdays at 18:00 local time
const WEEK_DAY: i64 = 3;
const WEEK_MIN: i64 = 18 * 60;

#[derive(Clone, Default)]
pub struct Usage {
    pub ready: bool,
    /// start of the current 5-hour window (unix seconds), if one is running
    pub window_start: Option<i64>,
    pub window_tokens: u64,
    pub window_msgs: u32,
    pub week_tokens: u64,
    pub week_msgs: u32,
    /// tokens per local day, oldest first, today last
    pub days: [u64; 7],
    /// estimated share of the plan's limits used, 0..1
    pub window_pct: f32,
    pub week_pct: f32,
    /// when the weekly limit renews (unix seconds)
    pub week_reset: i64,
    /// the percentages are Claude's own (from its status line), not estimates
    pub exact: bool,
}

pub static USAGE: Mutex<Usage> = Mutex::new(Usage {
    ready: false,
    window_start: None,
    window_tokens: 0,
    window_msgs: 0,
    week_tokens: 0,
    week_msgs: 0,
    days: [0; 7],
    window_pct: 0.0,
    week_pct: 0.0,
    week_reset: 0,
    exact: false,
});

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// "2026-12-07T01:11:27.654Z" → unix seconds
fn parse_ts(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let day = extras::days_from_civil(n(0, 4)?, n(5, 7)?, n(8, 10)?);
    Some(day * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

struct Scanner {
    offsets: HashMap<PathBuf, u64>,
    seen: HashSet<u64>,
    /// (time, tokens, cost units)
    entries: Vec<(i64, u64, f64)>,
}

impl Scanner {
    fn walk(&mut self, dir: &Path, cutoff: SystemTime) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                self.walk(&p, cutoff);
            } else if p.extension().is_some_and(|x| x == "jsonl") && md.modified().is_ok_and(|m| m >= cutoff) {
                self.read(&p, md.len());
            }
        }
    }

    fn read(&mut self, p: &Path, len: u64) {
        let from = *self.offsets.get(p).unwrap_or(&0);
        if len <= from {
            return;
        }
        let Ok(mut f) = std::fs::File::open(p) else { return };
        if f.seek(SeekFrom::Start(from)).is_err() {
            return;
        }
        // line by line, so a big log never sits in memory whole
        let mut r = std::io::BufReader::with_capacity(256 << 10, f);
        let mut line = Vec::new();
        let mut pos = from;
        loop {
            line.clear();
            match r.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    // a line still being written is read next time
                    if line.last() != Some(&b'\n') {
                        break;
                    }
                    pos += n as u64;
                    self.line(&line);
                }
            }
        }
        self.offsets.insert(p.to_path_buf(), pos);
    }

    fn line(&mut self, line: &[u8]) {
        let has = |pat: &[u8]| line.windows(pat.len()).any(|w| w == pat);
        if !has(b"\"usage\"") || !has(b"\"assistant\"") {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
        let u = &v["message"]["usage"];
        if !u.is_object() {
            return;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(parse_ts) else { return };
        if ts < now_unix() - KEEP {
            return;
        }
        // the same reply is written several times while it streams
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (v["message"]["id"].as_str(), v["requestId"].as_str()).hash(&mut h);
        if !self.seen.insert(h.finish()) {
            return;
        }
        let g = |k: &str| u[k].as_u64().unwrap_or(0);
        let tokens = g("input_tokens") + g("cache_creation_input_tokens") + g("output_tokens");
        // limits follow cost more than raw tokens: weigh by list price
        let model = v["message"]["model"].as_str().unwrap_or("");
        let price = if model.contains("opus") { 5.0 } else if model.contains("haiku") { 1.0 } else { 3.0 };
        let units = price
            * (g("input_tokens") as f64 + 1.25 * g("cache_creation_input_tokens") as f64 + 0.1 * g("cache_read_input_tokens") as f64 + 5.0 * g("output_tokens") as f64)
            / 1e6;
        self.entries.push((ts, tokens, units));
    }

    fn summary(&mut self) -> Usage {
        let now = now_unix();
        self.entries.retain(|e| e.0 >= now - KEEP);
        self.entries.sort_by_key(|e| e.0);
        // windows: five hours from the first message after the last one ended
        let mut start: Option<i64> = None;
        for &(ts, _, _) in &self.entries {
            if start.is_none_or(|s| ts >= s + WINDOW) {
                start = Some(ts - ts.rem_euclid(60));
            }
        }
        let window_start = start.filter(|s| now < s + WINDOW);
        let mut u = Usage { ready: true, window_start, ..Default::default() };
        let off = extras::utc_offset() as i64 * 60;
        let today = (now + off).div_euclid(86400);
        // the last weekly renewal: day 0 (1970-01-01) was a Thursday
        let dow = (today + 4).rem_euclid(7);
        let mut renew = (today - (dow - WEEK_DAY).rem_euclid(7)) * 86400 + WEEK_MIN * 60 - off;
        if renew > now {
            renew -= 7 * 86400;
        }
        u.week_reset = renew + 7 * 86400;
        let (mut wu, mut ku) = (0.0, 0.0);
        for &(ts, t, un) in &self.entries {
            if let Some(s) = window_start {
                if ts >= s {
                    u.window_tokens += t;
                    u.window_msgs += 1;
                    wu += un;
                }
            }
            if ts >= renew {
                ku += un;
            }
            let ago = today - (ts + off).div_euclid(86400);
            if (0..7).contains(&ago) {
                u.week_tokens += t;
                u.week_msgs += 1;
                u.days[6 - ago as usize] += t;
            }
        }
        u.window_pct = (wu / LIMIT_5H).min(1.0) as f32;
        u.week_pct = (ku / LIMIT_WEEK).min(1.0) as f32;
        // the seen-set only needs recent replies
        if self.seen.len() > 200_000 {
            self.seen.clear();
        }
        u
    }
}

pub fn spawn() {
    std::thread::spawn(|| {
        let Some(home) = std::env::var_os("USERPROFILE") else { return };
        let dir = PathBuf::from(home).join(".claude").join("projects");
        let mut s = Scanner { offsets: HashMap::new(), seen: HashSet::new(), entries: Vec::new() };
        let mut poll = Poll { next: 0, denied: None };
        loop {
            if !state::paused() {
                poll.step();
                let cutoff = SystemTime::now() - Duration::from_secs(KEEP as u64);
                s.walk(&dir, cutoff);
                let mut u = s.summary();
                apply_limits(&mut u);
                *USAGE.lock().unwrap() = u;
                state::post(state::WM_APP_UPDATE);
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Where `tepe.exe statusline` keeps the limits Claude Code reports.
pub fn limits_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Tepe").join("limitler.json"))
}

/// Picks the newest `limitler.json` across `%APPDATA%\Tepe` and any packaged app copy.
pub fn limits_read_path() -> Option<PathBuf> {
    let real = limits_path()?;
    let mut best: Option<(SystemTime, PathBuf)> = std::fs::metadata(&real)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| (t, real.clone()));
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(rd) = std::fs::read_dir(PathBuf::from(local).join("Packages")) {
            for e in rd.flatten() {
                let p = e.path().join("LocalCache").join("Roaming").join("Tepe").join("limitler.json");
                if let Ok(t) = std::fs::metadata(&p).and_then(|m| m.modified()) {
                    if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
                        best = Some((t, p));
                    }
                }
            }
        }
    }
    Some(best.map_or(real, |(_, p)| p))
}

/// A limit as Claude reports it: percent used (0..100) and reset time (unix seconds).
type Limit = Option<(f64, i64)>;

/// Last good answer of the OAuth usage endpoint: (5-hour, weekly, fetch time).
static OAUTH: Mutex<Option<(Limit, Limit, i64)>> = Mutex::new(None);

/// How long an OAuth answer stays valid.
const OAUTH_FRESH: i64 = 15 * 60;

fn credentials_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".claude").join(".credentials.json"))
}

/// Claude Code's OAuth access token, unless missing or expired.
fn oauth_token() -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(credentials_path()?).ok()?).ok()?;
    let o = &v["claudeAiOauth"];
    if o["expiresAt"].as_f64().is_some_and(|ms| ms <= now_unix() as f64 * 1000.0) {
        return None;
    }
    o["accessToken"].as_str().filter(|t| !t.is_empty()).map(str::to_string)
}

/// ISO 8601 with fractional seconds and offset → unix seconds
fn parse_iso(s: &str) -> Option<i64> {
    let t = parse_ts(s)?;
    let tz = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let off = match tz.as_bytes().first() {
        Some(&(b'+' | b'-')) => {
            let n = |a: usize, b: usize| tz.get(a..b)?.parse::<i64>().ok();
            let o = n(1, 3)? * 3600 + n(4, 6)? * 60;
            if tz.starts_with('-') { -o } else { o }
        }
        _ => 0,
    };
    Some(t - off)
}

/// Asks Anthropic for the exact limits. Err carries the HTTP status (0 = no answer).
fn fetch_oauth_limits() -> Result<(Limit, Limit), u32> {
    let token = oauth_token().ok_or(401u32)?;
    let headers = format!(
        "Authorization: Bearer {token}\r\nanthropic-beta: oauth-2025-04-20\r\nUser-Agent: tepe\r\nAccept: application/json"
    );
    let (status, body) = crate::http::request("GET", "api.anthropic.com", "/api/oauth/usage", &headers, &[]).map_err(|_| 0u32)?;
    if status != 200 {
        return Err(status);
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| 0u32)?;
    let part = |k: &str| -> Limit {
        let p = v[k]["utilization"].as_f64()?;
        Some((p, parse_iso(v[k]["resets_at"].as_str()?)?))
    };
    Ok((part("five_hour"), part("seven_day")))
}

/// Polls the endpoint from the usage thread.
struct Poll {
    next: i64,
    /// credentials mtime when the server last refused the token
    denied: Option<SystemTime>,
}

impl Poll {
    fn step(&mut self) {
        let now = now_unix();
        if now < self.next {
            return;
        }
        let mtime = credentials_path().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if self.denied.is_some() && self.denied == mtime {
            return;
        }
        self.denied = None;
        if oauth_token().is_none() {
            // Claude Code renews its login only while it runs; with the desktop
            // app in use the terminal's login runs out within hours
            renew_login();
            if oauth_token().is_none() {
                return;
            }
        }
        match fetch_oauth_limits() {
            Ok((f, w)) => {
                *OAUTH.lock().unwrap() = Some((f, w, now));
                self.next = now + 180;
            }
            Err(401 | 403) => {
                self.denied = mtime;
                renew_login();
            }
            // no internet yet: try again on the next minute's pass
            Err(_) => self.next = now + if crate::http::offline() { 0 } else { 600 },
        }
    }
}

/// Lets Claude Code renew its own login: `claude -p /usage` is a local
/// command (no message to the model) and refreshes `.credentials.json` on the
/// way. Tepe never touches the tokens itself. At most every 20 minutes.
fn renew_login() {
    use std::os::windows::process::CommandExt;
    static LAST: Mutex<i64> = Mutex::new(i64::MIN / 2);
    {
        let mut last = LAST.lock().unwrap();
        if now_unix() - *last < 20 * 60 {
            return;
        }
        *last = now_unix();
    }
    let Some(home) = std::env::var_os("USERPROFILE") else { return };
    let exe = PathBuf::from(home).join(".local").join("bin").join("claude.exe");
    let mut cmd = if exe.exists() {
        std::process::Command::new(exe)
    } else {
        // npm installs a claude.cmd on PATH
        let mut c = std::process::Command::new("cmd");
        c.args(["/d", "/c", "claude"]);
        c
    };
    let child = cmd
        .args(["-p", "/usage", "--strict-mcp-config"])
        .current_dir(std::env::temp_dir())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn();
    let Ok(mut child) = child else { return };
    for _ in 0..120 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Puts Claude's own limits (OAuth endpoint first, then what Claude Code
/// reported lately) over the estimates.
fn apply_limits(u: &mut Usage) {
    let now = now_unix();
    let (of, ow) = (*OAUTH.lock().unwrap()).filter(|o| now - o.2 < OAUTH_FRESH).map_or((None, None), |o| (o.0, o.1));
    let (mut five, mut week) = (None, None);
    if let Some(v) = limits_read_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        let num = |k: &str| v[k].as_f64();
        let int = |k: &str| v[k].as_i64().or_else(|| v[k].as_f64().map(|f| f as i64));
        five = num("five").zip(int("five_reset"));
        week = num("week").zip(int("week_reset"));
    }
    let (five, week) = (of.or(five), ow.or(week));
    if let Some((p, r)) = five {
        if r > now {
            u.window_pct = (p / 100.0).clamp(0.0, 1.0) as f32;
            u.window_start = Some(r - WINDOW);
            u.exact = true;
        } else {
            // that window is over: a new one starts with the next message
            u.window_pct = 0.0;
            u.window_start = None;
        }
    }
    if let Some((p, r)) = week {
        if r > now {
            u.week_pct = (p / 100.0).clamp(0.0, 1.0) as f32;
            u.week_reset = r;
            u.exact = true;
        }
    }
}

/// Re-reads the limits right after Claude Code reported new ones.
pub fn refresh_limits() {
    let mut u = USAGE.lock().unwrap();
    if u.ready {
        apply_limits(&mut u);
    }
}

/// 1234567 → "1,2M", 85300 → "85K"
pub fn short(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6).replace('.', ",")
    } else if n >= 1000 {
        format!("{}K", n / 1000)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    /// cost units between two UTC times, for calibrating the plan limits
    #[test]
    #[ignore]
    fn dump() {
        let home = std::env::var_os("USERPROFILE").unwrap();
        let dir = std::path::PathBuf::from(home).join(".claude").join("projects");
        let mut s = super::Scanner { offsets: Default::default(), seen: Default::default(), entries: Vec::new() };
        s.walk(&dir, std::time::SystemTime::now() - std::time::Duration::from_secs(super::KEEP as u64));
        let p = |x: &str| super::parse_ts(x).unwrap();
        for (a, b) in [("2026-12-06T23:40:00Z", "2026-12-07T01:34:00Z"), ("2026-12-02T15:00:00Z", "2026-12-07T01:34:00Z")] {
            let (a, b) = (p(a), p(b));
            let (n, t, u) = s.entries.iter().filter(|e| e.0 >= a && e.0 < b).fold((0, 0u64, 0f64), |acc, e| (acc.0 + 1, acc.1 + e.1, acc.2 + e.2));
            println!("msgs {n} tokens {t} units {u:.2}");
        }
        let first = s.entries.iter().filter(|e| e.0 >= p("2026-12-06T21:00:00Z")).map(|e| e.0).min();
        println!("first after 00:00 local: {:?}", first.map(|f| (f - p("2026-12-06T21:00:00Z")) / 60));
    }
    #[test]
    fn ts() {
        assert_eq!(super::parse_ts("1970-01-02T00:00:01.000Z"), Some(86401));
    }
}
