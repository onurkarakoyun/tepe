//! Two per-pixel-alpha layered windows: a strip on the taskbar (music and
//! batteries) and a notch-shaped island fused to the top edge of the screen
//! (everything: a little face, music with lyrics, Claude Code, Gemini, devices).

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimePreciseAsFileTime};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::battery::{self, Battery, Kind};
use crate::canvas::{Align, Canvas, Font};
use crate::claude::{self, CState, Session};
use crate::gemini::{self, Status};
use crate::input::{self, Purpose};
use crate::media::{self, Cmd};
use crate::state::{self, Cover, Media, Settings};
use crate::{lyrics, settings_win, tray};

pub const ICON_MOUSE: &str = "\u{E962}";
pub const ICON_HEADSET: &str = "\u{E7F6}";
pub const ICON_KEYBOARD: &str = "\u{E765}";
pub const ICON_MUSIC: &str = "\u{E8D6}";
const ICON_PLAY: &str = "\u{E768}";
const ICON_PAUSE: &str = "\u{E769}";
const ICON_PREV: &str = "\u{E892}";
const ICON_NEXT: &str = "\u{E893}";
const ICON_BOLT: &str = "\u{E945}";
const ICON_CHECK: &str = "\u{E73E}";
const ICON_ALERT: &str = "\u{E7BA}";
const ICON_SPARK: &str = "\u{2726}";
const ICON_SEND: &str = "\u{E724}";
const ICON_CLEAR: &str = "\u{E894}";

const WM_MOUSELEAVE: u32 = 0x02A3;
const T_LAYOUT: usize = 1;
const T_ANIM: usize = 2;
const T_PROGRESS: usize = 3;
const T_MARQUEE: usize = 4;
const T_FACE: usize = 5;
const T_BLINK: usize = 6;
const HOTKEY_ASK: i32 = 1;

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Mouse => ICON_MOUSE,
        Kind::Keyboard => ICON_KEYBOARD,
        Kind::Headset => ICON_HEADSET,
    }
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Mouse => "Mouse",
        Kind::Keyboard => "Klavye",
        Kind::Headset => "Kulaklık",
    }
}

// ---- UI-thread state --------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
struct Env {
    tb: RECT,
    notify_left: i32,
    mon: RECT,
    dpi: u32,
    light: bool,
    set: Settings,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Home,
    Music,
    Claude,
    Gemini,
    Devices,
}

#[derive(Clone, Copy)]
enum Hit {
    Media(Cmd),
    Tab(Tab),
    Ask,
    ClearChat,
    Settings,
    Face,
}

struct Ui {
    env: Option<Env>,
    strip_hover: Option<Instant>,
    isl_hover: Option<Instant>,
    /// hover of the window being rendered right now (for scrolling text)
    cur_hover: Option<Instant>,
    marquee: bool,
    t: f32,
    target: f32,
    hits: Vec<(RECT, Hit)>,
    alerted: Vec<Kind>,
    tab: Tab,
    face_on: bool,
    blink_until: Option<Instant>,
    wink_until: Option<Instant>,
    pin_until: Option<Instant>,
    ask_after_open: bool,
    /// the "ask Gemini" pill, in island window pixels
    ask_rect: RECT,
    isl_origin: POINT,
    gem_scroll: i32,
    gem_max: i32,
    last_active: Instant,
    strip_vis: bool,
    isl_vis: bool,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui {
            env: None,
            strip_hover: None,
            isl_hover: None,
            cur_hover: None,
            marquee: false,
            t: 0.0,
            target: 0.0,
            hits: Vec::new(),
            alerted: Vec::new(),
            tab: Tab::Home,
            face_on: false,
            blink_until: None,
            wink_until: None,
            pin_until: None,
            ask_after_open: false,
            ask_rect: RECT::default(),
            isl_origin: POINT::default(),
            gem_scroll: 0,
            gem_max: 0,
            last_active: Instant::now(),
            strip_vis: false,
            isl_vis: false,
        }
    }
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();

fn secs() -> f32 {
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32()
}

