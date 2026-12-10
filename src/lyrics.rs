//! Time-synced lyrics from lrclib.net (free, no key). Only the title, artist
//! and length of the current song are sent.

use std::sync::Mutex;

use serde_json::Value;

use crate::http;
use crate::state::{self, Media};

#[derive(Default)]
struct Lyr {
    key: String,
    /// (start in 100 ns ticks, line)
    lines: Vec<(i64, String)>,
}

static LYR: Mutex<Lyr> = Mutex::new(Lyr { key: String::new(), lines: Vec::new() });

fn key(m: &Media) -> String {
    format!("{}\u{1}{}", m.title, m.artist)
}

/// Looks the playing song up again (the connection came back).
pub fn retry() {
    let mut l = LYR.lock().unwrap();
    if l.lines.is_empty() {
        l.key.clear();
    }
}

/// Starts a lookup when the song changed.
pub fn track(m: &Media) {
    let k = key(m);
    {
        let mut l = LYR.lock().unwrap();
        if l.key == k {
            return;
        }
        l.key = k.clone();
        l.lines.clear();
    }
    let (title, artist, secs) = (m.title.clone(), m.artist.clone(), m.end / 10_000_000);
    std::thread::spawn(move || {
        let lines = fetch(&title, &artist, secs).unwrap_or_default();
        let mut l = LYR.lock().unwrap();
        if l.key == k && !lines.is_empty() {
            l.lines = lines;
            drop(l);
            state::post(state::WM_APP_UPDATE);
        }
    });
}

fn parse(synced: &str) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    for line in synced.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let tag = &r[..end];
            rest = &r[end + 1..];
            let mut p = tag.split(':');
            let (Some(mm), Some(ss)) = (p.next(), p.next()) else { continue };
            if let (Ok(m), Ok(s)) = (mm.parse::<i64>(), ss.parse::<f64>()) {
                stamps.push(m * 600_000_000 + (s * 10_000_000.0) as i64);
            }
        }
        for t in stamps {
            out.push((t, rest.trim().to_string()));
        }
    }
    out.sort_by_key(|l| l.0);
    out
}

fn synced_of(v: &Value) -> Option<Vec<(i64, String)>> {
    let s = v.get("syncedLyrics")?.as_str()?;
    let l = parse(s);
    (!l.is_empty()).then_some(l)
}

fn fetch(title: &str, artist: &str, secs: i64) -> Option<Vec<(i64, String)>> {
    // browser tabs often say "Artist - Song (Official Video)"
    let clean: String = title.split(['(', '[']).next().unwrap_or(title).trim().to_string();
    if !artist.trim().is_empty() {
        let mut path = format!("/api/get?track_name={}&artist_name={}", http::enc(&clean), http::enc(artist));
        if secs > 0 {
            path.push_str(&format!("&duration={secs}"));
        }
        if let Ok((200, body)) = http::request("GET", "lrclib.net", &path, "", &[]) {
            if let Some(l) = serde_json::from_str::<Value>(&body).ok().as_ref().and_then(synced_of) {
                return Some(l);
            }
        }
    }
    let q = format!("{} {}", artist, clean.replace(" - ", " "));
    let (status, body) = http::request("GET", "lrclib.net", &format!("/api/search?q={}", http::enc(q.trim())), "", &[]).ok()?;
    if status != 200 {
        return None;
    }
    let v: Value = serde_json::from_str(&body).ok()?;
    v.as_array()?.iter().find_map(synced_of)
}

/// The line being sung at `pos` and the one after it.
pub fn at(pos: i64) -> Option<(String, String)> {
    let l = LYR.lock().unwrap();
    if l.lines.is_empty() {
        return None;
    }
    let i = l.lines.iter().rposition(|(t, _)| *t <= pos + 3_000_000);
    let cur = i.map(|i| l.lines[i].1.clone()).unwrap_or_default();
    let next = l.lines.get(i.map_or(0, |i| i + 1)).map(|x| x.1.clone()).unwrap_or_default();
    Some((if cur.is_empty() { "♪".into() } else { cur }, next))
}
