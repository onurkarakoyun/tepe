//! The island's small helpers: a countdown timer for focus sessions, a
//! clipboard history, quick notes and the user's calendar (iCal link).

use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

use crate::state::{self, Cover, KEY};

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

/// A few more minutes on the running (or paused) timer.
pub fn timer_add(min: u64) {
    let mut t = TIMER.lock().unwrap();
    if !t.active() {
        return;
    }
    let more = Duration::from_secs(min * 60);
    t.total += more;
    t.left += more;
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
pub static CLIPS: Mutex<Vec<Clip>> = Mutex::new(Vec::new());

/// When each clip was copied, by its key (see clip_key): for "2 dk" labels.
static CLIP_AT: Mutex<Vec<(u64, Instant)>> = Mutex::new(Vec::new());

fn clip_key(c: &Clip) -> u64 {
    match c {
        Clip::Text(t) => hash(t.as_bytes()) ^ (t.len() as u64).rotate_left(17),
        Clip::Image(i) => i.hash,
    }
}

/// How long ago this clip was copied (None for ones from before Tepe started).
pub fn clip_age(c: &Clip) -> Option<Duration> {
    let k = clip_key(c);
    CLIP_AT.lock().unwrap().iter().find(|x| x.0 == k).map(|x| x.1.elapsed())
}

/// What a copied text looks like: 0 text, 1 color (#22C1A4), 2 link, 3 code.
pub fn clip_kind(t: &str) -> u8 {
    let s = t.trim();
    let hex = s.strip_prefix('#').unwrap_or("");
    if (hex.len() == 6 || hex.len() == 3) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return 1;
    }
    if !s.contains(char::is_whitespace) && (s.starts_with("http://") || s.starts_with("https://") || s.starts_with("www.")) {
        return 2;
    }
    let code_marks = ["{", "}", "();", "=>", "->", "::", "fn ", "const ", "let ", "def ", "import ", "git ", "npm ", "cargo ", "cd ", "$ ", "</"];
    if s.lines().count() > 1 && s.lines().any(|l| l.starts_with("    ") || l.starts_with('\t')) || code_marks.iter().any(|m| s.contains(m)) {
        return 3;
    }
    0
}

#[derive(Clone)]
pub enum Clip {
    Text(String),
    Image(Arc<ClipImage>),
}

pub struct ClipImage {
    pub w: u32,
    pub h: u32,
    /// a small square preview
    pub thumb: Cover,
    /// the CF_DIB bytes, to put it back on the clipboard
    dib: Vec<u8>,
    hash: u64,
}

const CF_DIB: u32 = 8;
/// images are big: keep only a few, and none over this size
/// texts are tiny; this is only a safety net
const MAX_CLIPS: usize = 1000;

/// Memory the pictures may use in all (Settings › İçerik).
fn image_budget() -> usize {
    (state::settings().clip_mb() as usize) << 20
}
const THUMB: usize = 64;

fn hash(b: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64 ^ b.len() as u64;
    for &x in b.iter().step_by(61) {
        h = (h ^ x as u64).wrapping_mul(0x100000001b3);
    }
    h
}

/// Center-cropped square thumbnail of a 24/32-bit DIB.
fn thumbnail(dib: &[u8]) -> Option<(u32, u32, Cover)> {
    let u32_at = |o: usize| dib.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let hdr = u32_at(0)? as usize;
    let w = u32_at(4)? as i32;
    let h = u32_at(8)? as i32;
    let bpp = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]) as usize;
    let comp = u32_at(16)?;
    if w <= 0 || h == 0 || !(bpp == 24 || bpp == 32) || !(comp == 0 || comp == 3) {
        return None;
    }
    let off = hdr + if comp == 3 && hdr == 40 { 12 } else { 0 };
    let (w, ah) = (w as usize, h.unsigned_abs() as usize);
    let stride = (w * bpp).div_ceil(32) * 4;
    if dib.len() < off + stride * ah {
        return None;
    }
    let px = &dib[off..];
    let bytes = bpp / 8;
    // many apps leave alpha at 0 in clipboard bitmaps: then it's opaque
    let alpha = bpp == 32 && (0..ah).step_by((ah / 16).max(1)).any(|y| (0..w).step_by((w / 16).max(1)).any(|x| px[y * stride + x * 4 + 3] != 0));
    let side = w.min(ah);
    let (x0, y0) = ((w - side) / 2, (ah - side) / 2);
    let n = THUMB;
    let mut out = Vec::with_capacity(n * n);
    for ty in 0..n {
        let sy = y0 + ty * side / n;
        let row = if h > 0 { ah - 1 - sy } else { sy };
        for tx in 0..n {
            let sx = x0 + tx * side / n;
            let p = &px[row * stride + sx * bytes..];
            let a = if alpha { p[3] as u32 } else { 255 };
            let pm = |c: u8| c as u32 * a / 255;
            out.push((a << 24) | (pm(p[2]) << 16) | (pm(p[1]) << 8) | pm(p[0]));
        }
    }
    Some((w as u32, ah as u32, Cover { n, px: out, accent: 0xFFFFFF }))
}