fn env() -> Option<Env> {
    unsafe {
        let tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        let mut tb = RECT::default();
        GetWindowRect(tray, &mut tb).ok()?;
        let mut notify_left = 0;
        if let Ok(n) = FindWindowExW(Some(tray), None, w!("TrayNotifyWnd"), PCWSTR::null()) {
            let mut r = RECT::default();
            if GetWindowRect(n, &mut r).is_ok() && r.right > r.left && r.left > tb.left {
                notify_left = r.left;
            }
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(tray, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let dpi = match GetDpiForWindow(tray) {
            0 => 96,
            d => d,
        };
        Some(Env { tb, notify_left, mon: mi.rcMonitor, dpi, light: state::light_taskbar(), set: state::settings() })
    }
}

fn snapshot() -> (Option<Media>, Option<Arc<Cover>>, Vec<Battery>) {
    let s = state::STATE.lock().unwrap();
    (s.media.clone(), s.cover.clone(), s.batteries.clone())
}

fn now_filetime() -> i64 {
    let ft = unsafe { GetSystemTimePreciseAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

/// Playback position right now, in 100 ns ticks.
fn position(m: &Media) -> i64 {
    let mut p = m.pos;
    if m.playing && m.updated > 0 {
        p += (now_filetime() - m.updated).max(0);
    }
    p.clamp(0, m.end.max(0))
}

fn fmt_time(ticks: i64) -> String {
    let s = ticks / 10_000_000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn fmt_ago(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "şimdi".into(),
        60..=3599 => format!("{} dk", s / 60),
        _ => format!("{} sa", s / 3600),
    }
}

/// The Claude session worth showing in the compact island, if any.
fn headline(sessions: &[Session]) -> Option<&Session> {
    sessions.iter().find(|s| {
        matches!(s.state, CState::Working | CState::Permission)
            || (s.state == CState::Done && s.since.elapsed() < Duration::from_secs(10))
    })
}

fn pinned() -> bool {
    input::is_open()
        || gemini::CHAT.lock().unwrap().status == Status::Waiting
        || UI.with(|u| u.borrow().pin_until.is_some_and(|p| Instant::now() < p))
}

// ---- shared drawing bits ----------------------------------------------------

struct Fonts {
    title: Font,
    title_big: Font,
    sub: Font,
    small: Font,
    big_num: Font,
    clock: Font,
    body: Font,
    icon: Font,
    icon_big: Font,
}

thread_local! {
    static FONTS: RefCell<Option<(u32, std::rc::Rc<Fonts>)>> = const { RefCell::new(None) };
}

impl Fonts {
    /// Fonts for this DPI, made once and reused every frame.
    fn get(dpi: u32) -> std::rc::Rc<Fonts> {
        FONTS.with(|f| {
            let mut f = f.borrow_mut();
            match &*f {
                Some((d, fs)) if *d == dpi => fs.clone(),
                _ => {
                    let fs = std::rc::Rc::new(Fonts::new(dpi));
                    *f = Some((dpi, fs.clone()));
                    fs
                }
            }
        })
    }

    fn new(dpi: u32) -> Fonts {
        let s = |v: i32| v * dpi as i32 / 96;
        let ui = w!("Segoe UI");
        let ic = w!("Segoe Fluent Icons");
        Fonts {
            title: Font::new(s(12), 600, ui),
            title_big: Font::new(s(15), 600, ui),
            sub: Font::new(s(11), 400, ui),
            small: Font::new(s(10), 400, ui),
            big_num: Font::new(s(18), 600, ui),
            clock: Font::new(s(40), 300, w!("Segoe UI Variable Display")),
            body: Font::new(s(12), 400, ui),
            icon: Font::new(s(12), 400, ic),
            icon_big: Font::new(s(16), 400, ic),
        }
    }
}

/// Text that is cut with "…" normally and scrolls while the mouse is over us.
#[allow(clippy::too_many_arguments)]
fn scroll_text(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, s: &str, f: &Font, col: u32, a: f32, dpi: u32) {
    let full = c.measure(s, f);
    if full <= w {
        c.text(x, y, w, h, s, f, col, a, Align::Left);
        return;
    }
    let hover = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.marquee = true;
        u.cur_hover
    });
    let Some(since) = hover else {
        c.text(x, y, w, h, s, f, col, a, Align::Left);
        return;
    };
    let px = |v: i32| v * dpi as i32 / 96;
    let gap = px(36);
    let run = since.elapsed().as_secs_f32() - 0.6;
    let off = if run <= 0.0 { 0 } else { ((run * px(34) as f32) as i32) % (full + gap) };
    c.text_clip(x, y, w, h, x - off, full + 4, s, f, col, a, px(10));
    c.text_clip(x, y, w, h, x - off + full + gap, full + 4, s, f, col, a, px(10));
}

struct Item {
    icon: &'static str,
    text: String,
    color: u32,
    alpha: f32,
    charging: bool,
}

fn level_color(level: Option<u8>, charging: bool, fg: u32) -> u32 {
    match level {
        _ if charging => 0x5AD15A,
        Some(l) if l <= 15 => 0xFF5A5A,
        Some(l) if l <= 30 => 0xFFB340,
        _ => fg,
    }
}

fn items(b: &[Battery], fg: u32) -> Vec<Item> {
    b.iter()
        .map(|b| {
            let (text, alpha) = match b.level {
                None => ("–".to_string(), 0.45),
                Some(l) => (format!("%{l}"), 1.0),
            };
            let color = if b.charging { fg } else { level_color(b.level, false, fg) };
            Item { icon: kind_icon(b.kind), text, color, alpha, charging: b.charging }
        })
        .collect()
}

fn item_w(c: &Canvas, it: &Item, f: &Fonts, si: &dyn Fn(i32) -> i32) -> i32 {
    let mut w = c.measure(it.icon, &f.icon) + si(3) + c.measure(&it.text, &f.sub);
    if it.charging {
        w += si(1) + c.measure(ICON_BOLT, &f.icon);
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn draw_item(c: &mut Canvas, it: &Item, x: i32, y: i32, h: i32, fg: u32, a: f32, f: &Fonts, si: &dyn Fn(i32) -> i32) {
    let iw = c.measure(it.icon, &f.icon);
    c.text(x, y, iw + 2, h, it.icon, &f.icon, fg, a * it.alpha, Align::Left);
    let tx = x + iw + si(3);
    let tw = c.measure(&it.text, &f.sub);
    c.text(tx, y, tw + 2, h, &it.text, &f.sub, it.color, a * it.alpha, Align::Left);
    if it.charging {
        c.text(tx + tw + si(1), y, si(16), h, ICON_BOLT, &f.icon, 0x5AD15A, a, Align::Left);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cover(c: &mut Canvas, cover: Option<&Cover>, x: f32, y: f32, s: f32, r: f32, light: bool, icon: &Font, a: f32) {
    match cover {
        Some(cv) => c.image(cv, x, y, s, r, a),
        None => {
            c.fill_rrect_grad(x, y, s, s, r, 0x3B3B46, 0x23232A, a);
            c.text(x as i32, y as i32, s as i32, s as i32, ICON_MUSIC, icon, WHITE, 0.7 * a, Align::Center);
        }
    }
    let edge = if light { BLACK } else { WHITE };
    c.stroke_rrect(x, y, s, s, r, 1.0, edge, 0.16 * a);
}

/// Claude's status light: a softly breathing orb, amber when it needs you,
/// green with a tick when it is done.
fn draw_orb(c: &mut Canvas, x: f32, y: f32, d: f32, st: CState, a: f32, icon: &Font) {
    let t = secs();
    let (c1, c2, glyph, pulse) = match st {
        CState::Working => (0xF7B08C, 0xD9663E, None, 0.55 + 0.45 * (t * 3.2).sin()),
        CState::Permission => (0xFFD98A, 0xF29D2E, Some(ICON_ALERT), 0.5 + 0.5 * (t * 7.0).sin()),
        CState::Done => (0x9BEA8F, 0x3BB25A, Some(ICON_CHECK), 1.0),
        CState::Idle => (0xA0A0A8, 0x6A6A72, None, 0.6),
    };
    c.glow(x, y, d, d, d / 2.0, d * 0.55, c2, a * 0.35 * pulse);
    c.fill_rrect_grad(x, y, d, d, d / 2.0, c1, c2, a);
    c.fill_rrect(x + d * 0.22, y + d * 0.16, d * 0.32, d * 0.22, d * 0.11, WHITE, a * 0.35);
    if let Some(g) = glyph {
        c.text(x as i32, y as i32, d as i32, d as i32, g, icon, WHITE, a, Align::Center);
    }
}

/// Three little bars dancing while music plays.
fn draw_eq(c: &mut Canvas, x: f32, y: f32, h: f32, unit: f32, color: u32, playing: bool, a: f32) {
    let t = secs();
    for i in 0..3 {
        let k = if playing {
            0.35 + 0.65 * (0.5 + 0.5 * (t * (5.0 + i as f32 * 1.7) + i as f32 * 1.3).sin())
        } else {
            0.25
        };
        let bh = (h * k).max(unit);
        let bx = x + i as f32 * unit * 2.0;
        c.fill_rrect(bx, y + h - bh, unit, bh, unit / 2.0, color, a);
    }
}

// ---- the face ---------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Calm,
    Music,
    Work,
    Alert,
    Happy,
    Sleep,
    Think,
}

fn mood(media: Option<&Media>, busy: Option<CState>) -> Mood {
    if gemini::CHAT.lock().unwrap().status == Status::Waiting {
        return Mood::Think;
    }
    match busy {
        Some(CState::Permission) => return Mood::Alert,
        Some(CState::Working) => return Mood::Work,
        Some(CState::Done) => return Mood::Happy,
        _ => {}
    }
    if media.is_some_and(|m| m.playing) {
        return Mood::Music;
    }
    let idle = UI.with(|u| u.borrow().last_active.elapsed());
    if idle > Duration::from_secs(600) {
        Mood::Sleep
    } else {
        Mood::Calm
    }
}

/// Two glowing eyes; the notch itself is the head.
fn draw_face(c: &mut Canvas, cx: f32, cy: f32, u: f32, md: Mood, a: f32, f: &Fonts) {
    let t = secs();
    let (blink, wink) = UI.with(|ui| {
        let ui = ui.borrow();
        let now = Instant::now();
        (ui.blink_until.is_some_and(|b| now < b), ui.wink_until.is_some_and(|b| now < b))
    });
    let (col, glow) = match md {
        Mood::Work => (0xFFC7A6, 0xD9663E),
        Mood::Alert => (0xFFD27A, 0xF29D2E),
        Mood::Happy => (0xB9F5B0, 0x3BB25A),
        Mood::Think => (0xC9D8FF, 0x6C8CFF),
        _ => (0xEAF4FF, 0x7FB8FF),
    };
    let gap = 5.2 * u;
    let (mut ox, mut oy) = (0.0, 0.0);
    match md {
        Mood::Music => oy = (t * 4.2).sin() * 0.9 * u,
        Mood::Work => ox = (t * 1.6).sin() * 2.2 * u,
        Mood::Think => {
            ox = 1.6 * u;
            oy = -1.4 * u;
        }
        Mood::Alert => ox = (t * 22.0).sin() * 0.35 * u,
        _ => {}
    }
    let (ew, mut eh) = match md {
        Mood::Alert => (3.4 * u, 6.4 * u),
        Mood::Work => (3.0 * u, 4.6 * u),
        _ => (3.0 * u, 5.6 * u),
    };
    if blink {
        eh = 0.9 * u;
    }
    for (i, side) in [-1.0f32, 1.0].iter().enumerate() {
        let ex = cx + side * gap + ox;
        let ey = cy + oy;
        c.glow(ex - ew, ey - eh, ew * 2.0, eh * 2.0, ew, 3.2 * u, glow, a * 0.22);
        let happy = md == Mood::Happy || (wink && i == 1);
        if happy {
            let k = 2.3 * u;
            c.line(ex - k, ey + 0.8 * u, ex, ey - 1.4 * u, 1.5 * u, col, a);
            c.line(ex, ey - 1.4 * u, ex + k, ey + 0.8 * u, 1.5 * u, col, a);
        } else if md == Mood::Sleep {
            c.line(ex - 2.2 * u, ey + 0.6 * u, ex + 2.2 * u, ey + 0.6 * u, 1.3 * u, col, a * 0.7);
        } else {
            c.fill_rrect(ex - ew / 2.0, ey - eh / 2.0, ew, eh, ew / 2.0, col, a);
        }
    }
    if md == Mood::Sleep {
        let k = (t * 0.6).fract();
        let zs = (cx + gap + 4.0 * u + k * 3.0 * u) as i32;
        let zy = (cy - 4.0 * u - k * 5.0 * u) as i32;
        c.text(zs, zy - (5.0 * u) as i32, (8.0 * u) as i32, (8.0 * u) as i32, "z", &f.small, col, a * (1.0 - k) * 0.8, Align::Left);
    }
}

// ---- taskbar strip ----------------------------------------------------------

fn render_strip(h: HWND, e: &Env) -> bool {
    let si = |v: i32| v * e.dpi as i32 / 96;
    let (media, cover, batts) = snapshot();
    let fg = if e.light { 0x1A1A1A } else { WHITE };
    let its = if e.set.batteries { items(&batts, fg) } else { Vec::new() };
    if media.is_none() && its.is_empty() {
        return false;
    }
    let f = Fonts::get(e.dpi);
    let Some(m) = Canvas::new(1, 1) else { return false };
    let hh = (e.tb.bottom - e.tb.top).max(1);
    let pad = si(6);
    let lh = si(17);
    let cover_on = e.set.cover && media.is_some();
    let csz = (hh - si(14)).max(si(16));

    let tw = media.as_ref().map_or(0, |md| {
        m.measure(&md.title, &f.title).max(m.measure(&md.artist, &f.sub)).min(si(150))
    });
    let glyph_w = if media.is_some() && !cover_on { m.measure(ICON_MUSIC, &f.icon) + si(6) } else { 0 };
    let rows = if its.len() >= 2 { 2 } else { 1 };
    let widths: Vec<i32> = its.iter().map(|it| item_w(&m, it, &f, &si)).collect();
    let cols: Vec<i32> = widths.chunks(rows).map(|c| *c.iter().max().unwrap()).collect();
    let batt_w = cols.iter().sum::<i32>() + si(12) * (cols.len() as i32 - 1).max(0);
    let sep = if media.is_some() && !its.is_empty() { si(10) * 2 + 1 } else { 0 };
    let total = pad + if cover_on { csz + si(9) } else { 0 } + glyph_w + tw + sep + batt_w + pad;
    drop(m);

    let Some(mut c) = Canvas::new(total, hh) else { return false };
    // alpha 1 everywhere: invisible, but the whole strip takes clicks
    c.clear(0x0100_0000);
    let ys = |n: usize| -> [i32; 2] {
        if n == 2 {
            let y0 = (hh - lh * 2) / 2;
            [y0, y0 + lh]
        } else {
            let y = (hh - lh) / 2;
            [y, y]
        }
    };
    let mut x = pad;
    if let Some(md) = &media {
        let a = if md.playing { 1.0 } else { 0.6 };
        if cover_on {
            let cy = ((hh - csz) / 2) as f32;
            let r = si(6) as f32;
            draw_cover(&mut c, cover.as_deref(), x as f32, cy, csz as f32, r, e.light, &f.icon, 1.0);
            if !md.playing {
                c.fill_rrect(x as f32, cy, csz as f32, csz as f32, r, BLACK, 0.45);
                c.text(x, cy as i32, csz, csz, ICON_PAUSE, &f.icon, WHITE, 1.0, Align::Center);
            }
            x += csz + si(9);
        } else {
            let g = if md.playing { ICON_MUSIC } else { ICON_PAUSE };
            c.text(x, 0, glyph_w, hh, g, &f.icon, fg, a, Align::Left);
            x += glyph_w;
        }
        let has_artist = !md.artist.trim().is_empty();
        let y = ys(if has_artist { 2 } else { 1 });
        scroll_text(&mut c, x, y[0], tw, lh, &md.title, &f.title, fg, a, e.dpi);
        if has_artist {
            scroll_text(&mut c, x, y[1], tw, lh, &md.artist, &f.sub, fg, a * 0.7, e.dpi);
        }
        x += tw;
        if !its.is_empty() {
            x += si(10);
            c.fill_rrect(x as f32, (hh / 4) as f32, 1.0, (hh / 2) as f32, 0.0, fg, 0.2);
            x += 1 + si(10);
        }
    }
    let y = ys(rows);
    for (ci, col) in its.chunks(rows).enumerate() {
        for (ri, it) in col.iter().enumerate() {
            draw_item(&mut c, it, x, y[ri], lh, fg, 1.0, &f, &si);
        }
        x += cols[ci] + si(12);
    }

    let x0 = if e.set.bottom_right {
        let anchor = if e.notify_left > 0 { e.notify_left } else { e.tb.right - si(260) };
        anchor - total - si(4)
    } else {
        e.tb.left + si(8)
    };
    c.present(h, x0, e.tb.top);
    true
}

// ---- island -----------------------------------------------------------------

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

enum Lead {
    Media,
    Orb(CState),
}

/// What the small notch says next to the face: Claude when it is busy,
/// otherwise the music.
struct Compact {
    lead: Lead,
    title: String,
    dim: bool,
}

const MONTHS: [&str; 12] =
    ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
const DAYS: [&str; 7] = ["Pazar", "Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi"];

fn greeting(hour: u16) -> &'static str {
    match hour {
        5..=11 => "Günaydın",
        12..=17 => "İyi günler",
        18..=22 => "İyi akşamlar",
        _ => "İyi geceler",
    }
}

fn render_island(h: HWND, e: &Env) -> bool {
    let si = |v: i32| v * e.dpi as i32 / 96;
    let sf = |v: f32| v * e.dpi as f32 / 96.0;
    let (media, cover, batts) = snapshot();
    let sessions = claude::snapshot();
    let busy = headline(&sessions).map(|s| s.state);
    let md_face = mood(media.as_ref(), busy);
    let compact = match headline(&sessions) {
        Some(s) => Some(Compact {
            lead: Lead::Orb(s.state),
            title: if s.detail.is_empty() { s.project.clone() } else { format!("{} · {}", s.project, s.detail) },
            dim: false,
        }),
        None => media.as_ref().map(|m| Compact {
            lead: Lead::Media,
            title: if m.artist.trim().is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) },
            dim: !m.playing,
        }),
    };
    let f = Fonts::get(e.dpi);

    // ---- compact geometry: [face] [text] [cover / orb]
    let ch = si(32);
    let face_w = si(30);
    let lead = si(20);
    let tw = compact.as_ref().map_or(0, |cp| {
        let m = Canvas::new(1, 1);
        m.map_or(0, |m| m.measure(&cp.title, &f.title).min(si(170)))
    });
    let eq_w = if matches!(compact.as_ref().map(|c| &c.lead), Some(Lead::Media)) { si(14) } else { 0 };
    let cw = if compact.is_some() {
        si(12) + face_w + si(8) + tw + si(10) + eq_w + lead + si(12)
    } else {
        si(104)
    };

    // ---- expanded geometry
    let ew = si(540).max(cw);
    let tab = UI.with(|u| u.borrow().tab);
    // each tab is as tall as its content
    let eh = match tab {
        Tab::Home => si(232),
        Tab::Music if media.is_some() && e.set.lyrics => si(236),
        Tab::Music => si(196),
        Tab::Claude if sessions.is_empty() => si(176),
        Tab::Claude => (si(58) + si(36) * sessions.len().min(5) as i32 + si(16)).max(si(150)),
        Tab::Gemini => si(244),
        Tab::Devices => si(186),
    };
    let raw_t = UI.with(|u| u.borrow().t);
    let t = if e.set.expand { ease(raw_t) } else { 0.0 };

    let pw = lerp(cw as f32, ew as f32, t);
    let ph = lerp(ch as f32, eh as f32, t);
    let pr = lerp(sf(14.0), sf(26.0), t);
    let er = lerp(sf(9.0), sf(14.0), t);
    let side = si(30); // room for ears and shadow
    let ww = pw.ceil() as i32 + side * 2;
    let wh = ph.ceil() as i32 + si(26);
    let Some(mut c) = Canvas::new(ww, wh) else { return false };
    let px = side as f32;
    let pxi = side;
    let pwi = pw as i32;

    let accent = cover.as_ref().map_or_else(state::accent, |c| c.accent);
    let rim = match busy {
        Some(CState::Permission) => Some(0xF29D2E),
        Some(CState::Working) => Some(0xD9663E),
        Some(CState::Done) => Some(0x3BB25A),
        _ => None,
    };

    // ---- the notch: flat on top, round below, with concave shoulders
    c.shadow(px + pr, ph * 0.4, pw - pr * 2.0, ph * 0.6, pr, sf(16.0), 0.5);
    if let Some(rc) = rim {
        let k = 0.55 + 0.45 * (secs() * 3.0).sin();
        c.glow(px + pr, ph - sf(3.0), pw - pr * 2.0, sf(3.0), sf(1.5), sf(12.0), rc, 0.55 * k);
    }
    c.fill_rrect(px, -pr, pw, ph + pr, pr, BLACK, 1.0);
    c.ear(px, er, true, BLACK, 1.0);
    c.ear(px + pw, er, false, BLACK, 1.0);
    if let Some(rc) = rim {
        c.fill_rrect(px + pr, ph - sf(1.5), pw - pr * 2.0, sf(1.5), 0.0, rc, 0.8);
    }

    let mut hits: Vec<(RECT, Hit)> = Vec::new();
    let cx_c = pxi + (pwi - cw) / 2;
    let ex = pxi + (pwi - ew) / 2;

    // ---- compact content, fading out as the notch opens
    let ac = (1.0 - t / 0.35).clamp(0.0, 1.0);
    if ac > 0.0 {
        let fx = if compact.is_some() { (cx_c + si(12) + face_w / 2) as f32 } else { (cx_c + cw / 2) as f32 };
        draw_face(&mut c, fx, ch as f32 / 2.0, sf(1.6), md_face, ac, &f);
        hits.push((RECT { left: fx as i32 - si(15), top: 0, right: fx as i32 + si(15), bottom: ch }, Hit::Face));
        if let Some(cp) = &compact {
            let x = cx_c + si(12) + face_w + si(8);
            let a = if cp.dim { 0.55 } else { 1.0 };
            scroll_text(&mut c, x, 0, tw, ch, &cp.title, &f.title, WHITE, ac * a, e.dpi);
            let lx = (x + tw + si(10)) as f32;
            let ly = (ch - lead) as f32 / 2.0;
            match cp.lead {
                Lead::Media => {
                    let playing = media.as_ref().is_some_and(|m| m.playing);
                    draw_eq(&mut c, lx, ly + sf(5.0), (lead - si(10)) as f32, sf(2.0), accent, playing, ac);
                    draw_cover(&mut c, cover.as_deref(), lx + eq_w as f32, ly, lead as f32, sf(6.0), false, &f.icon, ac);
                }
                Lead::Orb(st) => draw_orb(&mut c, lx + eq_w as f32 + sf(2.0), ly + sf(2.0), (lead - si(4)) as f32, st, ac, &f.small),
            }
        }
    }

    // ---- expanded card, fading in last
    let ae = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    let mut gem_max = 0;
    if ae > 0.0 {
        let top = si(10);
        // face, tabs, clock
        draw_face(&mut c, (ex + si(30)) as f32, (top + si(13)) as f32, sf(1.8), md_face, ae, &f);
        hits.push((RECT { left: ex + si(14), top, right: ex + si(46), bottom: top + si(26) }, Hit::Face));
        let lt = unsafe { GetLocalTime() };
        let mut tx = ex + si(56);
        let tabs = [
            (Tab::Home, "Genel"),
            (Tab::Music, "Müzik"),
            (Tab::Claude, "Claude"),
            (Tab::Gemini, "Gemini"),
            (Tab::Devices, "Cihazlar"),
        ];
        for (tb, name) in tabs {
            let w = si(74);
            let sel = tb == tab;
            if sel {
                c.fill_rrect(tx as f32, top as f32, w as f32, si(26) as f32, sf(13.0), WHITE, 0.13 * ae);
            }
            c.text(tx, top, w, si(26), name, &f.title, WHITE, ae * if sel { 1.0 } else { 0.5 }, Align::Center);
            if tb == Tab::Claude {
                if let Some(rc) = rim {
                    c.fill_rrect((tx + w - si(12)) as f32, (top + si(7)) as f32, sf(6.0), sf(6.0), sf(3.0), rc, ae);
                }
            }
            if tb == Tab::Gemini && gemini::CHAT.lock().unwrap().status == Status::Waiting {
                c.fill_rrect((tx + w - si(12)) as f32, (top + si(7)) as f32, sf(6.0), sf(6.0), sf(3.0), 0x6C8CFF, ae);
            }
            hits.push((RECT { left: tx, top, right: tx + w, bottom: top + si(26) }, Hit::Tab(tb)));
            tx += w + si(2);
        }
        let clock = format!("{:02}:{:02}", lt.wHour, lt.wMinute);
        c.text(ex + ew - si(70), top, si(54), si(26), &clock, &f.title, WHITE, ae * 0.7, Align::Right);

        let (cl, ct) = (ex + si(18), top + si(42));
        let cr = ex + ew - si(18);
        let cb = (ph as i32) - si(16);
        let cwid = cr - cl;
        match tab {
            Tab::Home => {
                // left: time and date
                c.text(cl, ct + si(4), si(180), si(50), &clock, &f.clock, WHITE, ae, Align::Left);
                let date = format!("{} {}, {}", lt.wDay, MONTHS[(lt.wMonth as usize + 11) % 12], DAYS[lt.wDayOfWeek as usize % 7]);
                c.text(cl + si(2), ct + si(56), si(180), si(18), &date, &f.sub, WHITE, ae * 0.7, Align::Left);
                c.text(cl + si(2), ct + si(76), si(180), si(18), greeting(lt.wHour), &f.sub, WHITE, ae * 0.45, Align::Left);
                if !batts.is_empty() {
                    let its = items(&batts, WHITE);
                    let mut bx = cl + si(2);
                    let by = cb - si(22);
                    for it in &its {
                        let w = item_w(&c, it, &f, &si);
                        draw_item(&mut c, it, bx, by, si(18), WHITE, ae * 0.9, &f, &si);
                        bx += w + si(12);
                    }
                }
                // right: now playing, Claude, Gemini
                let rx = cl + si(200);
                let rw = cr - rx;
                let card = |c: &mut Canvas, y: i32, hh: i32| {
                    c.fill_rrect(rx as f32, y as f32, rw as f32, hh as f32, sf(14.0), WHITE, 0.06 * ae);
                };
                let y1 = ct;
                card(&mut c, y1, si(64));
                match &media {
                    Some(md) => {
                        draw_cover(&mut c, cover.as_deref(), (rx + si(10)) as f32, (y1 + si(10)) as f32, si(44) as f32, sf(9.0), false, &f.icon, ae);
                        let tx = rx + si(64);
                        let tw2 = rw - si(64) - si(48);
                        scroll_text(&mut c, tx, y1 + si(12), tw2, si(20), &md.title, &f.title, WHITE, ae, e.dpi);
                        scroll_text(&mut c, tx, y1 + si(32), tw2, si(18), &md.artist, &f.sub, WHITE, ae * 0.6, e.dpi);
                        let bx = rx + rw - si(44);
                        let by = y1 + si(18);
                        c.fill_rrect(bx as f32, by as f32, si(30) as f32, si(28) as f32, sf(14.0), WHITE, 0.10 * ae);
                        let g = if md.playing { ICON_PAUSE } else { ICON_PLAY };
                        c.text(bx, by, si(30), si(28), g, &f.icon, WHITE, ae, Align::Center);
                        hits.push((RECT { left: bx, top: by, right: bx + si(30), bottom: by + si(28) }, Hit::Media(Cmd::Toggle)));
                    }
                    None => c.text(rx, y1, rw, si(64), "Şu an bir şey çalmıyor", &f.sub, WHITE, ae * 0.5, Align::Center),
                }
                let y2 = y1 + si(72);
                card(&mut c, y2, si(34));
                let (st, line) = match headline(&sessions).or(sessions.first()) {
                    Some(s) => (
                        s.state,
                        format!(
                            "{} · {}",
                            s.project,
                            match s.state {
                                CState::Working => s.detail.as_str(),
                                CState::Permission => "izin bekliyor",
                                CState::Done => "bitti",
                                CState::Idle => "boşta",
                            }
                        ),
                    ),
                    None if claude::hooks_installed() => (CState::Idle, "Claude Code boşta".into()),
                    None => (CState::Idle, "Claude Code bağlı değil".into()),
                };
                draw_orb(&mut c, (rx + si(12)) as f32, (y2 + si(10)) as f32, sf(14.0), st, ae, &f.small);
                scroll_text(&mut c, rx + si(36), y2, rw - si(46), si(34), &line, &f.sub, WHITE, ae * 0.85, e.dpi);
                hits.push((RECT { left: rx, top: y2, right: rx + rw, bottom: y2 + si(34) }, Hit::Tab(Tab::Claude)));
                let y3 = y2 + si(42);
                card(&mut c, y3, si(34));
                c.text(rx + si(12), y3, si(20), si(34), ICON_SPARK, &f.title, 0x9DB4FF, ae, Align::Left);
                let gtxt = if gemini::has_key() { "Gemini'ye sor…" } else { "Gemini'yi bağla" };
                c.text(rx + si(36), y3, rw - si(46), si(34), gtxt, &f.sub, WHITE, ae * 0.6, Align::Left);
                c.text(rx, y3, rw - si(12), si(34), "Ctrl+Alt+G", &f.small, WHITE, ae * 0.35, Align::Right);
                let h3 = RECT { left: rx, top: y3, right: rx + rw, bottom: y3 + si(34) };
                hits.push((h3, if gemini::has_key() { Hit::Ask } else { Hit::Settings }));
                UI.with(|u| u.borrow_mut().ask_rect = h3);
            }
            Tab::Music => match &media {
                None => {
                    c.text(cl, ct, cwid, cb - ct, "Şu an bir şey çalmıyor", &f.sub, WHITE, ae * 0.5, Align::Center);
                }
                Some(md) => {
                    let cs = si(104);
                    draw_cover(&mut c, cover.as_deref(), cl as f32, (ct + si(2)) as f32, cs as f32, sf(16.0), false, &f.icon, ae);
                    let rx = cl + cs + si(18);
                    let rw = cr - rx;
                    scroll_text(&mut c, rx, ct + si(4), rw, si(22), &md.title, &f.title_big, WHITE, ae, e.dpi);
                    scroll_text(&mut c, rx, ct + si(26), rw, si(18), &md.artist, &f.sub, WHITE, ae * 0.65, e.dpi);
                    if md.end > 0 {
                        let frac = position(md) as f32 / md.end as f32;
                        let by = (ct + si(54)) as f32;
                        c.fill_rrect(rx as f32, by, rw as f32, sf(4.0), sf(2.0), WHITE, 0.16 * ae);
                        c.fill_rrect(rx as f32, by, rw as f32 * frac.clamp(0.0, 1.0), sf(4.0), sf(2.0), accent, ae);
                        let ty = ct + si(60);
                        c.text(rx, ty, si(60), si(14), &fmt_time(position(md)), &f.small, WHITE, ae * 0.55, Align::Left);
                        c.text(rx + rw - si(60), ty, si(60), si(14), &fmt_time(md.end), &f.small, WHITE, ae * 0.55, Align::Right);
                    }
                    let by = ct + si(78);
                    let bh = si(28);
                    let mut bx = rx - si(7);
                    let play = if md.playing { ICON_PAUSE } else { ICON_PLAY };
                    for (g, cmd, big) in [(ICON_PREV, Cmd::Prev, false), (play, Cmd::Toggle, true), (ICON_NEXT, Cmd::Next, false)] {
                        let bw = si(34);
                        if big {
                            c.fill_rrect(bx as f32 + sf(2.0), by as f32, (bw - si(4)) as f32, bh as f32, bh as f32 / 2.0, WHITE, 0.10 * ae);
                        }
                        c.text(bx, by, bw, bh, g, if big { &f.icon_big } else { &f.icon }, WHITE, ae, Align::Center);
                        hits.push((RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, Hit::Media(cmd)));
                        bx += bw + si(4);
                    }
                    // lyrics under everything
                    let ly = ct + si(118);
                    if e.set.lyrics {
                        match lyrics::at(position(md)) {
                            Some((cur, next)) => {
                                c.text(cl, ly, cwid, si(22), &cur, &f.title_big, WHITE, ae, Align::Left);
                                c.text(cl, ly + si(24), cwid, si(18), &next, &f.sub, WHITE, ae * 0.4, Align::Left);
                            }
                            None => {
                                c.text(cl, ly + si(8), cwid, si(18), "Bu şarkının sözleri bulunamadı", &f.sub, WHITE, ae * 0.3, Align::Left);
                            }
                        }
                    }
                }
            },
            Tab::Claude => {
                if sessions.is_empty() {
                    let (msg, hint) = if claude::hooks_installed() {
                        ("Açık Claude Code oturumu yok", "Bir istek gönderince burada görünür")
                    } else {
                        ("Claude Code bağlı değil", "Ayarlar › Claude Code'a bağla")
                    };
                    c.text(cl, ct + si(50), cwid, si(20), msg, &f.title, WHITE, ae * 0.8, Align::Center);
                    c.text(cl, ct + si(72), cwid, si(18), hint, &f.sub, WHITE, ae * 0.45, Align::Center);
                } else {
                    let rh = si(36);
                    for (i, s) in sessions.iter().take(5).enumerate() {
                        let ry = ct + i as i32 * rh;
                        if i > 0 {
                            c.fill_rrect(cl as f32, ry as f32, cwid as f32, 1.0, 0.0, WHITE, 0.06 * ae);
                        }
                        draw_orb(&mut c, cl as f32 + sf(2.0), (ry + (rh - si(14)) / 2) as f32, sf(14.0), s.state, ae, &f.small);
                        let nx = cl + si(26);
                        let nw = c.measure(&s.project, &f.title).min(si(150));
                        c.text(nx, ry, nw, rh, &s.project, &f.title, WHITE, ae, Align::Left);
                        let ago = fmt_ago(s.since.elapsed());
                        let agw = si(46);
                        let dx = nx + nw + si(10);
                        scroll_text(&mut c, dx, ry, cr - agw - dx - si(6), rh, &s.detail, &f.sub, WHITE, ae * 0.65, e.dpi);
                        c.text(cr - agw, ry, agw, rh, &ago, &f.small, WHITE, ae * 0.45, Align::Right);
                    }
                }
            }
            Tab::Gemini => {
                if !gemini::has_key() {
                    c.text(cl, ct + si(36), cwid, si(20), "Gemini bağlı değil", &f.title, WHITE, ae * 0.85, Align::Center);
                    c.text(cl, ct + si(58), cwid, si(18), "Ücretsiz API anahtarını Ayarlar › Gemini'ye ekle", &f.sub, WHITE, ae * 0.5, Align::Center);
                    let (bw, bh) = (si(130), si(30));
                    let bx = cl + (cwid - bw) / 2;
                    let by = ct + si(92);
                    c.fill_rrect(bx as f32, by as f32, bw as f32, bh as f32, sf(15.0), WHITE, 0.12 * ae);
                    c.text(bx, by, bw, bh, "Ayarları aç", &f.title, WHITE, ae, Align::Center);
                    hits.push((RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, Hit::Settings));
                } else {
                    let chat = gemini::CHAT.lock().unwrap();
                    let ah = si(34);
                    let ay = cb - ah;
                    let area_b = ay - si(10);
                    let last_q = chat.turns.iter().rev().find(|t| t.0).map(|t| t.1.clone());
                    let answer = chat.turns.last().filter(|t| !t.0).map(|t| t.1.clone());
                    let status = chat.status.clone();
                    let empty = chat.turns.is_empty();
                    drop(chat);
                    if empty && status == Status::Idle {
                        c.text(cl, ct + si(30), cwid, si(20), "Bir şey sor", &f.title, WHITE, ae * 0.85, Align::Center);
                        c.text(cl, ct + si(52), cwid, si(18), "Çeviri, tarif, kısa bir hesap, kod sorusu…", &f.sub, WHITE, ae * 0.45, Align::Center);
                        c.text(cl, ct + si(72), cwid, si(18), "Ctrl+Alt+G ile her yerden açılır", &f.small, WHITE, ae * 0.35, Align::Center);
                    } else {
                        let mut y = ct;
                        if let Some(q) = &last_q {
                            c.text(cl, y, cwid, si(18), &format!("Sen: {q}"), &f.sub, WHITE, ae * 0.45, Align::Left);
                            y += si(22);
                        }
                        match &status {
                            Status::Waiting => {
                                let n = ((secs() * 3.0) as usize % 3) + 1;
                                let txt = format!("Düşünüyor{}", ".".repeat(n));
                                c.text(cl, y, cwid, si(20), &txt, &f.body, 0x9DB4FF, ae, Align::Left);
                            }
                            Status::Error(msg) => {
                                c.text(cl, y, cwid, si(20), msg, &f.body, 0xFF8A80, ae, Align::Left);
                            }
                            Status::Idle => {
                                if let Some(a) = &answer {
                                    let box_h = area_b - y;
                                    let full = c.measure_wrap(a, &f.body, cwid);
                                    gem_max = (full - box_h).max(0);
                                    let scroll = UI.with(|u| u.borrow().gem_scroll).min(gem_max);
                                    c.text_wrap(cl, y, cwid, box_h, scroll, a, &f.body, WHITE, ae * 0.92, si(14));
                                }
                            }
                        }
                    }
                    // ask pill and clear button
                    let pw2 = cwid - si(44);
                    c.fill_rrect(cl as f32, ay as f32, pw2 as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.09 * ae);
                    c.text(cl + si(14), ay, si(20), ah, ICON_SPARK, &f.title, 0x9DB4FF, ae, Align::Left);
                    c.text(cl + si(36), ay, pw2 - si(80), ah, "Gemini'ye sor…", &f.sub, WHITE, ae * 0.5, Align::Left);
                    c.text(cl + pw2 - si(36), ay, si(24), ah, ICON_SEND, &f.icon, WHITE, ae * 0.6, Align::Center);
                    let ask = RECT { left: cl, top: ay, right: cl + pw2, bottom: ay + ah };
                    hits.push((ask, Hit::Ask));
                    UI.with(|u| u.borrow_mut().ask_rect = ask);
                    let bx = cr - ah;
                    c.fill_rrect(bx as f32, ay as f32, ah as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.09 * ae);
                    c.text(bx, ay, ah, ah, ICON_CLEAR, &f.icon, WHITE, ae * 0.6, Align::Center);
                    hits.push((RECT { left: bx, top: ay, right: bx + ah, bottom: ay + ah }, Hit::ClearChat));
                }
            }
            Tab::Devices => {
                if batts.is_empty() {
                    c.text(cl, ct, cwid, cb - ct, "Bağlı kablosuz cihaz yok", &f.sub, WHITE, ae * 0.5, Align::Center);
                } else {
                    let n = batts.len() as i32;
                    let gap = si(10);
                    let cw2 = (cwid - gap * (n - 1)) / n;
                    for (i, b) in batts.iter().enumerate() {
                        let x = cl + i as i32 * (cw2 + gap);
                        let y = ct + si(10);
                        let hcard = si(110);
                        c.fill_rrect(x as f32, y as f32, cw2 as f32, hcard as f32, sf(16.0), WHITE, 0.06 * ae);
                        c.text(x + si(14), y + si(12), si(24), si(22), kind_icon(b.kind), &f.icon_big, WHITE, ae * 0.9, Align::Left);
                        c.text(x + si(42), y + si(12), cw2 - si(52), si(22), kind_name(b.kind), &f.sub, WHITE, ae * 0.6, Align::Left);
                        let (num, col) = match b.level {
                            Some(l) => (format!("%{l}"), level_color(Some(l), b.charging, WHITE)),
                            None => ("–".into(), 0x9A9A9A),
                        };
                        let nw = c.measure(&num, &f.big_num);
                        c.text(x + si(14), y + si(44), nw + 2, si(28), &num, &f.big_num, col, ae, Align::Left);
                        if b.charging {
                            c.text(x + si(16) + nw, y + si(44), si(18), si(28), ICON_BOLT, &f.icon, 0x5AD15A, ae, Align::Left);
                        }
                        let bar_w = (cw2 - si(28)) as f32;
                        let by = (y + si(86)) as f32;
                        c.fill_rrect((x + si(14)) as f32, by, bar_w, sf(5.0), sf(2.5), WHITE, 0.14 * ae);
                        if let Some(l) = b.level {
                            let fill = level_color(Some(l), b.charging, 0x5AD15A);
                            c.fill_rrect((x + si(14)) as f32, by, bar_w * l as f32 / 100.0, sf(5.0), sf(2.5), fill, ae);
                        }
                    }
                }
            }
        }
    }

    let x0 = (e.mon.left + e.mon.right) / 2 - ww / 2;
    let y0 = e.mon.top;
    c.present(h, x0, y0);
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.hits = hits;
        u.isl_origin = POINT { x: x0, y: y0 };
        u.gem_max = gem_max;
        u.gem_scroll = u.gem_scroll.min(gem_max);
    });

    // keep the face alive while something is going on
    let blinking = UI.with(|u| u.borrow().blink_until.is_some_and(|b| Instant::now() < b))
        || UI.with(|u| u.borrow().wink_until.is_some_and(|b| Instant::now() < b));
    let need = blinking || !matches!(md_face, Mood::Calm | Mood::Sleep | Mood::Happy) || rim.is_some();
    set_face_timer(need);
    true
}

