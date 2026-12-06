//! The island's small helpers: a countdown timer for focus sessions, a
//! clipboard history, quick notes and the user's calendar (iCal link).

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

use crate::state::{self, KEY};

const CF_UNICODETEXT: u32 = 13;

// ---- timer ------------------------------------------------------------------

pub struct Timer {
    pub total: Duration,
    /// time left when paused
    left: Duration,
    started: Option<Instant>,
}

pub static TIMER: Mutex<Timer> = Mutex::new(Timer { total: Duration::ZERO, left: Duration::ZERO, started: None });

impl Timer {
    pub fn remaining(&self) -> Duration {
        match self.started {
            Some(s) => self.left.saturating_sub(s.elapsed()),
            None => self.left,
        }
    }
    pub fn running(&self) -> bool {
        self.started.is_some()
    }
    pub fn active(&self) -> bool {
        self.total > Duration::ZERO
    }
}

pub fn timer_start(min: u64) {
    let mut t = TIMER.lock().unwrap();
    t.total = Duration::from_secs(min * 60);
    t.left = t.total;
    t.started = Some(Instant::now());
}

pub fn timer_toggle() {
    let mut t = TIMER.lock().unwrap();
    if !t.active() {
        return;
    }
    match t.started.take() {
        Some(s) => t.left = t.left.saturating_sub(s.elapsed()),
        None => t.started = Some(Instant::now()),
    }
}

pub fn timer_reset() {
    let mut t = TIMER.lock().unwrap();
    t.total = Duration::ZERO;
    t.left = Duration::ZERO;
    t.started = None;
}

/// True once, when a running timer reaches zero.
pub fn timer_finished() -> bool {
    let mut t = TIMER.lock().unwrap();
    if t.running() && t.remaining().is_zero() {
        t.total = Duration::ZERO;
        t.left = Duration::ZERO;
        t.started = None;
        return true;
    }
    false
}

// ---- clipboard history ------------------------------------------------------

/// Newest first; kept in memory only, never written to disk.
pub static CLIPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn watch_clipboard(h: HWND) {
    unsafe {
        let _ = AddClipboardFormatListener(h);
    }
}

fn format_present(name: PCWSTR) -> bool {
    unsafe {
        let f = RegisterClipboardFormatW(name);
        f != 0 && IsClipboardFormatAvailable(f).is_ok()
    }
}

/// WM_CLIPBOARDUPDATE: remember new text.
pub fn on_clipboard(h: HWND) {
    // password managers mark their copies as private
    if format_present(w!("ExcludeClipboardContentFromMonitorProcessing")) || format_present(w!("CanIncludeInClipboardHistory")) {
        return;
    }
    let Some(t) = clipboard_text(h) else { return };
    // a secret calendar link is a key, not something to keep in a list
    if t.trim().is_empty() || looks_like_ical(&t) {
        return;
    }
    let mut c = CLIPS.lock().unwrap();
    c.retain(|x| *x != t);
    c.insert(0, t);
    c.truncate(20);
}

pub fn looks_like_ical(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("https://") || s.starts_with("webcal://"))
        && !s.contains(char::is_whitespace)
        && (s.contains("/ical/") || s.ends_with(".ics") || s.contains("caldav") || s.starts_with("webcal://"))
}

pub fn clipboard_text(h: HWND) -> Option<String> {
    let text = unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return None;
        }
        let mut s = None;
        if let Ok(d) = GetClipboardData(CF_UNICODETEXT) {
            let g = HGLOBAL(d.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 100_000 {
                    n += 1;
                }
                s = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        s
    };
    text
}

pub fn copy(h: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(g);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(g.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

// ---- notes ------------------------------------------------------------------

fn notes_path() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("Tepe");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("notlar.txt"))
}

pub fn notes() -> Vec<String> {
    notes_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

fn save_notes(n: &[String]) {
    if let Some(p) = notes_path() {
        let _ = std::fs::write(p, n.join("\n"));
    }
}

pub fn add_note(text: &str) {
    let t = text.trim().replace(['\r', '\n'], " ");
    if t.is_empty() {
        return;
    }
    let mut n = notes();
    n.insert(0, t);
    save_notes(&n);
    state::post(state::WM_APP_UPDATE);
}

pub fn remove_note(i: usize) {
    let mut n = notes();
    if i < n.len() {
        n.remove(i);
        save_notes(&n);
    }
}

// ---- calendar ---------------------------------------------------------------

#[derive(Clone)]
pub struct Event {
    /// local date as days since 1970-01-01
    pub day: i64,
    /// minutes after midnight, None for all-day events
    pub min: Option<i32>,
    pub title: String,
}

pub static EVENTS: Mutex<Option<Vec<Event>>> = Mutex::new(None);
pub static CAL_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn blob(v: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: v.len() as u32, pbData: v.as_ptr() as *mut u8 }
}

