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
}

pub static USAGE: Mutex<Usage> = Mutex::new(Usage {
    ready: false,
    window_start: None,
    window_tokens: 0,
    window_msgs: 0,
    week_tokens: 0,
    week_msgs: 0,
    days: [0; 7],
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
    /// (time, tokens)
    entries: Vec<(i64, u64)>,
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
        self.entries.push((ts, tokens));
    }

    fn summary(&mut self) -> Usage {
        let now = now_unix();
        self.entries.retain(|e| e.0 >= now - KEEP);
        self.entries.sort_by_key(|e| e.0);
        // windows: from the hour of the first message, five hours long
        let mut start: Option<i64> = None;
        for &(ts, _) in &self.entries {
            if start.is_none_or(|s| ts >= s + WINDOW) {
                start = Some(ts - ts.rem_euclid(3600));
            }
        }
        let window_start = start.filter(|s| now < s + WINDOW);
        let mut u = Usage { ready: true, window_start, ..Default::default() };
        let off = extras::utc_offset() as i64 * 60;
        let today = (now + off).div_euclid(86400);
        for &(ts, t) in &self.entries {
            if let Some(s) = window_start {
                if ts >= s {
                    u.window_tokens += t;
                    u.window_msgs += 1;
                }
            }
            let ago = today - (ts + off).div_euclid(86400);
            if (0..7).contains(&ago) {
                u.week_tokens += t;
                u.week_msgs += 1;
                u.days[6 - ago as usize] += t;
            }
        }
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
        loop {
            if !state::paused() {
                let cutoff = SystemTime::now() - Duration::from_secs(KEEP as u64);
                s.walk(&dir, cutoff);
                let u = s.summary();
                *USAGE.lock().unwrap() = u;
                state::post(state::WM_APP_UPDATE);
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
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
    #[test]
    fn ts() {
        assert_eq!(super::parse_ts("1970-01-02T00:00:01.000Z"), Some(86401));
    }
}
