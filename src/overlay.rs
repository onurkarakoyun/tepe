//! The overlay window: either a strip on the taskbar or an island at the top
//! of the screen. One per-pixel-alpha layered window renders both.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::battery::{self, Battery, Kind};
use crate::canvas::{Align, Canvas, Font};
use crate::claude::{self, CState, Session};
use crate::media::{self, Cmd};
use crate::state::{self, Cover, Media, Settings};
use crate::{settings_win, tray};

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

const WM_MOUSELEAVE: u32 = 0x02A3;
const T_LAYOUT: usize = 1;
const T_ANIM: usize = 2;
const T_PROGRESS: usize = 3;
const T_MARQUEE: usize = 4;
const T_PULSE: usize = 5;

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
    Music,
    Claude,
    Devices,
}

#[derive(Clone, Copy)]
enum Hit {
    Media(Cmd),
    Tab(Tab),
}

#[derive(Default)]
struct Ui {
    env: Option<Env>,
    hover_since: Option<Instant>,
    t: f32,
    target: f32,
    hits: Vec<(RECT, Hit)>,
    alerted: Vec<Kind>,
    tab: Tab,
    /// some text overflowed its box during the last render
    marquee: bool,
    pulse_on: bool,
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

// ---- shared drawing bits ----------------------------------------------------

struct Fonts {
    title: Font,
    title_big: Font,
    sub: Font,
    small: Font,
    big_num: Font,
    icon: Font,
    icon_big: Font,
}

impl Fonts {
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
        u.hover_since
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
            c.text(x as i32, y as i32, s as i32, s as i32, ICON_MUSIC, icon, 0xFFFFFF, 0.7 * a, Align::Center);
        }
    }
    let edge = if light { 0x000000 } else { 0xFFFFFF };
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
    // a small highlight makes it read as a sphere
    c.fill_rrect(x + d * 0.22, y + d * 0.16, d * 0.32, d * 0.22, d * 0.11, 0xFFFFFF, a * 0.35);
    if let Some(g) = glyph {
        c.text(x as i32, y as i32, d as i32, d as i32, g, icon, 0xFFFFFF, a, Align::Center);
    }
}

// ---- taskbar strip ----------------------------------------------------------

fn render_strip(h: HWND, e: &Env) {
    let si = |v: i32| v * e.dpi as i32 / 96;
    let (media, cover, batts) = snapshot();
    let fg = if e.light { 0x1A1A1A } else { 0xFFFFFF };
    let its = if e.set.batteries { items(&batts, fg) } else { Vec::new() };
    if media.is_none() && its.is_empty() {
        hide(h);
        return;
    }
    let f = Fonts::new(e.dpi);
    let Some(m) = Canvas::new(1, 1) else { return };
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

    let Some(mut c) = Canvas::new(total, hh) else { return };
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
                c.fill_rrect(x as f32, cy, csz as f32, csz as f32, r, 0x000000, 0.45);
                c.text(x, cy as i32, csz, csz, ICON_PAUSE, &f.icon, 0xFFFFFF, 1.0, Align::Center);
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
    UI.with(|u| u.borrow_mut().hits.clear());
}

// ---- island -----------------------------------------------------------------

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

enum Lead {
    Cover,
    Orb(CState),
}

/// What the small pill shows: Claude when it is busy, otherwise the music.
struct Compact {
    lead: Lead,
    title: String,
    sub: String,
    dim: bool,
}