fn set_face_timer(on: bool) {
    let was = UI.with(|u| std::mem::replace(&mut u.borrow_mut().face_on, on));
    unsafe {
        if on && !was {
            SetTimer(Some(state::overlay()), T_FACE, 70, None);
        } else if !on && was {
            let _ = KillTimer(Some(state::overlay()), T_FACE);
        }
    }
}

// ---- render / visibility ----------------------------------------------------

fn prepare() -> Option<Env> {
    let e = env()?;
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.env = Some(e);
        u.marquee = false;
    });
    Some(e)
}

fn render_isl_only(e: &Env) {
    let h = state::island();
    let vis = e.set.island() && {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.cur_hover = u.isl_hover;
        });
        render_island(h, e)
    };
    if !vis {
        set_face_timer(false);
    }
    UI.with(|u| u.borrow_mut().isl_vis = vis);
}

fn render() {
    let Some(e) = prepare() else { return };
    let strip_vis = e.set.strip() && {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.cur_hover = u.strip_hover;
        });
        render_strip(state::overlay(), &e)
    };
    UI.with(|u| u.borrow_mut().strip_vis = strip_vis);
    render_isl_only(&e);
    update_visibility();
}

fn render_island_frame() {
    let marquee = UI.with(|u| u.borrow().marquee);
    let Some(e) = prepare() else { return };
    render_isl_only(&e);
    // keep the strip's marquee flag alive while it scrolls
    if marquee {
        UI.with(|u| u.borrow_mut().marquee = true);
    }
}

