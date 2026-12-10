//! State shared between threads, settings stored in HKCU, and small helpers.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::battery::Battery;
use crate::media::Cmd;

pub const WM_APP_UPDATE: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_OPEN: u32 = WM_APP + 3;
pub const WM_APP_GEMINI: u32 = WM_APP + 4;
pub const WM_APP_SYS: u32 = WM_APP + 5;
pub const WM_APP_AUDIO: u32 = WM_APP + 7;
/// a newer copy is being installed: close
pub const WM_APP_QUIT: u32 = WM_APP + 8;
/// Cam: a new copy of the screen under the island is ready
pub const WM_APP_GLASS: u32 = WM_APP + 9;
/// files are dragged over the island: wparam 1 in, 0 out, 2 dropped
pub const WM_APP_DRAG: u32 = WM_APP + 10;
/// the next frame of the open / close move, right after the screen's refresh
pub const WM_APP_ANIM: u32 = WM_APP + 11;
/// Claude asks for a permission (or a prompt went away): show / hide it
pub const WM_APP_PERMIT: u32 = WM_APP + 12;

/// The app's name, and its little character's.
pub const APP: &str = "Tepe";
pub const BUDDY: &str = "Nova";

/// True while a game or other fullscreen app runs: we hide and stop working.
pub static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}

/// Square album art, premultiplied BGRA, `n`×`n`.
pub struct Cover {
    pub n: usize,
    pub px: Vec<u32>,
    pub accent: u32,
}

#[derive(Clone, PartialEq, Default)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// timeline in 100 ns ticks; `updated` is a FILETIME (0 = unknown)
    pub pos: i64,
    pub end: i64,
    pub updated: i64,
    /// the player's app id (Spotify.exe, MSEdge, ...) to find its volume
    pub app: String,
}

pub struct State {
    pub media: Option<Media>,
    pub cover: Option<Arc<Cover>>,
    pub batteries: Vec<Battery>,
}

pub static STATE: Mutex<State> = Mutex::new(State { media: None, cover: None, batteries: Vec::new() });
pub static OVERLAY: AtomicIsize = AtomicIsize::new(0);
pub static ISLAND: AtomicIsize = AtomicIsize::new(0);
pub static MEDIA_TX: OnceLock<Sender<Cmd>> = OnceLock::new();
pub static BATT_TX: OnceLock<Sender<()>> = OnceLock::new();

pub fn overlay() -> HWND {
    HWND(OVERLAY.load(Ordering::Relaxed) as *mut c_void)
}

pub fn island() -> HWND {
    HWND(ISLAND.load(Ordering::Relaxed) as *mut c_void)
}

pub fn post(msg: u32) {
    let h = overlay();
    if !h.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn set_media(m: Option<Media>) {
    let mut s = STATE.lock().unwrap();
    if s.media != m {
        s.media = m;
        drop(s);
        post(WM_APP_UPDATE);
    }
}

pub fn set_cover(c: Option<Arc<Cover>>) {
    STATE.lock().unwrap().cover = c;
    post(WM_APP_UPDATE);
}

pub fn set_batteries(b: Vec<Battery>) {
    let mut s = STATE.lock().unwrap();
    if s.batteries != b {
        s.batteries = b;
        drop(s);
        post(WM_APP_UPDATE);
    }
}

pub fn media_cmd(c: Cmd) {
    if let Some(tx) = MEDIA_TX.get() {
        let _ = tx.send(c);
    }
}

pub fn refresh_batteries() {
    if let Some(tx) = BATT_TX.get() {
        let _ = tx.send(());
    }
}

// ---- registry ---------------------------------------------------------------

/// `TEPE_PERF=<file>`: every 5 s, how many frames and glass copies were made
/// and how long they took, written to that file (for "it stutters here").
pub mod perf {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// (name, count, total, max)
    static ACC: Mutex<(Option<Instant>, Vec<(&'static str, u32, Duration, Duration)>)> = Mutex::new((None, Vec::new()));
    pub const ISLAND: &str = "ada";
    pub const STRIP: &str = "şerit";
    pub const GLASS: &str = "cam";

    fn path() -> Option<&'static str> {
        static P: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        P.get_or_init(|| std::env::var("TEPE_PERF").ok()).as_deref()
    }

    /// Times `f` under `name` (when TEPE_PERF is set).
    pub fn time<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
        let Some(path) = path() else { return f() };
        let t = Instant::now();
        let r = f();
        let d = t.elapsed();
        let mut a = ACC.lock().unwrap();
        let since = *a.0.get_or_insert_with(Instant::now);
        match a.1.iter_mut().find(|e| e.0 == name) {
            Some(e) => {
                e.1 += 1;
                e.2 += d;
                e.3 = e.3.max(d);
            }
            None => a.1.push((name, 1, d, d)),
        }
        if since.elapsed() >= Duration::from_secs(5) {
            let secs = since.elapsed().as_secs_f32();
            let mut line = String::new();
            for (name, n, tot, max) in &a.1 {
                let avg = tot.as_secs_f32() * 1000.0 / *n as f32;
                line += &format!("{name}: {:.1}/sn ort {avg:.1} ms en çok {:.1} ms   ", *n as f32 / secs, max.as_secs_f32() * 1000.0);
            }
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{}", line.trim_end());
            }
            *a = (Some(Instant::now()), Vec::new());
        }
        r
    }
}