fn clipboard_image(h: HWND) -> Option<ClipImage> {
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB).is_err() || OpenClipboard(Some(h)).is_err() {
            return None;
        }
        let mut dib = None;
        if let Ok(d) = GetClipboardData(CF_DIB) {
            let g = HGLOBAL(d.0);
            let size = GlobalSize(g);
            let p = GlobalLock(g) as *const u8;
            if !p.is_null() {
                if size > 0 && size <= image_budget() {
                    dib = Some(std::slice::from_raw_parts(p, size).to_vec());
                }
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        let dib = dib?;
        let (w, hh, thumb) = thumbnail(&dib)?;
        Some(ClipImage { w, h: hh, thumb, hash: hash(&dib), dib })
    }
}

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
    let clip = match clipboard_text(h) {
        Some(t) => {
            // a secret calendar link is a key, not something to keep in a list
            if t.trim().is_empty() || looks_like_ical(&t) {
                return;
            }
            Clip::Text(t)
        }
        None => match clipboard_image(h) {
            Some(img) => Clip::Image(Arc::new(img)),
            None => return,
        },
    };
    let mut c = CLIPS.lock().unwrap();
    c.retain(|x| match (x, &clip) {
        (Clip::Text(a), Clip::Text(b)) => a != b,
        (Clip::Image(a), Clip::Image(b)) => a.hash != b.hash,
        _ => true,
    });
    {
        let k = clip_key(&clip);
        let mut at = CLIP_AT.lock().unwrap();
        at.retain(|x| x.0 != k);
        at.insert(0, (k, Instant::now()));
        at.truncate(MAX_CLIPS);
    }
    c.insert(0, clip);
    c.truncate(MAX_CLIPS);
    // drop the oldest pictures once they use more than the budget
    let budget = image_budget();
    let mut used = 0;
    c.retain(|x| match x {
        Clip::Image(img) => {
            used += img.dib.len();
            used <= budget
        }
        _ => true,
    });
}

pub fn remove_clip(i: usize) {
    let mut c = CLIPS.lock().unwrap();
    if i < c.len() {
        c.remove(i);
    }
}

pub fn clear_clips() {
    CLIPS.lock().unwrap().clear();
}

/// Puts a remembered text or picture back on the clipboard.
pub fn copy_clip(h: HWND, clip: &Clip) {
    match clip {
        Clip::Text(t) => copy(h, t),
        Clip::Image(img) => unsafe {
            if OpenClipboard(Some(h)).is_err() {
                return;
            }
            let _ = EmptyClipboard();
            if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, img.dib.len()) {
                let p = GlobalLock(g) as *mut u8;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(img.dib.as_ptr(), p, img.dib.len());
                    let _ = GlobalUnlock(g);
                    let _ = SetClipboardData(CF_DIB, Some(HANDLE(g.0)));
                }
            }
            let _ = CloseClipboard();
        },
    }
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
    /// which linked calendar it came from (for its color)
    pub cal: usize,
}

pub static EVENTS: Mutex<Option<Vec<Event>>> = Mutex::new(None);
pub static CAL_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Per linked calendar: its name (X-WR-CALNAME) or why it failed.
pub static CAL_INFO: Mutex<Vec<Result<String, String>>> = Mutex::new(Vec::new());

/// Google's public calendar of Turkish holidays: no secret, anyone can add it.
pub const HOLIDAYS_TR: &str = "https://calendar.google.com/calendar/ical/tr.turkish%23holiday%40group.v.calendar.google.com/public/basic.ics";

pub const CAL_COLORS: [u32; 6] = [0xF7B08C, 0x8AB4F8, 0x81C995, 0xF28B82, 0xFDD663, 0xC58AF9];

fn blob(v: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: v.len() as u32, pbData: v.as_ptr() as *mut u8 }
}

/// Secret iCal addresses work like passwords, so the list is kept encrypted
/// (one address per line).
fn save_urls(urls: &[String]) {
    unsafe {
        if urls.is_empty() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"));
            *EVENTS.lock().unwrap() = None;
            *CAL_ERROR.lock().unwrap() = None;
            CAL_INFO.lock().unwrap().clear();
            return;
        }
        let joined = urls.join("\n");
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&blob(joined.as_bytes()), w!("Tepe"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok() {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), REG_BINARY.0, Some(out.pbData as *const c_void), out.cbData);
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        }
    }
    refresh_calendar();
}