fn fullscreen() -> bool {
    matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_BUSY) | Ok(QUNS_RUNNING_D3D_FULL_SCREEN) | Ok(QUNS_PRESENTATION_MODE)
    )
}

/// Hide while a fullscreen app or game runs; otherwise stay on top.
fn update_visibility() {
    let fs = fullscreen();
    let (sv, iv) = UI.with(|u| {
        let u = u.borrow();
        (u.strip_vis, u.isl_vis)
    });
    for (h, vis) in [(state::overlay(), sv), (state::island(), iv)] {
        unsafe {
            if !vis || fs {
                let _ = ShowWindow(h, SW_HIDE);
            } else {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }
    raise();
}

fn raise() {
    // never cover the text box that sits on top of the island
    if input::is_open() {
        return;
    }
    for h in [state::overlay(), state::island()] {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
}

/// Tooltip text, lyrics lookup and one-time low battery notifications.
fn on_update(h: HWND) {
    let (media, _, batts) = snapshot();
    let set = state::settings();
    let mut tip = String::from("Seritbar");
    if let Some(s) = headline(&claude::snapshot()) {
        tip.push_str(&format!("\nClaude · {}: {}", s.project, s.detail));
    }
    if let Some(m) = &media {
        tip.push_str("\n♪ ");
        if !m.artist.trim().is_empty() {
            tip.push_str(&m.artist);
            tip.push_str(" – ");
        }
        tip.push_str(&m.title);
        if m.playing {
            UI.with(|u| u.borrow_mut().last_active = Instant::now());
        }
        if set.lyrics && set.island() && !m.title.trim().is_empty() {
            lyrics::track(m);
        }
    }
    let parts: Vec<String> = batts
        .iter()
        .map(|b| match b.level {
            Some(l) => format!("{} %{}{}", kind_name(b.kind), l, if b.charging { "⚡" } else { "" }),
            None => format!("{} –", kind_name(b.kind)),
        })
        .collect();
    if !parts.is_empty() {
        tip.push('\n');
        tip.push_str(&parts.join(" · "));
    }
    tray::set_tip(h, &tip);

    if !set.low_alert {
        return;
    }
    UI.with(|u| {
        let mut u = u.borrow_mut();
        for b in &batts {
            let low = b.level.is_some_and(|l| l <= 15) && !b.charging;
            let seen = u.alerted.contains(&b.kind);
            if low && !seen {
                u.alerted.push(b.kind);
                tray::balloon(h, "Pil azaldı", &format!("{}: %{}", b.name, b.level.unwrap_or(0)));
            } else if !low && seen && (b.charging || b.level.is_some_and(|l| l > 20)) {
                u.alerted.retain(|k| *k != b.kind);
            }
        }
    });
}

fn on_claude(h: HWND, json: &str) {
    let alert = claude::apply(json);
    UI.with(|u| u.borrow_mut().last_active = Instant::now());
    if state::settings().claude_alert {
        match alert {
            claude::Alert::Done { project, text } => tray::balloon(h, &format!("Claude bitirdi · {project}"), &text),
            claude::Alert::Permission { project, text } => {
                tray::balloon(h, &format!("Claude izin bekliyor · {project}"), &text)
            }
            claude::Alert::None => {}
        }
    }
    on_update(h);
    render();
    settings_win::refresh();
}

/// An answer arrived, or the text box closed.
fn on_gemini() {
    let st = gemini::CHAT.lock().unwrap().status.clone();
    let answered = st != Status::Waiting && !input::is_open();
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.last_active = Instant::now();
        if st == Status::Waiting {
            u.gem_scroll = 0;
        }
        if answered && u.tab == Tab::Gemini && u.t > 0.0 {
            // leave the answer up for a while even without the mouse
            u.pin_until = Some(Instant::now() + Duration::from_secs(if u.isl_hover.is_some() { 1 } else { 25 }));
        }
    });
    maybe_collapse();
    render();
}

fn open_island(tab: Tab) {
    let start = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.tab = tab;
        u.target = 1.0;
        u.t < 1.0
    });
    if start {
        unsafe {
            SetTimer(Some(state::overlay()), T_ANIM, 15, None);
        }
    } else {
        render();
    }
}