pub const KEY: PCWSTR = w!("Software\\Tepe");
const OLD_KEY: PCWSTR = w!("Software\\Seritbar");

/// Brings settings and autostart over from the app's old name (Seritbar).
pub fn migrate() {
    unsafe {
        let mut probe = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_READ, &mut probe) == ERROR_SUCCESS {
            let _ = RegCloseKey(probe);
        } else if RegOpenKeyExW(HKEY_CURRENT_USER, OLD_KEY, None, KEY_READ, &mut probe) == ERROR_SUCCESS {
            let mut new = HKEY::default();
            if RegCreateKeyExW(HKEY_CURRENT_USER, KEY, None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_ALL_ACCESS, None, &mut new, None)
                == ERROR_SUCCESS
            {
                let _ = RegCopyTreeW(probe, PCWSTR::null(), new);
                let _ = RegCloseKey(new);
            }
            let _ = RegCloseKey(probe);
        }
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Seritbar"), RRF_RT_REG_SZ, None, None, Some(&mut size)) == ERROR_SUCCESS {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Seritbar"));
            set_autostart(true);
        }
    }
}
/// Settings handed over in %APPDATA%\Tepe\ayarlar-aktar.json are written to
/// the registry once, then the file is removed. A copy of Tepe started from a
/// packaged (MSIX) app writes its registry into that app's private hive; this
/// is how those settings reach the real one.
/// Format: {"Name": {"t": "dword"|"sz"|"bin", "v": number | text | hex}}
pub fn import_pending() {
    // %APPDATA%\Tepe, or where a packaged app's copy of AppData put it
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("APPDATA") {
        paths.push(std::path::PathBuf::from(d).join("Tepe").join("ayarlar-aktar.json"));
    }
    if let Some(d) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(rd) = std::fs::read_dir(std::path::PathBuf::from(d).join("Packages")) {
            for e in rd.flatten() {
                paths.push(e.path().join("LocalCache").join("Roaming").join("Tepe").join("ayarlar-aktar.json"));
            }
        }
    }
    for p in paths {
        import_file(&p);
    }
}

fn import_file(path: &std::path::Path) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    for (name, v) in &map {
        let wname: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let pname = PCWSTR(wname.as_ptr());
        let (kind, data): (REG_VALUE_TYPE, Vec<u8>) = match (v["t"].as_str(), &v["v"]) {
            (Some("dword"), x) => match x.as_u64() {
                Some(n) => (REG_DWORD, (n as u32).to_le_bytes().to_vec()),
                None => continue,
            },
            (Some("sz"), x) => match x.as_str() {
                Some(s) => (REG_SZ, s.encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect()),
                None => continue,
            },
            (Some("bin"), x) => match x.as_str() {
                Some(h) if h.len() % 2 == 0 => {
                    let b: Option<Vec<u8>> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect();
                    match b {
                        Some(b) => (REG_BINARY, b),
                        None => continue,
                    }
                }
                _ => continue,
            },
            _ => continue,
        };
        unsafe {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, pname, kind.0, Some(data.as_ptr() as *const c_void), data.len() as u32);
        }
    }
    let _ = std::fs::remove_file(path);
}