pub fn calendar_urls() -> Vec<String> {
    calendar_url().map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// Adds one more calendar (an empty string removes them all).
pub fn set_calendar_url(u: &str) {
    let u = u.trim().replace("webcal://", "https://");
    if u.is_empty() {
        save_urls(&[]);
        return;
    }
    let mut urls = calendar_urls();
    if !urls.contains(&u) {
        urls.push(u);
    }
    save_urls(&urls);
}

pub fn remove_calendar(i: usize) {
    let mut urls = calendar_urls();
    if i < urls.len() {
        urls.remove(i);
        CAL_INFO.lock().unwrap().clear();
        save_urls(&urls);
    }
}

pub fn has_holidays() -> bool {
    calendar_urls().iter().any(|u| u == HOLIDAYS_TR)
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

fn local_ics_path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("Tepe").join("takvim.ics"))
}

fn local_ics() -> Option<String> {
    let s = std::fs::read_to_string(local_ics_path()?).ok()?;
    s.contains("BEGIN:VCALENDAR").then_some(s)
}

pub fn has_calendar() -> bool {
    let reg = unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, KEY, w!("CalendarUrl"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) == ERROR_SUCCESS
    };
    reg || local_ics_path().is_some_and(|p| p.exists())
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
    crate::http::when_online(refresh_calendar);
    std::thread::spawn(move || loop {
        if !state::paused() {
            let urls = calendar_urls();
            let local = local_ics();
            if !urls.is_empty() || local.is_some() {
                let mut all = Vec::new();
                let mut info = Vec::new();
                for (i, url) in urls.iter().enumerate() {
                    match fetch(url) {
                        Ok((mut ev, name)) => {
                            ev.iter_mut().for_each(|e| e.cal = i);
                            all.extend(ev);
                            info.push(Ok(name.unwrap_or_else(|| format!("Takvim {}", i + 1))));
                        }
                        Err(e) => info.push(Err(e)),
                    }
                }
                if let Some(ics) = &local {
                    let mut ev = upcoming(ics);
                    ev.iter_mut().for_each(|e| e.cal = urls.len());
                    all.extend(ev);
                }
                all.sort_by_key(|e| (e.day, e.min.unwrap_or(-1)));
                all.truncate(3000);
                // one broken link shouldn't hide the others
                let first_err = info.iter().find_map(|r| r.as_ref().err().cloned());
                let ok = info.iter().any(|r| r.is_ok()) || local.is_some();
                // offline: keep what was fetched before rather than an empty agenda
                let mut events = EVENTS.lock().unwrap();
                if ok || events.is_none() {
                    *events = Some(all);
                }
                drop(events);
                *CAL_ERROR.lock().unwrap() = if ok { None } else { first_err };
                *CAL_INFO.lock().unwrap() = info;
                state::post(state::WM_APP_UPDATE);
            }
        }
        if rx.recv_timeout(Duration::from_secs(15 * 60)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
            return;
        }
    });
}

fn fetch(url: &str) -> Result<(Vec<Event>, Option<String>), String> {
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
    let name = body
        .lines()
        .find_map(|l| l.strip_prefix("X-WR-CALNAME:"))
        .map(|n| unescape(n.trim()))
        .filter(|n| !n.is_empty());
    Ok((upcoming(&body), name))
}