fn maybe_collapse() {
    let hovered = UI.with(|u| u.borrow().isl_hover.is_some());
    if hovered || pinned() {
        return;
    }
    let go = UI.with(|u| {
        let mut u = u.borrow_mut();
        let go = u.target > 0.0;
        u.target = 0.0;
        u.pin_until = None;
        go
    });
    if go {
        unsafe {
            SetTimer(Some(state::overlay()), T_ANIM, 15, None);
        }
    }
}

fn open_ask() {
    let Some(e) = UI.with(|u| u.borrow().env) else { return };
    let (r, o) = UI.with(|u| {
        let u = u.borrow();
        (u.ask_rect, u.isl_origin)
    });
    if r.right <= r.left {
        return;
    }
    let sr = RECT { left: o.x + r.left, top: o.y + r.top, right: o.x + r.right, bottom: o.y + r.bottom };
    input::open(Purpose::Gemini, sr, e.dpi, None);
}

// ---- input ------------------------------------------------------------------

fn track_leave(h: HWND) {
    unsafe {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: h,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut tme);
    }
}

fn on_hover(h: HWND) {
    let island = h == state::island();
    let set = state::settings();
    let start = UI.with(|u| {
        let mut u = u.borrow_mut();
        let slot = if island { &mut u.isl_hover } else { &mut u.strip_hover };
        if slot.is_some() {
            return false;
        }
        *slot = Some(Instant::now());
        u.last_active = Instant::now();
        if island && set.expand {
            u.target = 1.0;
            if u.t == 0.0 {
                // open on whatever is most interesting right now
                let sessions = claude::snapshot();
                u.tab = if headline(&sessions).is_some() {
                    Tab::Claude
                } else if gemini::CHAT.lock().unwrap().status == Status::Waiting {
                    Tab::Gemini
                } else {
                    Tab::Home
                };
            }
        }
        true
    });
    if start {
        track_leave(h);
        unsafe {
            if island && set.expand {
                SetTimer(Some(state::overlay()), T_ANIM, 15, None);
            }
            SetTimer(Some(state::overlay()), T_MARQUEE, 33, None);
        }
    }
}

