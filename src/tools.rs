//! Little everyday tools in the island's Araçlar tab: keep awake, screenshot,
//! color under the cursor, calculator, stopwatch, voice memos, screen
//! recording and a ping monitor.

/// The Araçlar tiles in their order on the island; settings can hide each one.
/// Tiles taken out (the Gemini API ones); their places stay so saved
/// orders and hidden bits keep meaning the same tiles.
pub const GONE: [usize; 4] = [10, 11, 14, 15];

pub const TOOL_NAMES: [&str; 16] = [
    "Uyanık tut", "Ekran al", "Renk seç", "Hesapla", "Kronometre", "Ses kaydı", "Adayı sabitle", "Panoyu sil",
    "Ekran kaydı", "Ping", "Çevir", "AI işlemleri", "Ses karıştırıcı", "Oyunlar", "AI kullanımı", "AI sohbet",
];

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::Media::Multimedia::mciSendStringW;
use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SW_SHOWNORMAL};

use crate::{extras, state, tray};

pub struct Tools {
    pub awake: bool,
    pub color: Option<u32>,
    /// last sum and its answer
    pub calc: Option<(String, String)>,
    sw_start: Option<Instant>,
    sw_acc: Duration,
    rec_start: Option<Instant>,
    pub last_memo: Option<String>,
}

pub static TOOLS: Mutex<Tools> =
    Mutex::new(Tools { awake: false, color: None, calc: None, sw_start: None, sw_acc: Duration::ZERO, rec_start: None, last_memo: None });

impl Tools {
    pub fn stopwatch(&self) -> Duration {
        self.sw_acc + self.sw_start.map_or(Duration::ZERO, |s| s.elapsed())
    }
    pub fn sw_running(&self) -> bool {
        self.sw_start.is_some()
    }
    pub fn recording(&self) -> Option<Duration> {
        self.rec_start.map(|s| s.elapsed())
    }
}

/// True while something here needs the 1 s tick.
pub fn ticking() -> bool {
    let t = TOOLS.lock().unwrap();
    t.sw_running() || t.rec_start.is_some()
}

// ---- keep awake ---------------------------------------------------------------