// civil date <-> days since 1970-01-01 (Howard Hinnant's algorithms)
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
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
pub fn utc_offset() -> i32 {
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
    // the month view can go back a month and ahead a few
    let (y, m, _) = civil_from_days(now_day);
    let from_day = add_months(days_from_civil(y, m, 1), -1).unwrap_or(now_day - 31);
    let end_day = now_day + 125;
    let _ = now_min;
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
            for d in occurrences(d0, rrule.as_deref(), from_day, end_day) {
                if exdates.contains(&d) {
                    continue;
                }
                out.push(Event { day: d, min: m0, title: t.clone(), cal: 0 });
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
    out.truncate(1500);
    out
}

/// The next event that hasn't started yet (or started within the hour).
pub fn next_event() -> Option<Event> {
    let (today, now) = today();
    EVENTS.lock().unwrap().as_ref()?.iter().find(|e| e.day > today || (e.day == today && e.min.is_none_or(|m| m + 60 >= now))).cloned()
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

#[derive(Clone, Default)]
pub struct Weather {
    pub temp: f32,
    pub code: u32,
    pub feels: f32,
    pub humidity: f32,
    /// km/h
    pub wind: f32,
    pub uv: f32,
    pub is_day: bool,
    /// local minutes after midnight
    pub sunrise: i32,
    pub sunset: i32,
    /// the next 24 hours: (hour, °C, code, rain chance %)
    pub hourly: Vec<(i32, f32, u32, u32)>,
    /// seven days: (day since 1970, max, min, code, rain chance %)
    pub daily: Vec<(i64, f32, f32, u32, u32)>,
}

pub static WEATHER: Mutex<Option<Weather>> = Mutex::new(None);

pub fn weather() -> Option<Weather> {
    WEATHER.lock().unwrap().clone()
}

pub fn sky(code: u32) -> &'static str {
    if crate::i18n::en() {
        return match code {
            0 => "Clear",
            1 | 2 => "Partly cloudy",
            3 => "Overcast",
            45 | 48 => "Foggy",
            51..=57 => "Drizzle",
            61..=67 => "Rain",
            71..=77 => "Snow",
            80..=82 => "Showers",
            85 | 86 => "Snow showers",
            95..=99 => "Thunderstorm",
            _ => "",
        };
    }
    match code {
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
    }
}

pub fn weather_text() -> Option<String> {
    let w = WEATHER.lock().unwrap().clone()?;
    Some(format!("{:.0}° {}", w.temp, sky(w.code)).trim().to_string())
}

fn parse_weather(v: &serde_json::Value) -> Option<Weather> {
    let c = &v["current"];
    let f = |x: &serde_json::Value| x.as_f64().unwrap_or(0.0) as f32;
    let hm = |s: &str| s.get(11..13).and_then(|h| h.parse::<i32>().ok()).unwrap_or(0) * 60 + s.get(14..16).and_then(|m| m.parse::<i32>().ok()).unwrap_or(0);
    let now = c["time"].as_str()?.get(..13)?.to_string();
    let h = &v["hourly"];
    let times = h["time"].as_array()?;
    let from = times.iter().position(|x| x.as_str().is_some_and(|s| s.get(..13).is_some_and(|p| p >= now.as_str()))).unwrap_or(0);
    let hourly = (from..(from + 24).min(times.len()))
        .map(|i| {
            let hr = times[i].as_str().and_then(|s| s.get(11..13)).and_then(|s| s.parse().ok()).unwrap_or(0);
            (hr, f(&h["temperature_2m"][i]), h["weather_code"][i].as_u64().unwrap_or(0) as u32, h["precipitation_probability"][i].as_u64().unwrap_or(0) as u32)
        })
        .collect();
    let d = &v["daily"];
    let daily = d["time"]
        .as_array()?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let s = x.as_str().unwrap_or("");
            let n = |a: usize, b: usize| s.get(a..b).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            (days_from_civil(n(0, 4), n(5, 7), n(8, 10)), f(&d["temperature_2m_max"][i]), f(&d["temperature_2m_min"][i]), d["weather_code"][i].as_u64().unwrap_or(0) as u32, d["precipitation_probability_max"][i].as_u64().unwrap_or(0) as u32)
        })
        .collect();
    Some(Weather {
        temp: f(&c["temperature_2m"]),
        code: c["weather_code"].as_u64()? as u32,
        feels: f(&c["apparent_temperature"]),
        humidity: f(&c["relative_humidity_2m"]),
        wind: f(&c["wind_speed_10m"]),
        uv: f(&c["uv_index"]),
        is_day: c["is_day"].as_u64() == Some(1),
        sunrise: hm(d["sunrise"][0].as_str().unwrap_or("")),
        sunset: hm(d["sunset"][0].as_str().unwrap_or("")),
        hourly,
        daily,
    })
}

static WEATHER_WAKE: Mutex<Option<std::sync::mpsc::Sender<()>>> = Mutex::new(None);

/// Fetches the weather again now (the connection came back).
pub fn refresh_weather() {
    if let Some(tx) = &*WEATHER_WAKE.lock().unwrap() {
        let _ = tx.send(());
    }
}

pub fn spawn_weather() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *WEATHER_WAKE.lock().unwrap() = Some(tx);
    crate::http::when_online(refresh_weather);
    std::thread::spawn(move || loop {
        if !state::paused() {
            let path = format!(
                "/v1/forecast?latitude={LAT}&longitude={LON}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day,uv_index&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset&timezone=auto&forecast_days=7"
            );
            if let Ok((200, body)) = crate::http::request("GET", "api.open-meteo.com", &path, "", &[]) {
                if let Some(w) = serde_json::from_str::<serde_json::Value>(&body).ok().as_ref().and_then(parse_weather) {
                    *WEATHER.lock().unwrap() = Some(w);
                    state::post(state::WM_APP_UPDATE);
                }
            }
        }
        if rx.recv_timeout(Duration::from_secs(20 * 60)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
            return;
        }
    });
}