/// Pulls todos, notes, and calendar written into a packaged (MSIX) app's
/// redirected AppData copy back into the real `%APPDATA%\Tepe` folder.
pub fn pull_package_copies() {
    // inside a package its copy *is* what this Tepe sees as AppData
    if in_package() {
        return;
    }
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    let real = std::path::PathBuf::from(appdata).join("Tepe");
    let _ = std::fs::create_dir_all(&real);
    let Ok(rd) = std::fs::read_dir(std::path::PathBuf::from(local).join("Packages")) else { return };
    let pkgs: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path().join("LocalCache").join("Roaming").join("Tepe")).filter(|p| p.is_dir()).collect();
    if redirected() {
        return;
    }
    for pkg in pkgs {
        if pkg == real {
            continue;
        }
        let pkg_todo = pkg.join("yapilacaklar.json");
        if let Ok(pkg_text) = std::fs::read_to_string(&pkg_todo) {
            if let Ok(serde_json::Value::Array(pkg_arr)) = serde_json::from_str::<serde_json::Value>(&pkg_text) {
                let real_todo = real.join("yapilacaklar.json");
                // a real list that can't be read is left alone, not replaced
                let mut real_arr = match std::fs::read_to_string(&real_todo) {
                    Err(_) => Vec::new(),
                    Ok(s) => match serde_json::from_str::<serde_json::Value>(&s) {
                        Ok(serde_json::Value::Array(a)) => a,
                        _ => continue,
                    },
                };
                let mut changed = false;
                for item in pkg_arr {
                    if let Some(existing) = real_arr.iter_mut().find(|r| {
                        r["text"] == item["text"] && r["due"] == item["due"] && r["time"] == item["time"]
                    }) {
                        if item["done"].as_bool() == Some(true) && existing["done"].as_bool() != Some(true) {
                            existing["done"] = serde_json::Value::Bool(true);
                            changed = true;
                        }
                    } else {
                        real_arr.push(item);
                        changed = true;
                    }
                }
                if changed {
                    if let Ok(json) = serde_json::to_string_pretty(&real_arr) {
                        let tmp = real.join("yapilacaklar.json.tmp");
                        if std::fs::write(&tmp, json).is_ok() {
                            let _ = std::fs::rename(&tmp, &real_todo);
                        }
                    }
                }
                let done_path = pkg.join("yapilacaklar.json.aktarildi");
                let _ = std::fs::remove_file(&done_path);
                let _ = std::fs::rename(&pkg_todo, &done_path);
            }
        }
        let pkg_notes = pkg.join("notlar.txt");
        if let Ok(pkg_text) = std::fs::read_to_string(&pkg_notes) {
            if !pkg_text.trim().is_empty() {
                let real_notes = real.join("notlar.txt");
                let real_text = std::fs::read_to_string(&real_notes).unwrap_or_default();
                if real_text.trim().is_empty() {
                    let _ = std::fs::write(&real_notes, &pkg_text);
                } else if !real_text.contains(&pkg_text) {
                    let _ = std::fs::write(&real_notes, format!("{real_text}\n{pkg_text}"));
                }
                let done_notes = pkg.join("notlar.txt.aktarildi");
                let _ = std::fs::remove_file(&done_notes);
                let _ = std::fs::rename(&pkg_notes, &done_notes);
            }
        }
        let pkg_ics = pkg.join("takvim.ics");
        if let Ok(pkg_md) = std::fs::metadata(&pkg_ics) {
            let real_ics = real.join("takvim.ics");
            let should_copy = match std::fs::metadata(&real_ics).and_then(|m| m.modified()) {
                Ok(real_t) => pkg_md.modified().is_ok_and(|pkg_t| pkg_t > real_t),
                Err(_) => true,
            };
            if should_copy {
                let _ = std::fs::copy(&pkg_ics, &real_ics);
            }
            let _ = std::fs::remove_file(&pkg_ics);
        }
    }
}

/// True inside a packaged (MSIX) app's container, where the registry and
/// AppData are a private copy that the normal Tepe never sees.
pub fn in_package() -> bool {
    let mut len = 0u32;
    // ERROR_INSUFFICIENT_BUFFER: there is a package name to give
    unsafe { windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName(&mut len, None) == ERROR_INSUFFICIENT_BUFFER }
}