/// The secret iCal address works like a password, so it is kept encrypted.
pub fn set_calendar_url(u: &str) {
    let u = u.trim();
    unsafe {
        if u.is_empty() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"));
            *EVENTS.lock().unwrap() = None;
            return;
        }
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&blob(u.as_bytes()), w!("Tepe"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok() {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), REG_BINARY.0, Some(out.pbData as *const c_void), out.cbData);
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        }
    }
    refresh_calendar();
}

fn calendar_url() -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut size))
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&blob(&buf[..size as usize]), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let s = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).into_owned();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        (!s.is_empty()).then_some(s)
    }
}

pub fn has_calendar() -> bool {
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) == ERROR_SUCCESS
    }
}

static WAKE: Mutex<Option<std::sync::mpsc::Sender<()>>> = Mutex::new(None);

pub fn refresh_calendar() {
    if let Some(tx) = &*WAKE.lock().unwrap() {
        let _ = tx.send(());
    }
}

/// Fetches the calendar every 15 minutes while a link is set.
pub fn spawn_calendar() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *WAKE.lock().unwrap() = Some(tx);
    std::thread::spawn(move || loop {
        if !state::paused() {
            if let Some(url) = calendar_url() {
                let r = fetch(&url);
                match r {
                    Ok(ev) => {
                        *EVENTS.lock().unwrap() = Some(ev);
                        *CAL_ERROR.lock().unwrap() = None;
                    }
                    Err(e) => *CAL_ERROR.lock().unwrap() = Some(e),
                }
                state::post(state::WM_APP_UPDATE);
            }
        }
        if rx.recv_timeout(Duration::from_secs(15 * 60)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
            return;
        }
    });
}

fn fetch(url: &str) -> Result<Vec<Event>, String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://")
        .or(u.strip_prefix("webcal://"))
        .or(u.strip_prefix("http://"))
        .ok_or("Takvim adresi https:// ile başlamalı")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (status, body) = crate::http::request("GET", host, path, "", &[])?;
    if status != 200 {
        return Err(format!("Takvim alınamadı ({status})"));
    }
    if !body.contains("BEGIN:VCALENDAR") {
        return Err("Bu adres bir iCal takvimi değil".into());
    }
    Ok(upcoming(&body))
}

// civil date <-> days since 1970-01-01 (Howard Hinnant's algorithms)
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 0 = Monday
pub fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

pub fn today() -> (i64, i32) {
    let t = unsafe { GetLocalTime() };
    (days_from_civil(t.wYear as i64, t.wMonth as i64, t.wDay as i64), t.wHour as i32 * 60 + t.wMinute as i32)
}

/// Local time minus UTC, in minutes.
fn utc_offset() -> i32 {
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -bias
}

/// "20261207T143000Z", "20261207T143000" or "20261207" → (day, minutes)
fn parse_dt(v: &str) -> Option<(i64, Option<i32>)> {
    let v = v.trim();
    let n = |a: usize, b: usize| v.get(a..b)?.parse::<i64>().ok();
    let day = days_from_civil(n(0, 4)?, n(4, 6)?, n(6, 8)?);
    if v.len() < 15 {
        return Some((day, None));
    }
    let mut min = (n(9, 11)? * 60 + n(11, 13)?) as i32;
    let mut day = day;
    if v.ends_with('Z') {
        min += utc_offset();
        day += min.div_euclid(1440) as i64;
        min = min.rem_euclid(1440);
    }
    Some((day, Some(min)))
}