fn on_leave(h: HWND) {
    let island = h == state::island();
    UI.with(|u| {
        let mut u = u.borrow_mut();
        if island {
            u.isl_hover = None;
        } else {
            u.strip_hover = None;
        }
    });
    if island {
        maybe_collapse();
    }
    let any = UI.with(|u| {
        let u = u.borrow();
        u.isl_hover.is_some() || u.strip_hover.is_some()
    });
    unsafe {
        if !any {
            let _ = KillTimer(Some(state::overlay()), T_MARQUEE);
        }
    }
    render();
}

fn anim_step(h: HWND) {
    let (done, t) = UI.with(|u| {
        let mut u = u.borrow_mut();
        // a short dwell before growing, so passing the mouse by does nothing
        if u.target > u.t && u.isl_hover.is_some_and(|s| s.elapsed().as_millis() < 140) {
            return (false, u.t);
        }
        let step = 0.11;
        u.t = if u.target > u.t { (u.t + step).min(u.target) } else { (u.t - step).max(u.target) };
        (u.t == u.target, u.t)
    });
    render_island_frame();
    if done {
        unsafe {
            let _ = KillTimer(Some(h), T_ANIM);
            if t >= 1.0 {
                SetTimer(Some(h), T_PROGRESS, 500, None);
                let ask = UI.with(|u| std::mem::take(&mut u.borrow_mut().ask_after_open));
                if ask {
                    open_ask();
                }
            } else {
                let _ = KillTimer(Some(h), T_PROGRESS);
                UI.with(|u| u.borrow_mut().gem_scroll = 0);
            }
        }
    }
}