/// True when this Tepe's AppData is quietly redirected into a packaged app's
/// copy (started from such an app, even without a package identity): a file
/// written to %APPDATA%\Tepe then shows up in one of those copies.
pub fn redirected() -> bool {
    let (Some(appdata), Some(local)) = (std::env::var_os("APPDATA"), std::env::var_os("LOCALAPPDATA")) else { return false };
    let real = std::path::PathBuf::from(appdata).join("Tepe");
    let _ = std::fs::create_dir_all(&real);
    let probe = format!(".yoklama-{}", std::process::id());
    if std::fs::write(real.join(&probe), b"").is_err() {
        return false;
    }
    let found = std::fs::read_dir(std::path::PathBuf::from(local).join("Packages"))
        .map(|rd| rd.flatten().any(|e| e.path().join("LocalCache").join("Roaming").join("Tepe").join(&probe).exists()))
        .unwrap_or(false);
    let _ = std::fs::remove_file(real.join(&probe));
    found
}

/// Starts the logon task (outside any container); true when it ran.
pub fn run_task() -> bool {
    schtasks(&["/Run", "/TN", "Tepe"])
}

const RUN_KEY: PCWSTR =w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn reg_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    (r == ERROR_SUCCESS).then_some(v)
}

pub fn set_reg_dword(key: PCWSTR, name: PCWSTR, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&v as *const u32 as *const c_void), 4);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Settings {
    /// 0: strip on the taskbar, 1: island at the top, 2: both
    pub mode: u32,
    /// taskbar strip next to the clock (true) or at the taskbar's left end
    pub bottom_right: bool,
    pub cover: bool,
    pub batteries: bool,
    /// island grows on hover to show tabs
    pub expand: bool,
    pub low_alert: bool,
    /// notify when Claude Code finishes or asks for permission
    pub claude_alert: bool,
    /// time-synced lyrics from lrclib.net in the island
    pub lyrics: bool,
    /// hide and pause while a game or fullscreen app runs
    pub game_hide: bool,
    /// 0: from the album art, 1: Windows accent, 2..: ACCENTS
    pub accent: u32,
    /// island size: 0 small, 1 normal, 2 large
    pub size: u32,
    /// little idle animations of the eyes
    pub gestures: bool,
    /// memory for pictures in the clipboard history: index into CLIP_MB
    pub clip_mem: u32,
    /// 0: the main screen, n: the n-th screen in Windows' order
    pub monitor: u32,
    /// followed football leagues, one bit per football::LEAGUES entry
    pub leagues: u32,
    /// Araçlar tiles taken off the island, one bit per tools::TOOL_NAMES entry
    pub tools_hidden: u32,
    /// tab bar entries taken away, one bit per overlay::TABS entry
    pub tabs_hidden: u32,
    /// Genel's cards: two bits each (0 off, 1 half, 2 full) per overlay::HOME_WIDGETS entry
    pub home_sizes: u32,
    /// Araçlar tiles per row: 3, 4 or 5
    pub tool_cols: u32,
    /// the order of Genel's cards and of the Araçlar tiles, one nibble each (see order())
    pub home_order: u64,
    pub tool_order: u64,
    /// notify every goal in those leagues, not only the favourite teams'
    pub all_goals: bool,
    /// Tepe's own taskbar in place of Windows' one
    pub custom_bar: bool,
    /// interface language: 0 Türkçe, 1 English
    pub lang: u32,
    /// the island's look: 0 classic (Nova's column, glass cards), 1 new (black, dials)
    pub style: u32,
}

pub const CLIP_MB: [u32; 4] = [100, 250, 500, 1000];

pub const ACCENTS: [u32; 4] = [0xF7B08C, 0x8AB4F8, 0x81C995, 0xF48FB1];

impl Settings {
    /// The island's accent color, given the album art's one.
    pub fn accent_color(&self, cover: Option<u32>) -> u32 {
        match self.accent {
            0 => cover.unwrap_or_else(accent),
            1 => accent(),
            n => ACCENTS[(n as usize - 2).min(ACCENTS.len() - 1)],
        }
    }
    pub fn clip_mb(&self) -> u32 {
        CLIP_MB[(self.clip_mem as usize).min(CLIP_MB.len() - 1)]
    }
    pub fn scale(&self) -> u32 {
        [88, 100, 115][self.size.min(2) as usize]
    }
}

impl Settings {
    /// the new look of the island
    pub fn neo(&self) -> bool {
        self.style >= 1
    }
    /// the new look on frosted glass: what is behind shows through, blurred
    pub fn glass(&self) -> bool {
        self.style == 2
    }
    pub fn strip(&self) -> bool {
        self.mode != 1
    }
    pub fn island(&self) -> bool {
        self.mode != 0
    }
}