fn unescape(s: &str) -> String {
    s.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

fn add_months(day: i64, months: i64) -> Option<i64> {
    let (y, m, d) = civil_from_days(day);
    let total = y * 12 + (m - 1) + months;
    let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    // skip months without that day (31st, 29 Feb)
    let next = days_from_civil(ny, nm, d);
    (civil_from_days(next).2 == d).then_some(next)
}

/// Events from today on, for the next week, recurring ones expanded.
fn upcoming(ics: &str) -> Vec<Event> {
    // unfold continuation lines
    let mut lines: Vec<String> = Vec::new();
    for raw in ics.split('\n') {
        let l = raw.trim_end_matches('\r');
        if (l.starts_with(' ') || l.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(&l[1..]);
        } else {
            lines.push(l.to_string());
        }
    }
    let (now_day, now_min) = today();
    let end_day = now_day + 7;
    let mut out = Vec::new();
    let mut start: Option<(i64, Option<i32>)> = None;
    let (mut title, mut rrule, mut skip, mut exdates) = (String::new(), None::<String>, false, Vec::<i64>::new());
    let mut in_ev = false;
    for l in &lines {
        if l == "BEGIN:VEVENT" {
            in_ev = true;
            start = None;
            title.clear();
            rrule = None;
            skip = false;
            exdates.clear();
            continue;
        }
        if !in_ev {
            continue;
        }
        if l == "END:VEVENT" {
            in_ev = false;
            let Some((d0, m0)) = start else { continue };
            if skip {
                continue;
            }
            let t = if title.is_empty() { "(Başlıksız)".to_string() } else { unescape(&title) };
            for d in occurrences(d0, rrule.as_deref(), now_day, end_day) {
                if exdates.contains(&d) {
                    continue;
                }
                let past = d < now_day || (d == now_day && m0.is_some_and(|m| m + 60 < now_min));
                if !past {
                    out.push(Event { day: d, min: m0, title: t.clone() });
                }
            }
            continue;
        }
        let Some((name, value)) = l.split_once(':') else { continue };
        let key = name.split(';').next().unwrap_or("");
        match key {
            "DTSTART" => start = parse_dt(value),
            "SUMMARY" => title = value.to_string(),
            "RRULE" => rrule = Some(value.to_string()),
            "STATUS" if value == "CANCELLED" => skip = true,
            // a moved instance of a series: the series itself still lists it
            "RECURRENCE-ID" => skip = true,
            "EXDATE" => exdates.extend(value.split(',').filter_map(|v| parse_dt(v).map(|x| x.0))),
            _ => {}
        }
    }
    out.sort_by_key(|e| (e.day, e.min.unwrap_or(-1)));
    out.truncate(30);
    out
}

/// Days of a (possibly recurring) event that fall in [from, to].
fn occurrences(d0: i64, rrule: Option<&str>, from: i64, to: i64) -> Vec<i64> {
    let Some(r) = rrule else {
        return if (from..=to).contains(&d0) { vec![d0] } else { Vec::new() };
    };
    let mut freq = "";
    let mut interval = 1i64;
    let mut until = i64::MAX;
    let mut count = i64::MAX;
    let mut byday: Vec<i64> = Vec::new();
    for part in r.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k {
            "FREQ" => freq = v,
            "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
            "UNTIL" => until = parse_dt(v).map_or(i64::MAX, |x| x.0),
            "COUNT" => count = v.parse().unwrap_or(i64::MAX),
            "BYDAY" => {
                for d in v.split(',') {
                    let code = &d[d.len().saturating_sub(2)..];
                    if let Some(i) = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|x| *x == code) {
                        byday.push(i as i64);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut n = 0i64;
    let mut emit = |d: i64, out: &mut Vec<i64>| -> bool {
        if d > until || d > to || n >= count {
            return false;
        }
        n += 1;
        if d >= from {
            out.push(d);
        }
        true
    };
    match freq {
        "DAILY" => {
            let mut d = d0;
            for _ in 0..20000 {
                if !emit(d, &mut out) {
                    break;
                }
                d += interval;
            }
        }
        "WEEKLY" => {
            if byday.is_empty() {
                byday.push(weekday(d0));
            }
            byday.sort();
            let mut monday = d0 - weekday(d0);
            'w: for _ in 0..5000 {
                for &wd in &byday {
                    let d = monday + wd;
                    if d < d0 {
                        continue;
                    }
                    if !emit(d, &mut out) {
                        break 'w;
                    }
                }
                monday += 7 * interval;
            }
        }
        "MONTHLY" | "YEARLY" => {
            let step = if freq == "MONTHLY" { interval } else { 12 * interval };
            for i in 0..2000 {
                let Some(d) = add_months(d0, i * step) else { continue };
                if !emit(d, &mut out) {
                    break;
                }
            }
        }
        _ => {
            if (from..=to).contains(&d0) {
                out.push(d0);
            }
        }
    }
    out
}

// ---- weather ----------------------------------------------------------------
// Open-Meteo (no key). Only the coordinates of the district are sent.

/// Bağcılar, İstanbul
const LAT: &str = "41.039";
const LON: &str = "28.857";

/// (°C, WMO weather code)
pub static WEATHER: Mutex<Option<(f32, u32)>> = Mutex::new(None);

pub fn weather_text() -> Option<String> {
    let (t, code) = (*WEATHER.lock().unwrap())?;
    let sky = match code {
        0 => "Açık",
        1 | 2 => "Parçalı bulutlu",
        3 => "Kapalı",
        45 | 48 => "Sisli",
        51..=57 => "Çisenti",
        61..=67 => "Yağmurlu",
        71..=77 => "Karlı",
        80..=82 => "Sağanak",
        85 | 86 => "Kar sağanağı",
        95..=99 => "Fırtına",
        _ => "",
    };
    Some(format!("{:.0}° {sky}", t).trim().to_string())
}

pub fn spawn_weather() {
    std::thread::spawn(|| loop {
        if !state::paused() {
            let path = format!("/v1/forecast?latitude={LAT}&longitude={LON}&current=temperature_2m,weather_code&timezone=auto");
            if let Ok((200, body)) = crate::http::request("GET", "api.open-meteo.com", &path, "", &[]) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                    let t = v["current"]["temperature_2m"].as_f64();
                    let c = v["current"]["weather_code"].as_u64();
                    if let (Some(t), Some(c)) = (t, c) {
                        *WEATHER.lock().unwrap() = Some((t as f32, c as u32));
                        state::post(state::WM_APP_UPDATE);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(30 * 60));
    });
}