fn on_click(h: HWND, lp: LPARAM) {
    let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
    if h != state::island() {
        state::media_cmd(Cmd::Toggle);
        return;
    }
    let (hit, t) = UI.with(|u| {
        let u = u.borrow();
        let hit = u.hits.iter().find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom);
        (hit.map(|h| h.1), u.t)
    });
    match hit {
        Some(Hit::Media(cmd)) => state::media_cmd(cmd),
        Some(Hit::Tab(tab)) => {
            UI.with(|u| u.borrow_mut().tab = tab);
            render();
        }
        Some(Hit::Ask) => open_ask(),
        Some(Hit::ClearChat) => {
            gemini::clear();
            UI.with(|u| u.borrow_mut().gem_scroll = 0);
            render();
        }
        Some(Hit::Settings) => settings_win::open(),
        Some(Hit::Face) => {
            UI.with(|u| u.borrow_mut().wink_until = Some(Instant::now() + Duration::from_millis(700)));
            render_island_frame();
        }
        None if t < 0.5 => state::media_cmd(Cmd::Toggle),
        None => {}
    }
}

fn on_wheel(h: HWND, wp: WPARAM) {
    let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
    let gem = h == state::island() && UI.with(|u| {
        let u = u.borrow();
        u.tab == Tab::Gemini && u.t >= 1.0
    });
    if gem {
        let dpi = UI.with(|u| u.borrow().env.map_or(96, |e| e.dpi)) as i32;
        UI.with(|u| {
            let mut u = u.borrow_mut();
            let step = 40 * dpi / 96 * if delta < 0 { 1 } else { -1 };
            u.gem_scroll = (u.gem_scroll + step).clamp(0, u.gem_max);
        });
        render_island_frame();
    } else {
        state::media_cmd(if delta < 0 { Cmd::Next } else { Cmd::Prev });
    }
}