/// The Gemini API key of older versions: not used any more, so not kept.
pub fn forget_gemini_key() {
    unsafe {
        for n in [w!("GeminiKey"), w!("AiDay"), w!("AiReq"), w!("AiTok"), w!("Wake"), w!("Speak")] {
            let _ = windows::Win32::System::Registry::RegDeleteKeyValueW(windows::Win32::System::Registry::HKEY_CURRENT_USER, KEY, n);
        }
    }
}

pub fn settings() -> Settings {
    let g = |n: PCWSTR, d: bool| reg_dword(KEY, n).map(|v| v != 0).unwrap_or(d);
    // older versions stored only Top (0/1)
    let mode = reg_dword(KEY, w!("Mode")).unwrap_or_else(|| reg_dword(KEY, w!("Top")).unwrap_or(0).min(1)).min(2);
    Settings {
        mode,
        bottom_right: g(w!("Position"), true),
        cover: g(w!("Cover"), true),
        batteries: g(w!("Batteries"), true),
        expand: g(w!("Expand"), true),
        low_alert: g(w!("LowAlert"), true),
        claude_alert: g(w!("ClaudeAlert"), true),
        lyrics: g(w!("Lyrics"), true),
        game_hide: g(w!("GameHide"), true),
        accent: reg_dword(KEY, w!("Accent")).unwrap_or(0).min(1 + ACCENTS.len() as u32),
        size: reg_dword(KEY, w!("Size")).unwrap_or(1).min(2),
        gestures: g(w!("Gestures"), true),
        clip_mem: reg_dword(KEY, w!("ClipMem")).unwrap_or(0).min(3),
        monitor: reg_dword(KEY, w!("Monitor")).unwrap_or(0).min(8),
        leagues: reg_dword(KEY, w!("Leagues")).unwrap_or(0b11),
        tools_hidden: reg_dword(KEY, w!("ToolsHidden")).unwrap_or(0),
        tabs_hidden: reg_dword(KEY, w!("TabsHidden")).unwrap_or(0),
        home_sizes: reg_dword(KEY, w!("HomeWidgets")).unwrap_or(crate::overlay::HOME_DEFAULT),
        tool_cols: reg_dword(KEY, w!("ToolCols")).unwrap_or(4).clamp(3, 5),
        home_order: reg_dword(KEY, w!("HomeOrderLo")).unwrap_or(0) as u64 | (reg_dword(KEY, w!("HomeOrderHi")).unwrap_or(0) as u64) << 32,
        tool_order: reg_dword(KEY, w!("ToolOrderLo")).unwrap_or(0) as u64 | (reg_dword(KEY, w!("ToolOrderHi")).unwrap_or(0) as u64) << 32,
        all_goals: g(w!("AllGoals"), false),
        // Tepe's own taskbar is shelved: Windows' bar stays
        custom_bar: false,
        lang: {
            let l = reg_dword(KEY, w!("Lang")).unwrap_or(0).min(1);
            crate::i18n::set(l);
            l
        },
        style: reg_dword(KEY, w!("Style")).unwrap_or(1).min(2),
    }
}