fn render_island(h: HWND, e: &Env) {
    let si = |v: i32| v * e.dpi as i32 / 96;
    let sf = |v: f32| v * e.dpi as f32 / 96.0;
    let (media, cover, batts) = snapshot();
    let sessions = claude::snapshot();
    let white = 0xFFFFFF;
    let its = if e.set.batteries { items(&batts, white) } else { Vec::new() };
    let compact = match headline(&sessions) {
        Some(s) => Some(Compact { lead: Lead::Orb(s.state), title: s.project.clone(), sub: s.detail.clone(), dim: false }),
        None => media.as_ref().map(|m| Compact {
            lead: Lead::Cover,
            title: m.title.clone(),
            sub: m.artist.clone(),
            dim: !m.playing,
        }),
    };
    if compact.is_none() && its.is_empty() && sessions.is_empty() {
        hide(h);
        return;
    }
    let f = Fonts::new(e.dpi);
    let Some(m) = Canvas::new(1, 1) else { return };

    // ---- compact geometry
    let ch = si(38);
    let lead = si(26);
    let batt_ws: Vec<i32> = its.iter().map(|it| item_w(&m, it, &f, &si)).collect();
    let batt_w = batt_ws.iter().sum::<i32>() + si(10) * (batt_ws.len() as i32 - 1).max(0);
    let (mut tw, mut aw) = (0, 0);
    if let Some(cp) = &compact {
        tw = m.measure(&cp.title, &f.title).min(si(150));
        if !cp.sub.trim().is_empty() {
            aw = m.measure(&cp.sub, &f.sub).min(si(130));
        }
    }
    let cw = if compact.is_some() {
        si(6) + lead + si(10) + tw + if aw > 0 { si(8) + aw } else { 0 } + if its.is_empty() { 0 } else { si(16) + batt_w } + si(16)
    } else {
        si(16) + batt_w.max(si(60)) + si(16)
    };
    drop(m);

    // ---- expanded geometry
    let ew = si(440).max(cw);
    let eh = si(158);
    let raw_t = UI.with(|u| u.borrow().t);
    let t = if e.set.expand { ease(raw_t) } else { 0.0 };
    let tab = UI.with(|u| u.borrow().tab);

    let margin = si(22);
    let (ww, wh) = (ew + margin * 2, eh + margin * 2);
    let Some(mut c) = Canvas::new(ww, wh) else { return };

    let pw = lerp(cw as f32, ew as f32, t);
    let ph = lerp(ch as f32, eh as f32, t);
    let pr = lerp(ch as f32 / 2.0, sf(26.0), t);
    let px = (ww as f32 - pw) / 2.0;
    let py = margin as f32;
    let pyi = py as i32;
    let accent = cover.as_ref().map_or_else(state::accent, |c| c.accent);
    let busy = headline(&sessions).map(|s| s.state);
    let rim = match busy {
        Some(CState::Permission) => 0xF29D2E,
        Some(CState::Working) => 0xD9663E,
        Some(CState::Done) => 0x3BB25A,
        _ => accent,
    };

    c.shadow(px, py + sf(4.0), pw, ph, pr, sf(18.0), 0.55);
    c.fill_rrect(px, py, pw, ph, pr, 0x0B0B0D, 0.97);
    c.stroke_rrect(px, py, pw, ph, pr, sf(1.0), rim, if busy.is_some() { 0.35 } else { 0.10 + 0.12 * t });
    c.stroke_rrect(px, py, pw, ph, pr, sf(1.0), white, 0.06);

    let mut hits: Vec<(RECT, Hit)> = Vec::new();
    let cx_c = (ww - cw) / 2;
    let cx_e = (ww - ew) / 2;
    let lh = si(17);

    // ---- compact content, fading out as the card opens
    let ac = (1.0 - t / 0.35).clamp(0.0, 1.0);
    let glide = matches!(compact.as_ref().map(|c| &c.lead), Some(Lead::Cover)) && tab == Tab::Music && media.is_some();
    if let Some(cp) = &compact {
        let lx = (cx_c + si(6)) as f32;
        let ly = py + (ch - lead) as f32 / 2.0;
        match cp.lead {
            Lead::Cover if glide => {
                // the cover glides from its compact spot to the big one
                let ce = si(88) as f32;
                let (gx, gy) = (lerp(lx, (cx_e + si(14)) as f32, t), lerp(ly, py + sf(56.0), t));
                let gs = lerp(lead as f32, ce, t);
                draw_cover(&mut c, cover.as_deref(), gx, gy, gs, lerp(sf(13.0), sf(14.0), t), false, &f.icon, 1.0);
            }
            Lead::Cover => draw_cover(&mut c, cover.as_deref(), lx, ly, lead as f32, sf(13.0), false, &f.icon, ac),
            Lead::Orb(st) => draw_orb(&mut c, lx + sf(3.0), ly + sf(3.0), (lead - si(6)) as f32, st, ac, &f.small),
        }
        if ac > 0.0 {
            let a = if cp.dim { 0.55 } else { 1.0 };
            let x = cx_c + si(6) + lead + si(10);
            scroll_text(&mut c, x, pyi, tw, ch, &cp.title, &f.title, white, ac * a, e.dpi);
            if aw > 0 {
                scroll_text(&mut c, x + tw + si(8), pyi, aw, ch, &cp.sub, &f.sub, white, ac * a * 0.6, e.dpi);
            }
        }
    }
    if ac > 0.0 {
        let mut bx = cx_c + cw - si(16) - batt_w;
        if compact.is_none() {
            bx = cx_c + (cw - batt_w) / 2;
        }
        for (it, w) in its.iter().zip(&batt_ws) {
            draw_item(&mut c, it, bx, pyi + (ch - lh) / 2, lh, white, ac, &f, &si);
            bx += w + si(10);
        }
    }

    // ---- expanded card, fading in last
    let ae = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    if ae > 0.0 {
        // tabs
        let mut tx = cx_e + si(14);
        let ty = pyi + si(12);
        let tabs = [(Tab::Music, "Müzik"), (Tab::Claude, "Claude"), (Tab::Devices, "Cihazlar")];
        for (tb, name) in tabs {
            let w = si(82);
            let sel = tb == tab;
            if sel {
                c.fill_rrect(tx as f32, ty as f32, w as f32, si(26) as f32, sf(13.0), white, 0.13 * ae);
            }
            c.text(tx, ty, w, si(26), name, &f.title, white, ae * if sel { 1.0 } else { 0.5 }, Align::Center);
            if tb == Tab::Claude {
                if let Some(st) = busy {
                    let dot = match st {
                        CState::Permission => 0xF29D2E,
                        CState::Done => 0x3BB25A,
                        _ => 0xD9663E,
                    };
                    c.fill_rrect((tx + w - si(14)) as f32, (ty + si(7)) as f32, sf(6.0), sf(6.0), sf(3.0), dot, ae);
                }
            }
            hits.push((RECT { left: tx, top: ty, right: tx + w, bottom: ty + si(26) }, Hit::Tab(tb)));
            tx += w + si(4);
        }

        let (cl, ct) = (cx_e + si(14), pyi + si(50));
        let cr = cx_e + ew - si(16);
        let chh = si(96);
        match tab {
            Tab::Music => match &media {
                None => {
                    c.text(cl, ct, cr - cl, chh, "Şu an bir şey çalmıyor", &f.sub, white, ae * 0.5, Align::Center);
                }
                Some(md) => {
                    if !glide {
                        draw_cover(&mut c, cover.as_deref(), cl as f32, (ct + si(6)) as f32, si(88) as f32, sf(14.0), false, &f.icon, ae);
                    }
                    let rx = cl + si(88) + si(16);
                    let rw = cr - rx;
                    scroll_text(&mut c, rx, ct + si(6), rw, si(22), &md.title, &f.title_big, white, ae, e.dpi);
                    scroll_text(&mut c, rx, ct + si(28), rw, si(18), &md.artist, &f.sub, white, ae * 0.65, e.dpi);
                    if md.end > 0 {
                        let frac = position(md) as f32 / md.end as f32;
                        let by = (ct + si(54)) as f32;
                        c.fill_rrect(rx as f32, by, rw as f32, sf(4.0), sf(2.0), white, 0.16 * ae);
                        c.fill_rrect(rx as f32, by, rw as f32 * frac.clamp(0.0, 1.0), sf(4.0), sf(2.0), accent, ae);
                        let ty = ct + si(60);
                        c.text(rx, ty, si(60), si(14), &fmt_time(position(md)), &f.small, white, ae * 0.55, Align::Left);
                        c.text(rx + rw - si(60), ty, si(60), si(14), &fmt_time(md.end), &f.small, white, ae * 0.55, Align::Right);
                    }
                    let by = ct + si(72);
                    let bh = si(26);
                    let mut bx = rx - si(7);
                    let play = if md.playing { ICON_PAUSE } else { ICON_PLAY };
                    for (g, cmd, big) in [(ICON_PREV, Cmd::Prev, false), (play, Cmd::Toggle, true), (ICON_NEXT, Cmd::Next, false)] {
                        let bw = si(32);
                        if big {
                            c.fill_rrect(bx as f32 + sf(2.0), by as f32, (bw - si(4)) as f32, bh as f32, bh as f32 / 2.0, white, 0.10 * ae);
                        }
                        c.text(bx, by, bw, bh, g, if big { &f.icon_big } else { &f.icon }, white, ae, Align::Center);
                        hits.push((RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, Hit::Media(cmd)));
                        bx += bw + si(4);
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
                    c.text(cl, ct + si(22), cr - cl, si(20), msg, &f.title, white, ae * 0.8, Align::Center);
                    c.text(cl, ct + si(44), cr - cl, si(18), hint, &f.sub, white, ae * 0.45, Align::Center);
                } else {
                    let rh = si(31);
                    for (i, s) in sessions.iter().take(3).enumerate() {
                        let ry = ct + i as i32 * rh;
                        if i > 0 {
                            c.fill_rrect(cl as f32, ry as f32, (cr - cl) as f32, 1.0, 0.0, white, 0.06 * ae);
                        }
                        draw_orb(&mut c, cl as f32 + sf(2.0), (ry + (rh - si(14)) / 2) as f32, sf(14.0), s.state, ae, &f.small);
                        let nx = cl + si(26);
                        let nw = c.measure(&s.project, &f.title).min(si(130));
                        c.text(nx, ry, nw, rh, &s.project, &f.title, white, ae, Align::Left);
                        let ago = fmt_ago(s.since.elapsed());
                        let agw = si(46);
                        let dx = nx + nw + si(10);
                        scroll_text(&mut c, dx, ry, cr - agw - dx - si(6), rh, &s.detail, &f.sub, white, ae * 0.65, e.dpi);
                        c.text(cr - agw, ry, agw, rh, &ago, &f.small, white, ae * 0.45, Align::Right);
                    }
                }
            }
            Tab::Devices => {
                if batts.is_empty() {
                    c.text(cl, ct, cr - cl, chh, "Bağlı kablosuz cihaz yok", &f.sub, white, ae * 0.5, Align::Center);
                } else {
                    let n = batts.len() as i32;
                    let gap = si(10);
                    let cwid = ((cr - cl) - gap * (n - 1)) / n;
                    for (i, b) in batts.iter().enumerate() {
                        let x = cl + i as i32 * (cwid + gap);
                        let y = ct + si(4);
                        let hcard = si(86);
                        c.fill_rrect(x as f32, y as f32, cwid as f32, hcard as f32, sf(14.0), white, 0.06 * ae);
                        c.text(x + si(12), y + si(10), si(24), si(20), kind_icon(b.kind), &f.icon_big, white, ae * 0.9, Align::Left);
                        c.text(x + si(40), y + si(10), cwid - si(50), si(20), kind_name(b.kind), &f.sub, white, ae * 0.6, Align::Left);
                        let (num, col) = match b.level {
                            Some(l) => (format!("%{l}"), level_color(Some(l), b.charging, white)),
                            None => ("–".into(), 0x9A9A9A),
                        };
                        let nw = c.measure(&num, &f.big_num);
                        c.text(x + si(12), y + si(34), nw + 2, si(26), &num, &f.big_num, col, ae, Align::Left);
                        if b.charging {
                            c.text(x + si(14) + nw, y + si(34), si(18), si(26), ICON_BOLT, &f.icon, 0x5AD15A, ae, Align::Left);
                        }
                        let bar_w = (cwid - si(24)) as f32;
                        let by = (y + si(68)) as f32;
                        c.fill_rrect((x + si(12)) as f32, by, bar_w, sf(5.0), sf(2.5), white, 0.14 * ae);
                        if let Some(l) = b.level {
                            let fill = level_color(Some(l), b.charging, 0x5AD15A);
                            c.fill_rrect((x + si(12)) as f32, by, bar_w * l as f32 / 100.0, sf(5.0), sf(2.5), fill, ae);
                        }
                    }
                }
            }
        }
    }

    let x0 = (e.mon.left + e.mon.right) / 2 - ww / 2;
    let y0 = e.mon.top + si(6) - margin;
    c.present(h, x0, y0);
    UI.with(|u| u.borrow_mut().hits = hits);

    // keep the orb breathing while Claude is busy (or just finished)
    let need_pulse = busy.is_some();
    let on = UI.with(|u| u.borrow().pulse_on);
    unsafe {
        if need_pulse && !on {
            SetTimer(Some(h), T_PULSE, 80, None);
        } else if !need_pulse && on {
            let _ = KillTimer(Some(h), T_PULSE);
        }
    }
    UI.with(|u| u.borrow_mut().pulse_on = need_pulse);
}

// ---- render / visibility ----------------------------------------------------

fn hide(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
}

fn render() {
    let h = state::overlay();
    let Some(e) = env() else { return };
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.env = Some(e);
        u.marquee = false;
    });
    if e.set.top {
        render_island(h, &e);
    } else {
        if UI.with(|u| u.borrow().pulse_on) {
            unsafe {
                let _ = KillTimer(Some(h), T_PULSE);
            }
            UI.with(|u| u.borrow_mut().pulse_on = false);
        }
        render_strip(h, &e);
    }
    update_visibility(&e.set);
}