/// Keeps the PC and the screen awake (call on the UI thread: it lasts as long as it lives).
pub fn toggle_awake() -> bool {
    let mut t = TOOLS.lock().unwrap();
    t.awake = !t.awake;
    unsafe {
        if t.awake {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
    t.awake
}

// ---- screenshot ---------------------------------------------------------------

/// Windows' own snipping overlay: region, window or full screen.
pub fn screenshot() {
    unsafe {
        ShellExecuteW(None, w!("open"), w!("ms-screenclip:"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

// ---- color picker -------------------------------------------------------------

/// The color under the mouse, copied as #RRGGBB.
pub fn pick_color(h: HWND) {
    let mut pt = POINT::default();
    let rgb = unsafe {
        let _ = GetCursorPos(&mut pt);
        let dc = GetDC(None);
        let c = GetPixel(dc, pt.x, pt.y).0;
        ReleaseDC(None, dc);
        c
    };
    if rgb == 0xFFFF_FFFF {
        return;
    }
    let (r, g, b) = (rgb & 0xFF, (rgb >> 8) & 0xFF, (rgb >> 16) & 0xFF);
    let hex = format!("#{r:02X}{g:02X}{b:02X}");
    TOOLS.lock().unwrap().color = Some((r << 16) | (g << 8) | b);
    extras::copy(h, &hex);
    tray::balloon(h, "Renk kopyalandı", &format!("{hex}  ·  rgb({r}, {g}, {b})"));
    state::post(state::WM_APP_UPDATE);
}

// ---- calculator ---------------------------------------------------------------

/// Works out a sum typed the Turkish way (1,5 × 2) and copies the answer.
pub fn calc(h: HWND, expr: &str) {
    let e = expr.trim();
    if e.is_empty() {
        return;
    }
    let ans = match eval(e) {
        Some(v) if v.is_finite() => {
            let s = fmt_num(v);
            extras::copy(h, &s);
            s
        }
        _ => "Anlaşılmadı".to_string(),
    };
    TOOLS.lock().unwrap().calc = Some((e.to_string(), ans));
    state::post(state::WM_APP_UPDATE);
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let s = format!("{:.10}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}

/// Recursive descent: + - * / ^ %, parentheses, a few functions and pi/e.
pub fn eval(s: &str) -> Option<f64> {
    let norm: String = s
        .to_lowercase()
        .replace(['×', 'x'], "*")
        .replace('÷', "/")
        .replace(',', ".")
        .replace("π", "pi")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut p = Parser { s: norm.as_bytes(), i: 0 };
    let v = p.expr()?;
    (p.i == p.s.len()).then_some(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(c) = self.peek() {
            match c {
                b'+' | b'-' => {
                    self.i += 1;
                    let mut r = self.term()?;
                    // "200 + 15%" means 15% of 200
                    if self.s.get(self.i.wrapping_sub(1)) == Some(&b'%') {
                        r *= v;
                    }
                    v = if c == b'+' { v + r } else { v - r };
                }
                _ => break,
            }
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c) = self.peek() {
            match c {
                b'*' => {
                    self.i += 1;
                    v *= self.power()?;
                }
                b'/' => {
                    self.i += 1;
                    v /= self.power()?;
                }
                b'(' | b'a'..=b'z' => v *= self.power()?,
                _ => break,
            }
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            let e = self.power()?;
            return Some(b.powf(e));
        }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'-' => {
                self.i += 1;
                Some(-self.unary()?)
            }
            b'+' => {
                self.i += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Option<f64> {
        let mut v = self.atom()?;
        while self.peek() == Some(b'%') {
            self.i += 1;
            v /= 100.0;
        }
        Some(v)
    }
    fn atom(&mut self) -> Option<f64> {
        let c = self.peek()?;
        if c == b'(' {
            self.i += 1;
            let v = self.expr()?;
            if self.peek() == Some(b')') {
                self.i += 1;
            }
            return Some(v);
        }
        if c.is_ascii_digit() || c == b'.' {
            let st = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_digit() || c == b'.') {
                self.i += 1;
            }
            return std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok();
        }
        if c.is_ascii_alphabetic() {
            let st = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
            let name = std::str::from_utf8(&self.s[st..self.i]).ok()?;
            return match name {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                _ => {
                    let a = self.power()?;
                    Some(match name {
                        "sqrt" | "kok" => a.sqrt(),
                        "sin" => a.to_radians().sin(),
                        "cos" => a.to_radians().cos(),
                        "tan" => a.to_radians().tan(),
                        "log" => a.log10(),
                        "ln" => a.ln(),
                        "abs" => a.abs(),
                        _ => return None,
                    })
                }
            };
        }
        None
    }
}

// ---- stopwatch ----------------------------------------------------------------

pub fn stopwatch_toggle() {
    let mut t = TOOLS.lock().unwrap();
    match t.sw_start.take() {
        Some(s) => t.sw_acc += s.elapsed(),
        None => t.sw_start = Some(Instant::now()),
    }
}

pub fn stopwatch_reset() {
    let mut t = TOOLS.lock().unwrap();
    t.sw_start = None;
    t.sw_acc = Duration::ZERO;
}

// ---- voice memo ---------------------------------------------------------------

fn mci(cmd: &str) -> bool {
    let w: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
    unsafe { mciSendStringW(PCWSTR(w.as_ptr()), None, None) == 0 }
}

fn memo_dir() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("USERPROFILE")?;
    let dir = std::path::PathBuf::from(base).join("Documents").join("Tepe Ses Kayıtları");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Starts recording from the microphone, or stops and saves a .wav.
pub fn memo_toggle(h: HWND) {
    let recording = TOOLS.lock().unwrap().rec_start.is_some();
    if !recording {
        if !mci("open new type waveaudio alias tepe_kayit") {
            tray::balloon(h, "Ses kaydı", "Mikrofon açılamadı");
            return;
        }
        let _ = mci("set tepe_kayit bitspersample 16 samplespersec 44100 channels 1");
        if !mci("record tepe_kayit") {
            let _ = mci("close tepe_kayit");
            tray::balloon(h, "Ses kaydı", "Kayıt başlatılamadı");
            return;
        }
        TOOLS.lock().unwrap().rec_start = Some(Instant::now());
        return;
    }
    let _ = mci("stop tepe_kayit");
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = format!("Kayıt {}-{:02}-{:02} {:02}.{:02}.{:02}.wav", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let saved = memo_dir().map(|d| d.join(&name)).filter(|p| mci(&format!("save tepe_kayit \"{}\"", p.display())));
    let _ = mci("close tepe_kayit");
    let mut tl = TOOLS.lock().unwrap();
    tl.rec_start = None;
    tl.last_memo = saved.as_ref().map(|_| name.clone());
    drop(tl);
    match saved {
        Some(_) => tray::balloon(h, "Ses kaydı kaydedildi", &format!("Belgeler › Tepe Ses Kayıtları › {name}")),
        None => tray::balloon(h, "Ses kaydı", "Kayıt kaydedilemedi"),
    }
}

/// Opens the folder with the voice memos.
pub fn open_memos() {
    if let Some(d) = memo_dir() {
        let w: Vec<u16> = d.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(None, w!("open"), PCWSTR(w.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::eval;
    #[test]
    fn sums() {
        assert_eq!(eval("2+3*4"), Some(14.0));
        assert_eq!(eval("(1,5 x 2)^2"), Some(9.0));
        assert_eq!(eval("200 + 15%"), Some(230.0));
        assert_eq!(eval("50%"), Some(0.5));
        assert_eq!(eval("2(3+1)"), Some(8.0));
        assert_eq!(eval("sqrt 16"), Some(4.0));
        assert_eq!(eval("2+"), None);
    }
}

// ---- screen recording ----------------------------------------------------------

/// Game Bar's recorder (Win+Alt+R) for the window in front.
pub fn record_screen() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_MENU, VK_R};
    crate::taskbar::keys(&[VK_LWIN, VK_MENU, VK_R]);
}

// ---- ping ----------------------------------------------------------------------

pub struct Ping {
    pub on: bool,
    /// last round trips in ms (None = lost)
    pub history: Vec<Option<u32>>,
}

pub static PING: Mutex<Ping> = Mutex::new(Ping { on: false, history: Vec::new() });

/// Starts or stops pinging 1.1.1.1 every two seconds.
pub fn ping_toggle() {
    let start = {
        let mut p = PING.lock().unwrap();
        p.on = !p.on;
        if p.on {
            p.history.clear();
        }
        p.on
    };
    if start {
        std::thread::spawn(|| loop {
            if !PING.lock().unwrap().on {
                return;
            }
            let ms = ping_once(0x0101_0101);
            {
                let mut p = PING.lock().unwrap();
                if !p.on {
                    return;
                }
                p.history.push(ms);
                if p.history.len() > 30 {
                    p.history.remove(0);
                }
            }
            state::post(state::WM_APP_UPDATE);
            std::thread::sleep(Duration::from_secs(2));
        });
    }
}

fn ping_once(addr: u32) -> Option<u32> {
    use windows::Win32::NetworkManagement::IpHelper::{IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY};
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let data = *b"tepe-ping-------";
        let mut buf = vec![0u8; std::mem::size_of::<ICMP_ECHO_REPLY>() + data.len() + 8];
        let n = IcmpSendEcho(h, addr, data.as_ptr() as *const _, data.len() as u16, None, buf.as_mut_ptr() as *mut _, buf.len() as u32, 1500);
        let _ = IcmpCloseHandle(h);
        if n == 0 {
            return None;
        }
        let r = &*(buf.as_ptr() as *const ICMP_ECHO_REPLY);
        (r.Status == 0).then_some(r.RoundTripTime)
    }
}