/// A packed order (one nibble per place) as a list of n items; anything
/// missing or repeated falls back to the natural order, so 0 means default.
pub fn order(packed: u64, n: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for k in 0..16.min(n) {
        let v = ((packed >> (4 * k)) & 15) as usize;
        if v < n && !out.contains(&v) {
            out.push(v);
        }
    }
    for i in 0..n {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

pub fn pack(o: &[usize]) -> u64 {
    o.iter().take(16).enumerate().fold(0, |acc, (k, &v)| acc | ((v as u64 & 15) << (4 * k)))
}

/// Moves item one place up or down in a packed order.
pub fn moved(packed: u64, n: usize, item: usize, up: bool) -> u64 {
    let mut o = order(packed, n);
    if let Some(p) = o.iter().position(|&v| v == item) {
        let q = if up { p.checked_sub(1) } else { (p + 1 < n).then_some(p + 1) };
        if let Some(q) = q {
            o.swap(p, q);
        }
    }
    pack(&o)
}

pub fn save(s: &Settings) {
    set_reg_dword(KEY, w!("Mode"), s.mode);
    set_reg_dword(KEY, w!("Accent"), s.accent);
    set_reg_dword(KEY, w!("Size"), s.size);
    set_reg_dword(KEY, w!("Gestures"), s.gestures as u32);
    set_reg_dword(KEY, w!("ClipMem"), s.clip_mem);
    set_reg_dword(KEY, w!("Monitor"), s.monitor);
    set_reg_dword(KEY, w!("Leagues"), s.leagues);
    set_reg_dword(KEY, w!("ToolsHidden"), s.tools_hidden);
    set_reg_dword(KEY, w!("TabsHidden"), s.tabs_hidden);
    set_reg_dword(KEY, w!("HomeWidgets"), s.home_sizes);
    set_reg_dword(KEY, w!("ToolCols"), s.tool_cols);
    set_reg_dword(KEY, w!("HomeOrderLo"), s.home_order as u32);
    set_reg_dword(KEY, w!("HomeOrderHi"), (s.home_order >> 32) as u32);
    set_reg_dword(KEY, w!("ToolOrderLo"), s.tool_order as u32);
    set_reg_dword(KEY, w!("ToolOrderHi"), (s.tool_order >> 32) as u32);
    set_reg_dword(KEY, w!("AllGoals"), s.all_goals as u32);
    set_reg_dword(KEY, w!("Lang"), s.lang);
    set_reg_dword(KEY, w!("Style"), s.style);
    crate::i18n::set(s.lang);
    for (n, v) in [
        (w!("Position"), s.bottom_right),
        (w!("Cover"), s.cover),
        (w!("Batteries"), s.batteries),
        (w!("Expand"), s.expand),
        (w!("LowAlert"), s.low_alert),
        (w!("ClaudeAlert"), s.claude_alert),
        (w!("Lyrics"), s.lyrics),
        (w!("GameHide"), s.game_hide),
        (w!("CustomBar"), s.custom_bar),
    ] {
        set_reg_dword(KEY, n, v as u32);
    }
}

/// True only the first time the app runs (then remembered).
pub fn first_run() -> bool {
    let first = reg_dword(KEY, w!("Configured")).is_none();
    if first {
        set_reg_dword(KEY, w!("Configured"), 1);
    }
    first
}

pub fn light_taskbar() -> bool {
    reg_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("SystemUsesLightTheme"),
    ) == Some(1)
}

/// Windows accent color, lightened for use on dark surfaces (0xRRGGBB).
pub fn accent() -> u32 {
    let v = reg_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")).unwrap_or(0xFFD47800);
    let rgb = ((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF);
    crate::canvas::lerp_color(rgb, 0xFFFFFF, 0.35)
}

/// Start with Windows: a Task Scheduler logon task when it can be made (it
/// runs as soon as the user signs in), else the Run key, which Windows works
/// through one app at a time and can reach minutes later.
pub fn autostart_enabled() -> bool {
    let mut size = 0u32;
    let run = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Tepe"), RRF_RT_REG_SZ, None, None, Some(&mut size)) == ERROR_SUCCESS };
    run || reg_dword(KEY, w!("AutostartTask")) == Some(1)
}

fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn make_task(exe: &std::path::Path) -> bool {
    let (Some(dom), Some(name)) = (std::env::var_os("USERDOMAIN"), std::env::var_os("USERNAME")) else { return false };
    let user = xml_escape(&format!("{}\\{}", dom.to_string_lossy(), name.to_string_lossy()));
    let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Tepe: oturum açılınca başlar</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><WorkingDirectory>{}</WorkingDirectory></Exec></Actions>
</Task>
"#,
        xml_escape(&exe.display().to_string()),
        xml_escape(&dir)
    );
    let path = std::env::temp_dir().join("tepe-task.xml");
    // UTF-16 with a byte order mark, as schtasks expects
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    if std::fs::write(&path, bytes).is_err() {
        return false;
    }
    let ok = schtasks(&["/Create", "/TN", "Tepe", "/XML", &path.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&path);
    ok
}

pub fn set_autostart(on: bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let task = on && make_task(&exe);
    unsafe {
        if on && !task {
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(Some(0)).collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                w!("Tepe"),
                REG_SZ.0,
                Some(v.as_ptr() as *const c_void),
                (v.len() * 2) as u32,
            );
        } else {
            // the task starts it now; a Run entry too would start it twice
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Tepe"));
        }
    }
    if !on && reg_dword(KEY, w!("AutostartTask")) == Some(1) {
        schtasks(&["/Delete", "/TN", "Tepe", "/F"]);
    }
    set_reg_dword(KEY, w!("AutostartTask"), task as u32);
}