fn has_content(set: &Settings) -> bool {
    let s = state::STATE.lock().unwrap();
    s.media.is_some() || (set.batteries && !s.batteries.is_empty()) || (set.top && !claude::snapshot().is_empty())
}

/// Hide while a fullscreen app or game runs; otherwise stay on top.
fn update_visibility(set: &Settings) {
    let h = state::overlay();
    let fullscreen = matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_BUSY) | Ok(QUNS_RUNNING_D3D_FULL_SCREEN) | Ok(QUNS_PRESENTATION_MODE)
    );
    unsafe {
        if !has_content(set) || fullscreen {
            let _ = ShowWindow(h, SW_HIDE);
        } else {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            raise();
        }
    }
}

fn raise() {
    unsafe {
        let _ = SetWindowPos(
            state::overlay(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// Tooltip text and one-time low battery notifications.
fn on_update(h: HWND) {
    let (media, _, batts) = snapshot();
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

    if !state::settings().low_alert {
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

// ---- input ------------------------------------------------------------------

fn on_hover(h: HWND) {
    let set = state::settings();
    let start = UI.with(|u| {
        let mut u = u.borrow_mut();
        if u.hover_since.is_some() {
            return false;
        }
        u.hover_since = Some(Instant::now());
        if set.top && set.expand {
            u.target = 1.0;
            if u.t == 0.0 {
                // open on whatever is most interesting right now
                let sessions = claude::snapshot();
                let media = state::STATE.lock().unwrap().media.is_some();
                u.tab = if headline(&sessions).is_some() {
                    Tab::Claude
                } else if media {
                    Tab::Music
                } else if !sessions.is_empty() {
                    Tab::Claude
                } else {
                    Tab::Devices
                };
            }
        }
        true
    });
    if start {
        unsafe {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            if set.top && set.expand {
                SetTimer(Some(h), T_ANIM, 15, None);
            }
            SetTimer(Some(h), T_MARQUEE, 33, None);
        }
    }
}

fn on_leave(h: HWND) {
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.hover_since = None;
        u.target = 0.0;
    });
    unsafe {
        let _ = KillTimer(Some(h), T_PROGRESS);
        let _ = KillTimer(Some(h), T_MARQUEE);
        if state::settings().top {
            SetTimer(Some(h), T_ANIM, 15, None);
        }
    }
    render();
}

fn anim_step(h: HWND) {
    let (done, t) = UI.with(|u| {
        let mut u = u.borrow_mut();
        // a short dwell before growing, so passing the mouse by does nothing
        if u.target > u.t && u.hover_since.is_some_and(|s| s.elapsed().as_millis() < 140) {
            return (false, u.t);
        }
        let step = 0.11;
        u.t = if u.target > u.t { (u.t + step).min(u.target) } else { (u.t - step).max(u.target) };
        (u.t == u.target, u.t)
    });
    render();
    if done {
        unsafe {
            let _ = KillTimer(Some(h), T_ANIM);
            if t >= 1.0 {
                SetTimer(Some(h), T_PROGRESS, 1000, None);
            }
        }
    }
}

fn on_click(lp: LPARAM) {
    let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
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
        None if t < 0.5 => state::media_cmd(Cmd::Toggle),
        None => {}
    }
}

// ---- menu -------------------------------------------------------------------

const ID_SETTINGS: usize = 1;
const ID_TOGGLE: usize = 10;
const ID_PREV: usize = 11;
const ID_NEXT: usize = 12;
const ID_BOTTOM: usize = 20;
const ID_TOP: usize = 21;
const ID_REFRESH: usize = 30;
const ID_EXIT: usize = 40;

fn show_menu(h: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let set = state::settings();
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(m, MF_STRING, ID_SETTINGS, w!("Ayarlar…"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_TOGGLE, w!("Oynat / Duraklat"));
        let _ = AppendMenuW(m, MF_STRING, ID_PREV, w!("Önceki parça"));
        let _ = AppendMenuW(m, MF_STRING, ID_NEXT, w!("Sonraki parça"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING | check(!set.top), ID_BOTTOM, w!("Görev çubuğunda göster"));
        let _ = AppendMenuW(m, MF_STRING | check(set.top), ID_TOP, w!("Üstte ada olarak göster"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_REFRESH, w!("Pilleri şimdi yenile"));
        let _ = AppendMenuW(m, MF_STRING, ID_EXIT, w!("Çıkış"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(h);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_NONOTIFY, pt.x, pt.y, None, h, None)
            .0 as usize;
        let _ = DestroyMenu(m);

        match cmd {
            ID_SETTINGS => settings_win::open(),
            ID_TOGGLE => state::media_cmd(Cmd::Toggle),
            ID_PREV => state::media_cmd(Cmd::Prev),
            ID_NEXT => state::media_cmd(Cmd::Next),
            ID_BOTTOM | ID_TOP => {
                let mut s = set;
                s.top = cmd == ID_TOP;
                state::save(&s);
                apply_settings();
            }
            ID_REFRESH => state::refresh_batteries(),
            ID_EXIT => {
                let _ = DestroyWindow(h);
            }
            _ => {}
        }
    }
}

/// Called after settings change anywhere.
pub fn apply_settings() {
    let h = state::overlay();
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.t = 0.0;
        u.target = 0.0;
        u.hover_since = None;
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
            on_update(h);
            render();
            settings_win::refresh();
        }
        state::WM_APP_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => settings_win::open(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(h),
            _ => {}
        },
        state::WM_APP_OPEN => settings_win::open(),
        WM_COPYDATA => {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            if cds.dwData == claude::MAGIC && !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(s) = std::str::from_utf8(bytes) {
                    on_claude(h, s);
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
                    let set = state::settings();
                    update_visibility(&set);
                }
            }
            T_ANIM => anim_step(h),
            T_PROGRESS => {
                if state::STATE.lock().unwrap().media.as_ref().is_some_and(|m| m.playing) {
                    render();
                }
            }
            T_MARQUEE => {
                render();
                if !UI.with(|u| u.borrow().marquee) {
                    let _ = KillTimer(Some(h), T_MARQUEE);
                }
            }
            T_PULSE => render(),
            _ => {}
        },
        WM_MOUSEMOVE => on_hover(h),
        WM_MOUSELEAVE => on_leave(h),
        WM_LBUTTONUP => on_click(lp),
        WM_MBUTTONUP => state::media_cmd(Cmd::Next),
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
            state::media_cmd(if delta < 0 { Cmd::Next } else { Cmd::Prev });
        }
        WM_RBUTTONUP => show_menu(h),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            tray::refresh_icon(h);
            render();
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            tray::remove(h);
            PostQuitMessage(0);
        }
        m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            tray::add(h);
            render();
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // clicking the taskbar lifts it above us; lift ourselves back
    if IsWindowVisible(state::overlay()).as_bool() {
        raise();
    }
}

pub fn run() {
    unsafe {
        let class = w!("SeritbarWindow");
        // one instance only; starting it again opens the settings
        let _guard = CreateMutexW(None, true, w!("Local\\SeritbarSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(class, PCWSTR::null()) {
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
        let Ok(h) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("Seritbar"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        ) else {
            return;
        };
        state::OVERLAY.store(h.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        tray::add(h);
        let _ = state::MEDIA_TX.set(media::spawn());
        let _ = state::BATT_TX.set(battery::spawn());

        // SERITBAR_PREVIEW=music|claude|devices starts with the island open,
        // for screenshots and testing without a mouse
        if let Ok(p) = std::env::var("SERITBAR_PREVIEW") {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.t = 1.0;
                u.target = 1.0;
                u.tab = match p.as_str() {
                    "claude" => Tab::Claude,
                    "devices" => Tab::Devices,
                    _ => Tab::Music,
                };
            });
        }
        SetTimer(Some(h), T_LAYOUT, 2000, None);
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
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