// ---- menu -------------------------------------------------------------------

const ID_SETTINGS: usize = 1;
const ID_ASK: usize = 2;
const ID_TOGGLE: usize = 10;
const ID_PREV: usize = 11;
const ID_NEXT: usize = 12;
const ID_MODE: usize = 20; // + 0, 1, 2
const ID_REFRESH: usize = 30;
const ID_EXIT: usize = 40;

fn show_menu(h: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let set = state::settings();
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(m, MF_STRING, ID_SETTINGS, w!("Ayarlar…"));
        if set.island() {
            let _ = AppendMenuW(m, MF_STRING, ID_ASK, w!("Gemini'ye sor\tCtrl+Alt+G"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_TOGGLE, w!("Oynat / Duraklat"));
        let _ = AppendMenuW(m, MF_STRING, ID_PREV, w!("Önceki parça"));
        let _ = AppendMenuW(m, MF_STRING, ID_NEXT, w!("Sonraki parça"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 0), ID_MODE, w!("Yalnız görev çubuğu"));
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 1), ID_MODE + 1, w!("Yalnız üstte ada"));
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 2), ID_MODE + 2, w!("İkisi birden"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_REFRESH, w!("Pilleri şimdi yenile"));
        let _ = AppendMenuW(m, MF_STRING, ID_EXIT, w!("Çıkış"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(h);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, h, None).0 as usize;
        let _ = DestroyMenu(m);

        match cmd {
            ID_SETTINGS => settings_win::open(),
            ID_ASK => ask_anywhere(),
            ID_TOGGLE => state::media_cmd(Cmd::Toggle),
            ID_PREV => state::media_cmd(Cmd::Prev),
            ID_NEXT => state::media_cmd(Cmd::Next),
            c if (ID_MODE..ID_MODE + 3).contains(&c) => {
                let mut s = set;
                s.mode = (c - ID_MODE) as u32;
                state::save(&s);
                apply_settings();
            }
            ID_REFRESH => state::refresh_batteries(),
            ID_EXIT => {
                let _ = DestroyWindow(state::overlay());
            }
            _ => {}
        }
    }
}

/// Ctrl+Alt+G: open the island on Gemini with the text box ready.
fn ask_anywhere() {
    let set = state::settings();
    if !set.island() {
        settings_win::open();
        return;
    }
    if !gemini::has_key() {
        open_island(Tab::Gemini);
        return;
    }
    let open = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.pin_until = Some(Instant::now() + Duration::from_secs(4));
        u.t >= 1.0 && u.tab == Tab::Gemini
    });
    if open {
        open_ask();
    } else {
        UI.with(|u| u.borrow_mut().ask_after_open = true);
        open_island(Tab::Gemini);
    }
}

/// Called after settings change anywhere.
pub fn apply_settings() {
    let h = state::overlay();
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.t = 0.0;
        u.target = 0.0;
        u.isl_hover = None;
        u.strip_hover = None;
    });
    unsafe {
        let _ = KillTimer(Some(h), T_ANIM);
        let _ = KillTimer(Some(h), T_PROGRESS);
        let _ = KillTimer(Some(h), T_MARQUEE);
    }
    render();
    settings_win::refresh();
}

// ---- window -----------------------------------------------------------------

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        state::WM_APP_UPDATE => {
            on_update(state::overlay());
            render();
            settings_win::refresh();
        }
        state::WM_APP_GEMINI => on_gemini(),
        state::WM_APP_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => settings_win::open(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(h),
            _ => {}
        },
        state::WM_APP_OPEN => settings_win::open(),
        WM_HOTKEY if wp.0 as i32 == HOTKEY_ASK => ask_anywhere(),
        WM_COPYDATA => {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            if cds.dwData == claude::MAGIC && !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(s) = std::str::from_utf8(bytes) {
                    on_claude(state::overlay(), s);
                }
            }
            return LRESULT(1);
        }
        WM_TIMER => match wp.0 {
            T_LAYOUT => {
                // re-layout only when the taskbar, DPI, theme or settings changed
                if env() != UI.with(|u| u.borrow().env) {
                    render();
                } else {
                    update_visibility();
                }
                let expired = UI.with(|u| u.borrow().pin_until.is_some_and(|p| Instant::now() >= p));
                if expired {
                    UI.with(|u| u.borrow_mut().pin_until = None);
                    maybe_collapse();
                }
            }
            T_ANIM => anim_step(h),
            T_PROGRESS => {
                let playing = state::STATE.lock().unwrap().media.as_ref().is_some_and(|m| m.playing);
                if playing && !UI.with(|u| u.borrow().face_on) {
                    render_island_frame();
                }
            }
            T_MARQUEE => {
                render();
                if !UI.with(|u| u.borrow().marquee) {
                    let _ = KillTimer(Some(h), T_MARQUEE);
                }
            }
            T_FACE => render_island_frame(),
            T_BLINK => {
                if UI.with(|u| u.borrow().isl_vis) {
                    UI.with(|u| u.borrow_mut().blink_until = Some(Instant::now() + Duration::from_millis(140)));
                    render_island_frame();
                }
            }
            _ => {}
        },
        WM_MOUSEMOVE => on_hover(h),
        WM_MOUSELEAVE => on_leave(h),
        WM_LBUTTONUP => on_click(h, lp),
        WM_MBUTTONUP => state::media_cmd(Cmd::Next),
        WM_MOUSEWHEEL => on_wheel(h, wp),
        WM_RBUTTONUP => show_menu(h),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if h == state::overlay() {
                tray::refresh_icon(h);
                render();
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            if h == state::overlay() {
                tray::remove(h);
                PostQuitMessage(0);
            }
        }
        m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            if h == state::overlay() {
                tray::add(h);
                render();
            }
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // clicking the taskbar lifts it above us; lift ourselves back
    raise();
}

pub fn run() {
    unsafe {
        let class = w!("SeritbarWindow");
        // one instance only; starting it again opens the settings
        let _guard = CreateMutexW(None, true, w!("Local\\SeritbarSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(class, w!("Seritbar")) {
                let _ = PostMessageW(Some(other), state::WM_APP_OPEN, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = EPOCH.set(Instant::now());

        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let make = |title: PCWSTR| {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class,
                title,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(inst.into()),
                None,
            )
        };
        // the strip window is the main one: tray icon, timers, hook messages
        let Ok(h) = make(w!("Seritbar")) else { return };
        let Ok(hi) = make(w!("Seritbar Ada")) else { return };
        state::OVERLAY.store(h.0 as isize, Ordering::Relaxed);
        state::ISLAND.store(hi.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        tray::add(h);
        let _ = state::MEDIA_TX.set(media::spawn());
        let _ = state::BATT_TX.set(battery::spawn());
        let _ = RegisterHotKey(Some(h), HOTKEY_ASK, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'G' as u32);

        // SERITBAR_PREVIEW=home|music|claude|gemini|devices starts with the
        // island open, for screenshots and testing without a mouse
        if let Ok(p) = std::env::var("SERITBAR_PREVIEW") {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.t = 1.0;
                u.target = 1.0;
                u.pin_until = Some(Instant::now() + Duration::from_secs(3600));
                u.tab = match p.as_str() {
                    "music" => Tab::Music,
                    "claude" => Tab::Claude,
                    "gemini" => Tab::Gemini,
                    "devices" => Tab::Devices,
                    _ => Tab::Home,
                };
            });
        }
        SetTimer(Some(h), T_LAYOUT, 2000, None);
        SetTimer(Some(h), T_BLINK, 3700, None);
        let _hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        render();
        if state::first_run() {
            settings_win::open();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if input::pre_translate(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DestroyWindow(hi);
    }
}
