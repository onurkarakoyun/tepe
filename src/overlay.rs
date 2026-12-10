//! Two per-pixel-alpha layered windows: a strip on the taskbar (music and
//! batteries) and a notch-shaped island fused to the top edge of the screen,
//! home of Nova, the little assistant (music with lyrics, Claude Code,
//! Gemini, system usage, devices).

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimePreciseAsFileTime};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT, TrackMouseEvent, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT,

};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::i18n::raw;
use crate::battery::{self, Battery, Kind};
use crate::canvas::{lerp_color, Align, Canvas, Font};
use crate::claude::{self, CState, Session};
use crate::input::{self, Purpose};
use crate::media::{self, Cmd};
use crate::state::{self, Cover, Media, Settings};
use crate::{audio, extras, tools, lyrics, settings_win, sysmon, tray};

#[path = "neo.rs"]
mod neo;
#[path = "motion.rs"]
mod motion;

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
const ICON_HOME: &str = "\u{E80F}";
const ICON_SYS: &str = "\u{E9D9}";
const ICON_DEVICES: &str = "\u{E772}";
const ICON_GEAR: &str = "\u{E713}";
const ICON_CLEAR: &str = "\u{E894}";
const ICON_VOL: &str = "\u{E767}";
const ICON_MUTE: &str = "\u{E74F}";
const SYM_CLAUDE: &str = "\u{2733}";
const SYM_GEMINI: &str = "\u{2726}";

const WM_MOUSELEAVE: u32 = 0x02A3;
const T_LAYOUT: usize = 1;
const T_ANIM: usize = 2;
const T_PROGRESS: usize = 3;
const T_MARQUEE: usize = 4;
const T_FACE: usize = 5;
const T_BLINK: usize = 6;
const T_POLL: usize = 7;
const T_TIMER: usize = 8;
const T_FLASH: usize = 9;
const T_GOAL: usize = 10;
const T_TABS: usize = 11;
/// frames while the island fades away (or back) for a mouse passing by
const T_GHOST: usize = 12;
/// how much of the island stays when it fades away
const GHOST_LEFT: f32 = 0.15;
const GHOST_SECS: f32 = 0.16;

/// how long switching tabs animates
const TAB_ANIM_SECS: f32 = 0.28;
/// TEPE_PREVIEW=match|team|lineup: the page to open once the scores are in
static PREVIEW_FB: std::sync::Mutex<Option<FbPage>> = std::sync::Mutex::new(None);
/// Ctrl+Alt + key: the tools
const HOTKEY_TOOLS: [(i32, char, ToolAct); 6] = [
    (10, 'C', ToolAct::Awake),
    (11, 'S', ToolAct::Shot),
    (12, 'P', ToolAct::Color),
    (13, 'K', ToolAct::Calc),
    (14, 'R', ToolAct::Memo),
    (15, 'N', ToolAct::Pin),
];

#[derive(Clone, Copy, PartialEq)]
enum ToolAct {
    Awake,
    Shot,
    Color,
    Calc,
    Stopwatch,
    StopwatchReset,
    Memo,
    MemoOpen,
    Pin,
    ClearClips,
    Record,
    Ping,
    Mixer,
    Games,
    Back,
    NextPage,
}

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Mouse => ICON_MOUSE,
        Kind::Keyboard => ICON_KEYBOARD,
        Kind::Headset => ICON_HEADSET,
        Kind::Gamepad => "\u{E7FC}",
        Kind::Other => "\u{E702}",
    }
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Mouse => "Mouse",
        Kind::Keyboard => "Klavye",
        Kind::Headset => "Kulaklık",
        Kind::Gamepad => "Oyun kolu",
        Kind::Other => "Cihaz",
    }
}

/// Uppercase the Turkish way (i → İ, ı → I).
fn upper(s: &str) -> String {
    crate::i18n::upper(s)
}

fn gb(b: u64) -> String {
    format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', ",")
}

fn rate(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{} MB/s", format!("{:.1}", bps / 1_048_576.0).replace('.', ","))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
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
    Timer,
    Calendar,
    Clipboard,
    Notes,
    Tools,
    Football,
    Notifs,
    System,
    Devices,
    Weather,
    Todo,
    /// Raf: files dropped on the island
    Tray,
    /// İş / Ders / Uyku / Oyun profiles
    Modes,
}

/// Where the Futbol tab has been, so the back button retraces it.
#[derive(Clone, PartialEq)]
enum FbPage {
    Match(String),
    Team(String, String),
}

#[derive(Clone, Copy)]
enum Hit {
    Media(Cmd),
    Tab(Tab),
    Settings,
    /// the green Güncelle button: a new Tepe is out
    Update,
    Face,
    TimerStart(u64),
    TimerToggle,
    TimerReset,
    Copy(usize),
    NoteAdd,
    NoteDel(usize),
    /// click on the song's timeline: position from x within the rect
    Seek,
    /// volume bar: true for the song's app, false for the PC
    Vol(bool),
    Mute,
    CalPrev,
    CalNext,
    CalDay(i64),
    ClipDel(usize),
    Tool(ToolAct),
    /// volume bar of one app in the mixer
    Mix(usize),
    MixMute(usize),
    Game(usize),
    /// Futbol: open the n-th match of the list, a side of the open match, go back
    FbMatch(usize),
    FbTeam(bool),
    FbBack,
    /// a game on a team's page: (results column, index)
    FbGame(bool, usize),
    /// the match page's sub-tab: 0 summary, 1 line-ups
    FbSub(u8),
    NotifOpen(usize),
    NotifClear,
    /// Hava: 0 hourly, 1 seven days
    WxSub(u8),
    /// Futbol list filter: 0 all, 1 live, 2 favourites
    FbFilter(u8),
    TodoAdd,
    TodoToggle(usize),
    TodoDel(usize),
    /// a button of the date/time picker (see todo_pick)
    TodoPick(u8),
    /// the new look: add minutes to the running timer, the focus ruler,
    /// the calendar's day (false) / month (true) view, the "+" of the tab bar
    TimerAdd(u64),
    FocusDial,
    CalView(bool),
    QuickAdd,
    /// Ajanda: a new event in Google Calendar
    CalAdd,
    /// Raf: open, forget, show in its folder, forget all
    ShelfOpen(usize),
    ShelfDel(usize),
    ShelfReveal(usize),
    ShelfClear,
    /// Raf: send the selected files (or all) with Windows' share window
    ShelfShareAll,
    /// Raf: pick one file, all of them or none
    ShelfSel(usize),
    ShelfSelAll,
    ShelfSelNone,
    /// Raf: move / copy the selected files into a folder, take them off the shelf
    ShelfMove,
    ShelfCopy,
    ShelfRemoveSel,
    /// Raf: the header, which drags every file at once
    ShelfDragAll,
    /// Raf: new downloads go on the shelf by themselves
    ShelfAuto,
    /// the shelf's empty space: a press there draws a box to pick files
    ShelfArea,
    /// Modlar: pick a profile, flip one of its switches, start / end it
    ModeSel(usize),
    ModeSwitch(u32),
    ModeStart,
    ModeEnd,
    /// Genel: the big clock (true) or the cards, the clock's editor, its
    /// font, its color and its size (a slider)
    HomeClock(bool),
    ClockEdit(bool),
    /// Claude's waiting permission prompt: allow (true) or deny
    Permit(bool),
    ClockFont(u8),
    ClockColor(u8),
    ClockSize,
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
    alerted: Vec<String>,
    tab: Tab,
    /// the tab last drawn, the one before it and when the switch began
    tab_drawn: Tab,
    tab_prev: Tab,
    tab_at: Option<Instant>,
    tab_lens: (Spring, Spring, Spring),
    tab_lens_t: Option<Instant>,
    tab_lens_init: bool,
    tab_lens_moving: bool,
    view_drawn: u64,
    face_on: bool,
    blink_until: Option<Instant>,
    /// a little idle animation of the eyes and when it started
    gesture: Option<(Gesture, Instant)>,
    wink_until: Option<Instant>,
    pin_until: Option<Instant>,
    /// Ctrl+Alt+K: the calculator box once the island is open
    calc_after_open: bool,
    /// the "ask" pill, in island window pixels
    ask_rect: RECT,
    isl_origin: POINT,
    /// the notch body on screen, for hover detection while click-through
    notch: RECT,
    clickthru: bool,
    dwell: Option<Instant>,
    /// where the mouse was on the last poll while it was outside the island
    last_out: Option<POINT>,
    /// files are being dragged over the island (it stays open for them)
    drag_in: bool,
    /// a button is held near the small island: it takes drags for a moment
    drag_probe: bool,
    /// when the last frame of the open / close move was drawn
    anim_last: Option<Instant>,
    /// a box being drawn on Raf to pick files: where it began, where it is
    pick_box: Option<(POINT, POINT)>,
    /// the mouse slid in from the side (along a browser's tab strip): the
    /// island fades away and lets clicks through instead of opening; since when
    ghost: Option<Instant>,
    /// when the last fade-away ended, for fading back in
    ghost_end: Option<Instant>,
    leave_at: Option<Instant>,
    /// first item shown in the list tabs (calendar, clipboard, notes)
    list_scroll: usize,
    list_len: usize,
    /// "copied" flash on the clipboard tab
    copied_at: Option<(usize, Instant)>,
    /// calendar: months away from this one, and the day picked
    cal_off: i32,
    /// Ctrl+Alt+N: keep the island open
    pin_open: bool,
    /// Araçlar: 0 tiles, 1 mixer, 2 games, 3 AI actions
    tool_view: u8,
    /// Futbol: the pages opened from the list, and the match page's sub-tab
    fb_nav: Vec<FbPage>,
    fb_sub: u8,
    wx_sub: u8,
    fb_filter: u8,
    /// a typed to-do waiting for its date and time: (text, day, minutes)
    todo_draft: Option<(String, Option<i64>, Option<i32>)>,
    /// Nova's chat length and error last seen, to tell a new answer from other news
    cal_sel: Option<i64>,
    /// a slider being dragged (its rect and kind) and where it is now, 0..1
    drag: Option<(RECT, Hit)>,
    drag_val: f32,
    slider_press: Spring,
    slider_t: Option<Instant>,
    slider_rect: RECT,
    slider_moving: bool,
    /// the new look: the focus length picked on the ruler, the calendar's month view
    focus_min: u64,
    cal_month: bool,
    /// a short message in the small notch (a file put on the shelf…)
    notice: Option<(String, Instant)>,
    /// Raf: pressed on a file (or the header, None = all) and may drag it out
    shelf_press: Option<(POINT, Option<usize>)>,
    /// when a drag out of the shelf ended, so its button-up is not a click
    dragged_out: Option<Instant>,
    /// Genel's big-clock editor is open
    clock_edit: bool,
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
            tab_drawn: Tab::Home,
            tab_prev: Tab::Home,
            tab_at: None,
            tab_lens: (Spring::default(), Spring::default(), Spring::default()),
            tab_lens_t: None,
            tab_lens_init: false,
            tab_lens_moving: false,
            view_drawn: 0,
            face_on: false,
            blink_until: None,
            gesture: None,
            wink_until: None,
            pin_until: None,
            calc_after_open: false,
            ask_rect: RECT::default(),
            isl_origin: POINT::default(),
            notch: RECT::default(),
            clickthru: false,
            dwell: None,
            last_out: None,
            drag_in: false,
            drag_probe: false,
            anim_last: None,
            pick_box: None,
            ghost: None,
            ghost_end: None,
            leave_at: None,
            list_scroll: 0,
            list_len: 0,
            copied_at: None,
            drag: None,
            cal_off: 0,
            pin_open: false,
            tool_view: 0,
            fb_nav: Vec::new(),
            fb_sub: 0,
            wx_sub: 0,
            fb_filter: 0,
            todo_draft: None,
            cal_sel: None,
            drag_val: 0.0,
            slider_press: Spring::default(),
            slider_t: None,
            slider_rect: RECT::default(),
            slider_moving: false,
            focus_min: 25,
            cal_month: false,
            notice: None,
            shelf_press: None,
            dragged_out: None,
            clock_edit: false,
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

/// Every screen, in Windows' order: (whole area, handle).
pub fn monitors() -> Vec<(RECT, HMONITOR)> {
    unsafe extern "system" fn add(hm: HMONITOR, _: HDC, r: *mut RECT, lp: LPARAM) -> windows::core::BOOL {
        let v = &mut *(lp.0 as *mut Vec<(RECT, HMONITOR)>);
        v.push((*r, hm));
        true.into()
    }
    let mut v: Vec<(RECT, HMONITOR)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut v as *mut _ as isize));
    }
    v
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
        let primary = MonitorFromWindow(tray, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(primary, &mut mi);
        let dpi = match GetDpiForWindow(tray) {
            0 => 96,
            d => d,
        };
        let set = state::settings();
        // another screen chosen in the settings: its own taskbar, size and DPI
        if let Some(&(rect, hm)) = (set.monitor > 0).then(|| monitors()).as_ref().and_then(|m| m.get(set.monitor as usize - 1)) {
            if hm != primary {
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                let mut tb2 = RECT { left: rect.left, top: rect.bottom - (tb.bottom - tb.top), right: rect.right, bottom: rect.bottom };
                let mut prev: Option<HWND> = None;
                while let Ok(w2) = FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
                    if MonitorFromWindow(w2, MONITOR_DEFAULTTONEAREST) == hm {
                        let _ = GetWindowRect(w2, &mut tb2);
                        break;
                    }
                    prev = Some(w2);
                }
                return Some(Env { tb: tb2, notify_left: 0, mon: rect, dpi: dx, light: state::light_taskbar(), set });
            }
        }
        Some(Env { tb, notify_left, mon: mi.rcMonitor, dpi, light: state::light_taskbar(), set })
    }
}

/// Where Tepe's taskbar goes: (Windows taskbar's area, the screen, DPI).
pub fn bar_env() -> Option<(RECT, RECT, u32)> {
    env().map(|e| (e.tb, e.mon, e.dpi))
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

fn fmt_dur(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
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
        || UI.with(|u| u.borrow().pin_open || u.borrow().drag_in || u.borrow().pin_until.is_some_and(|p| Instant::now() < p))
}

// ---- fonts ------------------------------------------------------------------

struct Fonts {
    title: Font,
    title_big: Font,
    sub: Font,
    thin: Font,
    small: Font,
    mono: Font,
    label: Font,
    big_num: Font,
    big_left: Font,
    lyric: Font,
    body: Font,
    icon: Font,
    icon_big: Font,
    small_icon: Font,
    sym: Font,
    sym_big: Font,
    clock: Font,
    /// the new look: small monospaced capitals, huge numbers, bold headlines
    caps: Font,
    caps_bold: Font,
    huge: Font,
    hero: Font,
    mid: Font,
}

thread_local! {
    /// the strip and the (resizable) island may need two sizes
    static FONTS: RefCell<Vec<(u32, std::rc::Rc<Fonts>)>> = const { RefCell::new(Vec::new()) };
}

impl Fonts {
    /// Fonts for this DPI, made once and reused every frame.
    fn get(dpi: u32) -> std::rc::Rc<Fonts> {
        FONTS.with(|f| {
            let mut f = f.borrow_mut();
            if let Some((_, fs)) = f.iter().find(|(d, _)| *d == dpi) {
                return fs.clone();
            }
            let fs = std::rc::Rc::new(Fonts::new(dpi));
            if f.len() >= 2 {
                f.remove(0);
            }
            f.push((dpi, fs.clone()));
            fs
        })
    }

    fn new(dpi: u32) -> Fonts {
        let s = |v: i32| v * dpi as i32 / 96;
        // Segoe UI Variable: Windows 11's UI font, full Turkish coverage
        let text = w!("Segoe UI Variable Text");
        let disp = w!("Segoe UI Variable Display");
        let ic = w!("Segoe Fluent Icons");
        let mono = w!("Consolas");
        // a size up from before: easier to read at a glance
        Fonts {
            title: Font::new(s(14), 600, text),
            title_big: Font::new(s(17), 600, disp),
            sub: Font::new(s(13), 400, text),
            thin: Font::new(s(13), 300, w!("Segoe UI Light")),
            small: Font::new(s(12), 400, text),
            mono: Font::new(s(12), 400, mono),
            label: Font::new(s(12), 600, text),
            big_num: Font::new(s(21), 600, disp),
            big_left: Font::new(s(29), 600, disp),
            lyric: Font::new(s(18), 600, disp),
            body: Font::new(s(14), 400, text),
            icon: Font::new(s(14), 400, ic),
            icon_big: Font::new(s(17), 400, ic),
            small_icon: Font::new(s(12), 400, ic),
            sym: Font::new(s(15), 400, w!("Segoe UI Symbol")),
            sym_big: Font::new(s(34), 400, w!("Segoe UI Symbol")),
            clock: Font::new(s(40), 600, disp),
            caps: Font::new(s(12), 400, mono),
            caps_bold: Font::new(s(12), 700, mono),
            huge: Font::new(s(60), 600, disp),
            hero: Font::new(s(23), 700, disp),
            mid: Font::new(s(30), 600, disp),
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
}

fn level_color(level: Option<u8>, charging: bool, fg: u32) -> u32 {
    match level {
        _ if charging => 0x5AD15A,
        Some(l) if l <= 15 => 0xFF5A5A,
        Some(l) if l <= 30 => 0xFFB340,
        _ => fg,
    }
}

fn strip_color(level: Option<u8>, charging: bool, fg: u32) -> u32 {
    if charging {
        return 0x5AD15A;
    }
    match level {
        None => fg,
        Some(l) if l >= 60 => fg,
        Some(l) if l >= 30 => crate::canvas::lerp_color(fg, 0xFFC83D, (60 - l) as f32 / 30.0),
        Some(l) if l > 10 => crate::canvas::lerp_color(0xFFC83D, 0xFF4D4D, (30 - l) as f32 / 20.0),
        Some(_) => 0xFF4D4D,
    }
}

fn items(b: &[Battery], fg: u32) -> Vec<Item> {
    b.iter()
        .map(|b| {
            let (text, alpha) = match b.level {
                None => ("–".to_string(), 0.45),
                Some(l) => (format!("%{l}"), 1.0),
            };
            let color = strip_color(b.level, b.charging, fg);
            Item { icon: kind_icon(b.kind), text, color, alpha }
        })
        .collect()
}

fn item_w(c: &Canvas, it: &Item, f: &Fonts, si: &dyn Fn(i32) -> i32) -> i32 {
    c.measure(it.icon, &f.icon) + si(4) + c.measure(&it.text, &f.thin)
}

#[allow(clippy::too_many_arguments)]
fn draw_item(c: &mut Canvas, it: &Item, x: i32, y: i32, h: i32, _fg: u32, a: f32, f: &Fonts, si: &dyn Fn(i32) -> i32) {
    let iw = c.measure(it.icon, &f.icon);
    c.text(x, y, iw + 2, h, it.icon, &f.icon, it.color, a * it.alpha, Align::Left);
    let tx = x + iw + si(4);
    let tw = c.measure(&it.text, &f.thin);
    c.text(tx, y, tw + 2, h, &it.text, &f.thin, it.color, a * it.alpha, Align::Left);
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

/// Claude's status light.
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
#[allow(clippy::too_many_arguments)]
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

/// A small line chart of the last samples (0..100).
#[allow(clippy::too_many_arguments)]
fn sparkline(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, data: &[f32], color: u32, lw: f32, a: f32) {
    if data.len() < 2 {
        return;
    }
    let n = 40.0;
    let step = w / (n - 1.0);
    let x0 = x + w - step * (data.len() as f32 - 1.0);
    let pt = |i: usize| (x0 + step * i as f32, y + h - h * (data[i] / 100.0).clamp(0.0, 1.0));
    for i in 1..data.len() {
        let (a1, b1) = pt(i - 1);
        let (a2, b2) = pt(i);
        c.line(a1, b1, a2, b2, lw, color, a);
    }
}

// ---- Nova's face ------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Calm,
    Music,
    Work,
    Alert,
    Happy,
    Sleep,
}

fn mood(media: Option<&Media>, busy: Option<CState>) -> Mood {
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

/// Little things Nova does now and then while nothing else is going on.
#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    LookAround,
    LookUp,
    Roll,
    Bounce,
    Shake,
    Surprised,
    Sleepy,
    Wink,
    Happy,
    Squint,
    Love,
}

const GESTURES: [Gesture; 11] = [
    Gesture::LookAround,
    Gesture::LookUp,
    Gesture::Roll,
    Gesture::Bounce,
    Gesture::Shake,
    Gesture::Surprised,
    Gesture::Sleepy,
    Gesture::Wink,
    Gesture::Happy,
    Gesture::Squint,
    Gesture::Love,
];

impl Gesture {
    fn secs(self) -> f32 {
        match self {
            Gesture::LookAround => 2.4,
            Gesture::Roll => 1.6,
            Gesture::Sleepy => 2.0,
            Gesture::Love => 1.8,
            _ => 1.3,
        }
    }
}

/// A cheap random number from the clock (xorshift).
fn rand(n: usize) -> usize {
    use std::sync::atomic::AtomicU64;
    static S: AtomicU64 = AtomicU64::new(0);
    let mut x = S.load(Ordering::Relaxed);
    if x == 0 {
        x = now_filetime() as u64 | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    S.store(x, Ordering::Relaxed);
    (x % n as u64) as usize
}

/// The running gesture and its progress 0..1, if any.
fn gesture_now() -> Option<(Gesture, f32)> {
    UI.with(|u| {
        let mut u = u.borrow_mut();
        let (g, at) = u.gesture?;
        let k = at.elapsed().as_secs_f32() / g.secs();
        if k >= 1.0 {
            u.gesture = None;
            return None;
        }
        Some((g, k))
    })
}

/// A heart made of two round lobes and two thick strokes to the tip.
fn heart(c: &mut Canvas, x: f32, y: f32, s: f32, col: u32, a: f32) {
    let r = s * 0.34;
    for side in [-1.0f32, 1.0] {
        let lx = x + side * r * 1.05;
        let ly = y - r * 0.4;
        c.fill_rrect(lx - r, ly - r, r * 2.0, r * 2.0, r, col, a);
        c.line(lx, ly, x, y + s * 0.62, r * 1.8, col, a);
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
        _ => (0xEAF4FF, 0x7FB8FF),
    };
    let gap = 5.2 * u;
    let (mut ox, mut oy) = (0.0, 0.0);
    match md {
        Mood::Music => oy = (t * 4.2).sin() * 0.9 * u,
        Mood::Work => ox = (t * 1.6).sin() * 2.2 * u,
        Mood::Alert => ox = (t * 22.0).sin() * 0.35 * u,
        _ => {}
    }
    let (ew, mut eh) = match md {
        Mood::Alert => (3.4 * u, 6.4 * u),
        Mood::Work => (3.0 * u, 4.6 * u),
        _ => (3.0 * u, 5.6 * u),
    };
    // idle gestures only while Nova has nothing else to show
    let g = gesture_now().filter(|_| matches!(md, Mood::Calm | Mood::Music));
    let mut ew = ew;
    let (mut g_happy, mut g_wink, mut g_squint, mut g_love) = (false, false, false, false);
    if let Some((g, k)) = g {
        let tau = std::f32::consts::TAU;
        let e = (k * std::f32::consts::PI).sin(); // 0 → 1 → 0
        let on = e > 0.25;
        match g {
            Gesture::LookAround => {
                ox += (k * tau).sin() * 3.0 * u;
                oy -= e * 0.6 * u;
            }
            Gesture::LookUp => {
                oy -= e * 2.2 * u;
                ox += e * 1.2 * u;
            }
            Gesture::Roll => {
                ox += (k * tau).sin() * 2.2 * u * e.max(0.4);
                oy -= (k * tau).cos() * 2.2 * u * e.max(0.4);
            }
            Gesture::Bounce => oy -= (k * 3.0 * std::f32::consts::PI).sin().abs() * 2.6 * u * (1.0 - k),
            Gesture::Shake => ox += (k * 3.0 * tau).sin() * 1.8 * u * e,
            Gesture::Surprised => {
                ew *= 1.0 + 0.45 * e;
                eh *= 1.0 + 0.2 * e;
            }
            Gesture::Sleepy => eh *= 1.0 - 0.7 * e,
            Gesture::Wink => g_wink = on,
            Gesture::Happy => g_happy = on,
            Gesture::Squint => g_squint = on,
            Gesture::Love => g_love = on,
        }
    }
    if blink {
        eh = 0.9 * u;
    }
    for (i, side) in [-1.0f32, 1.0].iter().enumerate() {
        let ex = cx + side * gap + ox;
        let ey = cy + oy;
        if g_love {
            c.glow(ex - ew, ey - eh, ew * 2.0, eh * 2.0, ew, 3.2 * u, 0xFF5C8A, a * 0.28);
            let beat = 1.0 + 0.12 * (t * 9.0).sin();
            heart(c, ex, ey - 0.6 * u, 4.2 * u * beat, 0xFF7AA2, a);
            continue;
        }
        c.glow(ex - ew, ey - eh, ew * 2.0, eh * 2.0, ew, 3.2 * u, glow, a * 0.22);
        if g_squint {
            // > <
            let k = 2.0 * u;
            let dir = if i == 0 { 1.0 } else { -1.0 };
            c.line(ex - dir * k, ey - k, ex + dir * k * 0.6, ey, 1.4 * u, col, a);
            c.line(ex + dir * k * 0.6, ey, ex - dir * k, ey + k, 1.4 * u, col, a);
            continue;
        }
        let happy = md == Mood::Happy || g_happy || ((wink || g_wink) && i == 1);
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
    let hh = (e.tb.bottom - e.tb.top).max(1);

    let Some(m) = Canvas::new(1, 1) else { return false };
    let rows = if its.len() >= 2 { 2 } else { 1 };
    let widths: Vec<i32> = its.iter().map(|it| item_w(&m, it, &f, &si)).collect();
    let cols: Vec<i32> = widths.chunks(rows).map(|ch| ch.iter().copied().max().unwrap_or(0)).collect();
    let batt_w: i32 = cols.iter().sum::<i32>() + si(10) * (cols.len() as i32 - 1).max(0);
    drop(m);

    let pad = si(5);
    let lh = si(16);
    let csz = (hh - si(16)).max(si(16));
    let cover_w = if media.is_some() { csz } else { 0 };
    let gap = if media.is_some() && !its.is_empty() { si(8) } else { 0 };
    let right = if its.is_empty() { pad } else { si(8) };
    let left = if media.is_some() { pad } else { si(8) };
    let total = left + cover_w + gap + batt_w + right;

    let Some(mut c) = Canvas::new(total, hh) else { return false };
    // alpha 1 everywhere: invisible, but the whole strip takes clicks
    c.clear(0x0100_0000);
    if !e.set.custom_bar {
        c.glass_chip(1.0, si(4) as f32, (total - si(2)) as f32, (hh - si(8)) as f32, si(8) as f32, fg, if e.light { 0.6 } else { 0.9 });
    }
    if let Some(md) = &media {
        let x = left;
        let cy = ((hh - csz) / 2) as f32;
        if e.set.cover {
            let r = si(6) as f32;
            draw_cover(&mut c, cover.as_deref(), x as f32, cy, csz as f32, r, e.light, &f.icon, 1.0);
            if !md.playing {
                c.fill_rrect(x as f32, cy, csz as f32, csz as f32, r, BLACK, 0.45);
                c.text(x, cy as i32, csz, csz, ICON_PAUSE, &f.icon, WHITE, 1.0, Align::Center);
            }
        } else {
            let g = if md.playing { ICON_MUSIC } else { ICON_PAUSE };
            let a = if md.playing { 1.0 } else { 0.6 };
            c.text(x, cy as i32, csz, csz, g, &f.icon, fg, a, Align::Center);
        }
    }

    let mut x = left + cover_w + gap;
    let ys = if rows == 2 {
        let y0 = (hh - lh * 2) / 2;
        [y0, y0 + lh]
    } else {
        [(hh - lh) / 2, 0]
    };
    for (ci, col) in its.chunks(rows).enumerate() {
        for (ri, it) in col.iter().enumerate() {
            draw_item(&mut c, it, x, ys[ri], lh, fg, 1.0, &f, &si);
        }
        x += cols[ci] + si(10);
    }

    let x0 = if e.set.custom_bar {
        // on the left pill of Tepe's taskbar
        e.tb.left + si(11)
    } else if e.set.bottom_right {
        let anchor = if e.notify_left > 0 { e.notify_left } else { e.tb.right - si(260) };
        anchor - total - si(4)
    } else {
        e.tb.left + si(8)
    };
    c.present(h, x0, e.tb.top);
    crate::taskbar::STRIP_W.store(total, Ordering::Relaxed);
    true
}

// ---- island -----------------------------------------------------------------

#[derive(Clone, Copy, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    /// Analytical damped spring step; returns true while still moving.
    fn step(&mut self, target: f32, omega: f32, zeta: f32, dt: f32) -> bool {
        let dt = dt.min(0.05);
        let d = self.x - target;
        if zeta > 0.9995 {
            let b = self.v + omega * d;
            let e = (-omega * dt).exp();
            self.x = target + (d + b * dt) * e;
            self.v = (self.v - omega * b * dt) * e;
        } else {
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let b = (self.v + zeta * omega * d) / wd;
            let e = (-zeta * omega * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let xp = (d * c + b * s) * e;
            self.x = target + xp;
            self.v = e * wd * (b * c - d * s) - zeta * omega * xp;
        }
        let settled = (self.x - target).abs() < 5e-4 * target.abs().max(1.0) && self.v.abs() < 0.005;
        if settled {
            self.x = target;
            self.v = 0.0;
        }
        !settled
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

enum Lead {
    Media,
    Orb(CState),
    Timer(f32),
    /// a round badge with a Fluent glyph (the shelf, a mode)
    Glyph(&'static str, u32),
}

/// What the small notch says next to the face.
struct Compact {
    lead: Lead,
    title: String,
    dim: bool,
}


fn greeting(hour: u16) -> &'static str {
    match hour {
        5..=11 => "Günaydın",
        12..=17 => "İyi günler",
        18..=22 => "İyi akşamlar",
        _ => "İyi geceler",
    }
}

const TABS: [(Tab, &str, &str, bool); 17] = [
    (Tab::Home, ICON_HOME, "Genel", false),
    (Tab::Music, ICON_MUSIC, "Müzik", false),
    (Tab::Claude, SYM_CLAUDE, "Claude", true),
    (Tab::Gemini, SYM_GEMINI, "Nova", true),
    (Tab::Timer, "\u{E916}", "Odak", false),
    (Tab::Calendar, "\u{E787}", "Ajanda", false),
    (Tab::Clipboard, "\u{E77F}", "Pano", false),
    (Tab::Notes, "\u{E70B}", "Notlar", false),
    (Tab::Tools, "\u{E90F}", "Araçlar", false),
    (Tab::Football, "\u{26BD}", "Futbol", true),
    (Tab::Notifs, "\u{EA8F}", "Bildirim", false),
    (Tab::System, ICON_SYS, "Sistem", false),
    (Tab::Devices, ICON_DEVICES, "Cihazlar", false),
    (Tab::Weather, "\u{26C5}", "Hava", true),
    (Tab::Todo, "\u{E73A}", "Yapılacak", false),
    (Tab::Tray, "\u{E7B8}", "Raf", false),
    (Tab::Modes, "\u{E708}", "Modlar", false),
];

/// The tab bar's order (TABS keeps its order: the hidden-tab bits point into it).
/// Nova and Araçlar are not on the bar any more.
const TAB_ORDER: [Tab; 15] = [
    Tab::Home,
    Tab::Claude,
    Tab::Music,
    Tab::Timer,
    Tab::Calendar,
    Tab::Clipboard,
    Tab::Todo,
    Tab::Tray,
    Tab::Modes,
    Tab::Football,
    Tab::Weather,
    Tab::System,
    Tab::Devices,
    Tab::Notifs,
    Tab::Notes,
];

/// Card background used across the tabs.
fn card(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, r: f32, a: f32) {
    c.surface(x as f32, y as f32, w as f32, h as f32, r, WHITE, 0.07 * a);
    c.stroke_rrect(x as f32, y as f32, w as f32, h as f32, r, 1.0, WHITE, 0.05 * a);
}

type Tile<'a> = (&'a str, String, String, f32, Option<&'a std::collections::VecDeque<f32>>, u32);

thread_local! {
    /// the last glass body drawn, and what it was drawn from
    static GLASS_BODY: RefCell<Option<(GlassKey, Vec<u32>)>> = const { RefCell::new(None) };
}

#[derive(PartialEq)]
struct GlassKey {
    bd: usize,
    size: (i32, i32),
    at: (i32, i32),
    geo: [u32; 6],
    fast: bool,
}

/// The island's glass body. Working it out is most of a frame's cost, but it
/// only changes when the screen copy, the island's size or its veil does:
/// tab switches, scrolling titles and Nova's eyes reuse the last one.
#[allow(clippy::too_many_arguments)]
fn glass_body(c: &mut Canvas, clear: bool, px: f32, pr: f32, pw: f32, ph: f32, b: &std::sync::Arc<crate::glass::Backdrop>, gox: i32, goy: i32, bevel: f32, thick: f32, veil: f32) {
    let key = GlassKey {
        bd: std::sync::Arc::as_ptr(b) as usize,
        size: (c.w, c.h),
        at: (gox, goy),
        geo: [px.to_bits(), pr.to_bits(), pw.to_bits(), ph.to_bits(), bevel.to_bits(), veil.to_bits() ^ thick.to_bits()],
        fast: c.fast,
    };
    let done = GLASS_BODY.with(|g| {
        let mut g = g.borrow_mut();
        if g.as_ref().is_none_or(|(k, _)| *k != key) {
            let Some(mut l) = Canvas::new(c.w, c.h) else { return false };
            l.fast = c.fast;
            l.liquid_glass(px, -pr, pw, ph + pr, pr, b, gox, goy, bevel, thick, veil, 1.0);
            *g = Some((key, l.snapshot()));
        }
        let Some((_, l)) = g.as_ref() else { return false };
        if clear {
            // nothing under it yet (no halo): a straight copy
            c.restore(l);
        } else {
            let w = c.w;
            c.blend(l, w, 0, 1.0);
        }
        true
    });
    if !done {
        c.liquid_glass(px, -pr, pw, ph + pr, pr, b, gox, goy, bevel, thick, veil, 1.0);
    }
}

fn render_island(h: HWND, e: &Env) -> bool {
    // the chosen island size scales everything drawn in it
    let e = &Env { dpi: e.dpi * e.set.scale() / 100, ..*e };
    let si = |v: i32| v * e.dpi as i32 / 96;
    let sf = |v: f32| v * e.dpi as f32 / 96.0;
    let neo = e.set.neo();
    let (media, cover, batts) = snapshot();
    let sessions = claude::snapshot();
    let busy = headline(&sessions).map(|s| s.state);
    let md_face = mood(media.as_ref(), busy);
    let both = e.set.mode == 2;
    let notice = UI.with(|u| u.borrow().notice.clone()).filter(|n| n.1.elapsed() < Duration::from_secs(4));
    let mode_on = crate::modes::active();
    let compact = match headline(&sessions) {
        _ if notice.is_some() => notice.map(|n| Compact { lead: Lead::Glyph("\u{E7B8}", 0x7FB8FF), title: n.0, dim: false }),
        Some(s) => Some(Compact {
            lead: Lead::Orb(s.state),
            title: if s.detail.is_empty() { raw(&s.project) } else { raw(&format!("{} · {}", s.project, crate::i18n::mixed_plain(&s.detail))) },
            dim: false,
        }),
        None if extras::TIMER.lock().unwrap().active() => {
            let tm = extras::TIMER.lock().unwrap();
            let rem = tm.remaining();
            let frac = 1.0 - rem.as_secs_f32() / tm.total.as_secs_f32().max(1.0);
            Some(Compact { lead: Lead::Timer(frac), title: format!("Odak · {}", fmt_dur(rem + Duration::from_millis(999))), dim: !tm.running() })
        }
        None if mode_on.is_some_and(|i| crate::modes::MINUTES[i] == 0) && media.is_none() => mode_on.map(|i| Compact {
            lead: Lead::Glyph(crate::modes::GLYPHS[i], 0xB69CFF),
            title: format!("{} modu", crate::modes::NAMES[i]),
            dim: false,
        }),
        None => media.as_ref().map(|m| Compact {
            lead: Lead::Media,
            // with the taskbar strip on too, the song is already down there
            title: if both {
                String::new()
            } else if let Some(cur) = (neo && e.set.lyrics).then(|| lyrics::at(position(m))).flatten().map(|l| l.0).filter(|l| !l.trim().is_empty()) {
                // the new look sings along in the small notch
                raw(&cur)
            } else if m.artist.trim().is_empty() {
                raw(&m.title)
            } else {
                raw(&format!("{} · {}", m.title, m.artist))
            },
            dim: !m.playing,
        }),
    };
    let f = Fonts::get(e.dpi);

    // ---- compact geometry: [face] [text] [eq + cover / orb]
    let ch = si(32);
    let face_w = si(30);
    let lead = si(20);
    let tw = compact.as_ref().map_or(0, |cp| {
        if cp.title.is_empty() {
            return 0;
        }
        Canvas::new(1, 1).map_or(0, |m| m.measure(&cp.title, &f.title).min(si(if neo { 220 } else { 170 })))
    });
    let is_media = matches!(compact.as_ref().map(|c| &c.lead), Some(Lead::Media));
    let eq_w = if is_media { si(14) } else { 0 };
    // the new look: [cover] [song or lyric] [bars], no face
    let neo_pill = neo && is_media;
    let cw = match &compact {
        Some(_) if neo_pill => si(8) + lead + si(10) + tw + si(10) + eq_w + si(12),
        Some(_) if tw > 0 => si(12) + face_w + si(8) + tw + si(10) + eq_w + lead + si(12),
        Some(_) => si(12) + face_w + si(10) + eq_w + lead + si(12),
        None => si(104),
    };
    // ---- a goal: the notch widens for a few seconds with a bouncing ball, then the score
    let goal_crest = si(34);
    let goal = crate::football::GOAL_FX.lock().unwrap().clone().filter(|g| g.at.elapsed().as_secs_f32() < crate::football::GOAL_FX_SECS);
    let (gk, gcw) = match &goal {
        Some(g) => {
            let el = g.at.elapsed().as_secs_f32();
            let k = (el / 0.35).min((crate::football::GOAL_FX_SECS - el) / 0.45).clamp(0.0, 1.0);
            let k = k * k * (3.0 - 2.0 * k);
            let m = Canvas::new(1, 1);
            let wd = |s: &str, fnt: &Font| m.as_ref().map_or(0, |m| m.measure(s, fnt));
            let (hf, af) = if g.home_scored { (&f.hero, &f.big_num) } else { (&f.big_num, &f.hero) };
            let line = goal_crest * 2 + si(20) + wd(&g.home, hf) + wd(&format!("{} - {}", g.hs, g.aws), &f.mid) + wd(&g.away, af) + si(32);
            (k, si(18) + si(34) + si(14) + line.max(wd("GOOOL!", &f.mid)) + si(22))
        }
        None => (0.0, 0),
    };
    let cw = if gk > 0.0 { lerp(cw as f32, gcw.max(cw) as f32, gk) as i32 } else { cw };
    // and grows taller, room for the crests and a big score
    let ch = if gk > 0.0 { lerp(ch as f32, si(60) as f32, gk) as i32 } else { ch };
    if goal.is_some() {
        unsafe {
            SetTimer(Some(state::overlay()), T_GOAL, 16, None);
        }
    }

    // ---- expanded geometry: fixed, like a small device screen
    let tab = UI.with(|u| u.borrow().tab);
    let ew = si(660).max(cw);
    let eh = si(236);
    let raw_t = UI.with(|u| u.borrow().t);
    let t = if e.set.expand { ease(raw_t) } else { 0.0 };
    // drawing the open island ahead of a move (see prebuild_content)
    let pre = PREBUILD.with(|p| p.get());
    let t = if pre { 1.0 } else { t };

    let pw = lerp(cw as f32, ew as f32, t);
    let ph = lerp(ch as f32, eh as f32, t);
    let pr = lerp(sf(14.0), sf(28.0), t);
    let side = si(30); // room for ears and shadow
    let ww = pw.ceil() as i32 + side * 2;
    let wh = ph.ceil() as i32 + si(26);
    let Some(mut c) = Canvas::new(ww, wh) else { return false };
    c.fast = UI.with(|u| u.borrow().anim_last.is_some()) && IN_ANIM.with(|f| f.get());
    let px = side as f32;
    let pxi = side;
    let pwi = pw as i32;

    let accent = e.set.accent_color(cover.as_ref().map(|c| c.accent));
    let rim = match busy {
        _ if gk > 0.0 => Some(0x5BD68A),
        Some(CState::Permission) => Some(0xF29D2E),
        Some(CState::Working) => Some(0xD9663E),
        Some(CState::Done) => Some(0x3BB25A),
        _ => None,
    };

    // ---- the notch: flat on top, round below, with concave shoulders.
    // Open, it turns to smoked glass tinted by the album art.
    let tint = lerp_color(accent, BLACK, 0.62);
    let c1 = if neo { BLACK } else { lerp_color(BLACK, tint, t) };
    let c2 = if neo { BLACK } else { lerp_color(BLACK, 0x0C0B0D, t) };
    let alpha = if neo { 1.0 } else { lerp(1.0, 0.97, t) };
    let glass = e.set.glass();
    if !glass {
        c.shadow(px + pr, ph * 0.4, pw - pr * 2.0, ph * 0.6, pr, sf(16.0), 0.5);
    }
    let k = 0.55 + 0.45 * (secs() * 3.0).sin();
    if let Some(rc) = rim {
        // a soft halo all the way round
        c.glow(px, -pr, pw, ph + pr, pr, sf(10.0), rc, 0.45 * k);
    }
    // Cam: the screen under the island, blurred (glass.rs), as its body
    let (gox, goy) = ((e.mon.left + e.mon.right) / 2 - ww / 2, e.mon.top);
    if glass {
        let full_w = ew + side * 2;
        let area = RECT { left: (e.mon.left + e.mon.right) / 2 - full_w / 2, top: e.mon.top, right: (e.mon.left + e.mon.right) / 2 + full_w / 2, bottom: e.mon.top + eh + side };
        crate::glass::want(h, true, area);
    } else {
        crate::glass::want(h, false, RECT::default());
    }
    if glass {
        // Liquid Glass (glass.rs, Canvas::liquid_glass): whatever is on the
        // screen under the island, seen through a slab with a round bevel
        // that bends it at the rim; the flat middle is veiled so white text
        // reads on any wall, darker the lighter the wall. Cards and buttons
        // inside become glass too (Canvas::surface).
        // while it moves the copy of the screen is left alone (taking one
        // makes Windows redraw the island and costs a frame); fully open it
        // follows what is behind more closely
        if !pre {
            crate::glass::set_moving(t > 0.0 && t < 1.0);
            crate::glass::set_open(t >= 1.0);
        }
        match crate::glass::current() {
            Some(b) => {
                // the same veil all the way open, so its full-size copy is made once
                let veil = crate::glass::body_veil(b.light);
                let bevel = lerp(sf(9.0), sf(22.0), t).min(ph * 0.45);
                crate::state::perf::time("camgövde", || glass_body(&mut c, rim.is_none(), px, pr, pw, ph, &b, gox, goy, bevel, sf(30.0), veil));
                c.glass = Some(crate::canvas::Glass { bd: b, ox: gox, oy: goy, veil, unit: sf(1.0) });
            }
            None => c.fill_rrect_vgrad(px, -pr, pw, ph + pr, pr, 0x16161A, 0x08080A, 0.8),
        }
        c.stroke_rrect(px + 0.5, -pr, pw - 1.0, ph + pr - 0.5, pr, sf(1.0), WHITE, 0.16);
    } else {
        // top to bottom, darker below
        c.fill_rrect_vgrad(px, -pr, pw, ph + pr, pr, c1, c2, alpha);
    }
    if let Some(rc) = rim {
        // and a colored edge on the sides and bottom
        c.stroke_rrect(px, -pr, pw, ph + pr, pr, sf(1.6), rc, 0.6 + 0.35 * k);
    }

    let mut hits: Vec<(RECT, Hit)> = Vec::new();
    let cx_c = pxi + (pwi - cw) / 2;
    let ex = pxi + (pwi - ew) / 2;

    // ---- compact content, fading out as the notch opens
    let ac = (1.0 - t / 0.35).clamp(0.0, 1.0);
    let (ac, ag) = (ac * (1.0 - gk), ac * gk);
    if let (Some(g), true) = (&goal, ag > 0.0) {
        let el = g.at.elapsed().as_secs_f32();
        let x0 = cx_c + si(18);
        let bs = si(34);
        // the ball bounces in, then keeps a small hop
        let amp = if el < 1.4 { sf(9.0) } else { sf(3.0) };
        let hop = ((el * 7.0).sin()).abs() * amp;
        let squash = if hop < sf(0.8) { sf(3.0) } else { 0.0 };
        let by = (ch - bs) as f32 / 2.0 + sf(3.0) - hop;
        c.text(x0 - squash as i32 / 2, by as i32, bs + squash as i32, bs, "\u{26BD}", &f.sym_big, WHITE, ag, Align::Center);
        // its shadow on the floor of the notch
        let sw = sf(18.0) - hop;
        c.fill_rrect(x0 as f32 + (bs as f32 - sw) / 2.0, (ch - si(7)) as f32, sw, sf(2.5), sf(1.2), 0x5BD68A, 0.35 * ag);
        let tx = x0 + bs + si(14);
        let intro = (1.0 - (el - 1.3) / 0.3).clamp(0.0, 1.0);
        if intro > 0.0 {
            let pop = 1.0 - (1.0 - (el / 0.4).min(1.0)).powi(2);
            c.text(tx, 0, cw, ch, "GOOOL!", &f.mid, 0x5BD68A, ag * intro * pop, Align::Left);
        }
        let la = ag * (1.0 - intro);
        if la > 0.0 {
            let (hf, af) = if g.home_scored { (&f.hero, &f.big_num) } else { (&f.big_num, &f.hero) };
            let (ha, aa) = if g.home_scored { (1.0, 0.6) } else { (0.6, 1.0) };
            let score = format!("{} - {}", g.hs, g.aws);
            let ls = goal_crest as f32;
            let ly = (ch as f32 - ls) / 2.0;
            let crest = |c: &mut Canvas, id: &str, x: i32, a: f32| match crate::football::logo(id) {
                Some(lg) => c.image(&lg, x as f32, ly, ls, 0.0, a),
                None => c.surface(x as f32 + ls * 0.12, ly + ls * 0.12, ls * 0.76, ls * 0.76, ls * 0.38, WHITE, 0.15 * a),
            };
            let mut x = tx;
            crest(&mut c, &g.home_id, x, la * ha);
            x += goal_crest + si(10);
            let w1 = c.measure(&raw(&g.home), hf);
            c.text(x, 0, w1 + si(2), ch, &raw(&g.home), hf, WHITE, la * ha, Align::Left);
            x += w1 + si(16);
            let w2 = c.measure(&score, &f.mid);
            c.text(x, 0, w2 + si(2), ch, &score, &f.mid, 0x5BD68A, la, Align::Left);
            x += w2 + si(16);
            let w3 = c.measure(&raw(&g.away), af);
            c.text(x, 0, w3 + si(2), ch, &raw(&g.away), af, WHITE, la * aa, Align::Left);
            x += w3 + si(10);
            crest(&mut c, &g.away_id, x, la * aa);
        }
    }
    if ac > 0.0 && neo_pill {
        let cp = compact.as_ref().unwrap();
        let a = if cp.dim { 0.55 } else { 1.0 };
        let ly = (ch - lead) as f32 / 2.0;
        draw_cover(&mut c, cover.as_deref(), (cx_c + si(8)) as f32, ly, lead as f32, sf(6.0), false, &f.icon, ac);
        let x = cx_c + si(8) + lead + si(10);
        if tw > 0 {
            scroll_text(&mut c, x, 0, tw, ch, &cp.title, &f.title, WHITE, ac * a, e.dpi);
        }
        let playing = media.as_ref().is_some_and(|m| m.playing);
        draw_eq(&mut c, (x + tw + si(10)) as f32, ly + sf(5.0), (lead - si(10)) as f32, sf(2.0), accent, playing, ac);
    } else if ac > 0.0 {
        let fx = if compact.is_some() { (cx_c + si(12) + face_w / 2) as f32 } else { (cx_c + cw / 2) as f32 };
        draw_face(&mut c, fx, ch as f32 / 2.0, sf(1.6), md_face, ac, &f);
        if let Some(cp) = &compact {
            let x = cx_c + si(12) + face_w + si(8);
            let a = if cp.dim { 0.55 } else { 1.0 };
            if tw > 0 {
                scroll_text(&mut c, x, 0, tw, ch, &cp.title, &f.title, WHITE, ac * a, e.dpi);
            }
            let lx = (x + tw + if tw > 0 { si(10) } else { si(2) }) as f32;
            let ly = (ch - lead) as f32 / 2.0;
            match cp.lead {
                Lead::Media => {
                    let playing = media.as_ref().is_some_and(|m| m.playing);
                    draw_eq(&mut c, lx, ly + sf(5.0), (lead - si(10)) as f32, sf(2.0), accent, playing, ac);
                    draw_cover(&mut c, cover.as_deref(), lx + eq_w as f32, ly, lead as f32, sf(6.0), false, &f.icon, ac);
                }
                Lead::Timer(fr) => {
                    let d = (lead - si(4)) as f32;
                    let (ox, oy) = (lx + sf(2.0), ly + sf(2.0));
                    c.fill_rrect(ox, oy, d, d, d / 2.0, WHITE, 0.16 * ac);
                    let k = d * (1.0 - fr.clamp(0.0, 1.0)).max(0.2);
                    c.fill_rrect(ox + (d - k) / 2.0, oy + (d - k) / 2.0, k, k, k / 2.0, 0xF7B08C, ac);
                }
                Lead::Orb(st) => draw_orb(&mut c, lx + eq_w as f32 + sf(2.0), ly + sf(2.0), (lead - si(4)) as f32, st, ac, &f.small),
                Lead::Glyph(g, col) => {
                    let d = (lead - si(2)) as f32;
                    c.fill_rrect(lx + sf(1.0), ly + sf(1.0), d, d, d / 2.0, col, 0.22 * ac);
                    c.text(lx as i32 + si(1), ly as i32 + si(1), d as i32, d as i32, g, &f.small_icon, col, ac, Align::Center);
                }
            }
        }
    }

    // ---- expanded: header, left status column, content, tab bar
    let ae = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    // While the island opens or closes, all of this is drawn once, fully
    // shown, and then only laid over each frame at its fade: drawing it
    // anew every frame took most of the frame.
    let moving = UI.with(|u| u.borrow().anim_last.is_some()) && IN_ANIM.with(|f| f.get());
    let ae_shown = ae;
    let reuse = moving && ae > 0.0 && CONTENT.with(|cc| {
        let cc = cc.borrow();
        let Some((lw, layer, lhits)) = cc.as_ref() else { return false };
        let dx = (ww - lw) / 2;
        c.blend(layer, *lw, dx, ae);
        hits.extend(lhits.iter().map(|(r, k)| (RECT { left: r.left + dx, right: r.right + dx, ..*r }, *k)));
        true
    });
    let build = (moving || pre) && ae > 0.0 && !reuse;
    let mut under: Option<Canvas> = None;
    if build {
        // draw into a clear layer of its own, fully shown
        // as tall as the open island, so nothing near its bottom is cut
        if let Some(mut layer) = Canvas::new(ww, wh.max(eh + si(26))) {
            layer.glass = c.glass.clone();
            std::mem::swap(&mut c, &mut layer);
            under = Some(layer);
        }
    }
    let hits_before = hits.len();
    let ae = if build && under.is_some() { 1.0 } else { ae };
    if ae > 0.0 && !reuse {
        let lt = unsafe { GetLocalTime() };
        // the new look tints the whole island for Müzik (the song's colors) and Odak
        if neo {
            let (cur, prev, p) = UI.with(|u| {
                let u = u.borrow();
                (u.tab, u.tab_prev, u.tab_at.map_or(1.0, |t| ease((t.elapsed().as_secs_f32() / TAB_ANIM_SECS).min(1.0))))
            });
            let w8 = |t: Tab| if cur == t { if prev == t { 1.0 } else { p } } else if prev == t { 1.0 - p } else { 0.0 };
            neo::backdrop(&mut c, e.dpi, (px, -pr, pw, ph + pr, pr), ae * w8(Tab::Music) * if glass { 0.55 } else { 1.0 }, ae * w8(Tab::Timer), cover.as_deref());
        }
        let pad = si(22);
        let hy = si(12);
        let hh = si(16);
        // header: date left, time right, in small caps
        let date = upper(&format!("{} {:02} {}", crate::i18n::day(lt.wDayOfWeek as usize % 7), lt.wDay, crate::i18n::month((lt.wMonth as usize + 11) % 12)));
        let date = match extras::weather_text() {
            Some(w) => format!("{date}  /  {}", upper(&w)),
            None => date,
        };
        if tab != Tab::Home && !neo {
            c.text(ex + pad, hy, si(320), hh, &date, &f.label, WHITE, ae * 0.55, Align::Left);
        }
        let clock = format!("{:02}:{:02}", lt.wHour, lt.wMinute);
        // Genel shows the time big; the header keeps it everywhere else
        if tab != Tab::Home && !neo {
            c.text(ex + ew - pad - si(80), hy, si(80), hh, &clock, &f.label, WHITE, ae * 0.75, Align::Right);
        }
        // the PC's volume: in the header just left of the clock, or on Genel
        // at the right edge, level with the greeting beside the big clock
        let vw = si(120);
        let vol_x = if tab == Tab::Home { ex + ew - pad - vw } else { ex + ew - pad - c.measure(&clock, &f.label) - si(16) - vw };
        if !neo {
            let lv = *audio::LEVELS.lock().unwrap();
            let vx = vol_x;
            let (vy, vh) = if tab == Tab::Home { (si(38) + si(17) - (hh + si(10)) / 2, hh + si(10)) } else { (hy - si(5), hh + si(10)) };
            let ic = si(18);
            let icon = if lv.muted { ICON_MUTE } else { ICON_VOL };
            c.text(vx, vy, ic, vh, icon, &f.small_icon, WHITE, ae * 0.7, Align::Center);
            hits.push((RECT { left: vx, top: vy, right: vx + ic, bottom: vy + vh }, Hit::Mute));
            let v = dragged(Hit::Vol(false)).unwrap_or(if lv.muted { 0.0 } else { lv.master });
            let (x1, w1) = (vx + ic + si(6), vw - ic - si(6));
            slider(&mut c, x1, vy, w1, vh, v, WHITE, ae * 0.9, sf(0.85));
            hits.push((RECT { left: x1 - si(4), top: vy, right: x1 + w1 + si(4), bottom: vy + vh }, Hit::Vol(false)));
        }

        // left column: Nova and one big number
        // (Futbol takes the whole width, like a score app)
        let wide = tab == Tab::Football || neo;
        let lw = if wide { -si(18) } else { si(140) };
        if !wide {
            let lcx = ex + pad + lw / 2;
            draw_face(&mut c, lcx as f32, si(80) as f32, sf(5.2), md_face, ae, &f);
            hits.push((RECT { left: lcx - si(50), top: si(44), right: lcx + si(50), bottom: si(116) }, Hit::Face));
            let (big, label, dot) = left_status(tab, &media, &sessions, &batts);
            c.text(ex + pad, si(122), lw, si(36), &big, &f.big_left, WHITE, ae, Align::Center);
            let lbw = c.measure(&label, &f.label);
            let lbx = lcx - (lbw + si(10)) / 2;
            c.fill_rrect(lbx as f32, (si(163)) as f32, sf(6.0), sf(6.0), sf(3.0), dot, ae);
            c.text(lbx + si(10), si(158), lbw + 2, si(16), &label, &f.label, WHITE, ae * 0.7, Align::Left);
        }

        // switching tabs: the pill slides over, the content slides in
        let (prev, tp) = UI.with(|u| {
            let mut u = u.borrow_mut();
            if u.tab_drawn != tab {
                // only when the island is already open, not while it grows
                if ae >= 1.0 {
                    u.tab_prev = u.tab_drawn;
                    u.tab_at = Some(Instant::now());
                    unsafe {
                        SetTimer(Some(state::overlay()), T_TABS, 15, None);
                    }
                }
                u.tab_drawn = tab;
            }
            // a view inside the tab changed (Gün/Ay, a page of the scores…):
            // the content slides in again, the pill stays
            let sig = motion::view_sig(&u);
            if u.view_drawn != sig {
                if ae >= 1.0 && u.tab_at.is_none() {
                    u.tab_prev = tab;
                    u.tab_at = Some(Instant::now());
                    unsafe {
                        SetTimer(Some(state::overlay()), T_TABS, 15, None);
                    }
                }
                u.view_drawn = sig;
            }
            let p = u.tab_at.map_or(1.0, |t| (t.elapsed().as_secs_f32() / TAB_ANIM_SECS).min(1.0));
            (u.tab_prev, ease(p))
        });
        let prev = if tp >= 1.0 { tab } else { prev };

        // tab bar
        let by = eh - si(46);
        let bh = si(32);
        let mut x = ex + pad;
        // the new look opens the settings from the ••• at the top, so its
        // tab bar has no gear
        let gear_x = if neo { ex + ew - pad + si(10) } else { ex + ew - pad - bh };
        // the new look: a "+" on the left (a quick to-do) and the open tab's
        // name in small monospaced capitals
        if neo {
            c.surface(x as f32, by as f32, bh as f32, bh as f32, bh as f32 / 2.0, WHITE, 0.10 * ae);
            c.text(x, by, bh, bh, "\u{E710}", &f.small_icon, WHITE, ae * 0.85, Align::Center);
            hits.push((RECT { left: x, top: by, right: x + bh, bottom: by + bh }, Hit::QuickAdd));
            x += bh + si(8);
        }
        let tab_font = if neo { &f.caps_bold } else { &f.title };
        let tab_name = |n: &str| if neo { upper(n) } else { n.to_string() };
        // tabs share the room left of the gear; the open one widens (and the
        // one before it narrows back while switching)
        let extra_of = |c: &Canvas, t: Tab| c.measure(&tab_name(TABS.iter().find(|x| x.0 == t).map_or("", |x| x.2)), tab_font) + si(14);
        let (ex_new, ex_old) = (extra_of(&c, tab), extra_of(&c, prev));
        let weight = |t: Tab| if t == tab { tp } else if t == prev { 1.0 - tp } else { 0.0 };
        let sel_extra = ex_new.max(ex_old);
        let room = gear_x - si(10) - x;
        // the ones taken away in the settings stay away (Genel and the open one never)
        let shown: Vec<_> = TAB_ORDER
            .iter()
            .filter_map(|o| TABS.iter().enumerate().find(|(_, t)| t.0 == *o))
            .filter(|(i, t)| t.0 == Tab::Home || t.0 == tab || e.set.tabs_hidden & (1 << i) == 0)
            .map(|(_, t)| *t)
            .collect();
        let iw = ((room - sel_extra) / shown.len() as i32).min(si(44));
        let wid = |t: Tab| iw + if t == tab { (ex_new as f32 * tp) as i32 } else if t == prev { (ex_old as f32 * (1.0 - tp)) as i32 } else { 0 };
        let used: i32 = shown.iter().map(|t| wid(t.0)).sum();
        x += (room - used) / 2;
        // the pill glides from the old tab's place to the new one's
        let mut px = x;
        let mut pill_new = None;
        for t in &shown {
            let w = wid(t.0);
            if t.0 == tab {
                pill_new = Some((px, w));
                break;
            }
            px += w;
        }
        let pill_lens = pill_new.map(|(nx, nw)| {
            let (nx, nw) = (nx as f32, nw as f32);
            UI.with(|u| {
                let mut u = u.borrow_mut();
                let now = Instant::now();
                let dt = u.tab_lens_t.map_or(0.016, |t| now.duration_since(t).as_secs_f32()).min(0.05);
                u.tab_lens_t = Some(now);
                // while the island grows or shrinks the tabs move with it: no travel
                if !u.tab_lens_init || ae < 1.0 {
                    u.tab_lens.2 = Spring::default();
                    u.tab_lens.0.v = 0.0;
                    u.tab_lens.1.v = 0.0;
                    u.tab_lens.0.x = nx;
                    u.tab_lens.1.x = nw;
                    u.tab_lens_init = true;
                }
                let mx = u.tab_lens.0.step(nx, 14.0, 0.75, dt);
                let mw = u.tab_lens.1.step(nw, 14.0, 0.75, dt);
                let traveling = (u.tab_lens.0.x - nx).abs() > nw * 0.06;
                let mp = u.tab_lens.2.step(if traveling { 1.0 } else { 0.0 }, 16.0, 0.6, dt);
                let moving = mx || mw || mp;
                u.tab_lens_moving = moving;
                if moving && u.tab_at.is_none() {
                    unsafe {
                        SetTimer(Some(state::overlay()), T_TABS, 15, None);
                    }
                }
                let (x, w, p) = (u.tab_lens.0.x, u.tab_lens.1.x, u.tab_lens.2.x);
                let p_c = p.clamp(-0.12, 1.15);
                let pc = p.clamp(0.0, 1.0);
                let lw = w * (1.0 + 0.12 * p_c);
                let lh = bh as f32 * (1.0 + 0.35 * p_c);
                let lx = x + w / 2.0 - lw / 2.0;
                let ly = by as f32 + bh as f32 / 2.0 - lh / 2.0;
                (lx, ly, lw, lh, pc)
            })
        });
        if let Some((lx, ly, lw, lh, pc)) = pill_lens {
            let base_a = if neo { 0.12 } else { 0.15 } * ae;
            let a = if pc < 0.02 { base_a } else { base_a * (1.0 - pc) };
            c.surface(lx, ly, lw, lh, lh / 2.0, WHITE, a);
        }
        for (tb, icon, name, sym) in shown {
            let sel = tb == tab;
            let w = wid(tb);
            let k = weight(tb);
            let font = if sym { &f.sym } else { &f.icon };
            if k > 0.0 {
                // icon and name side by side, the name fading with the width
                let name = &tab_name(name);
                let gw = c.measure(icon, font);
                let tw2 = c.measure(name, tab_font);
                let gx_full = x + (w - gw - si(6) - tw2) / 2;
                let gx_icon = x + (w - gw) / 2;
                let gx = lerp(gx_icon as f32, gx_full as f32, k) as i32;
                c.text(gx, by, gw + 2, bh, icon, font, WHITE, ae * lerp(0.55, 1.0, k), Align::Left);
                let nx = gx + gw + si(6);
                let nw = (x + w - nx - si(4)).min(tw2 + 2);
                if nw > 0 {
                    // cut softly while it grows or shrinks, no "…"
                    c.text_clip(nx, by, nw, bh, nx, tw2 + 2, name, tab_font, WHITE, ae * k * k, if nw < tw2 { si(8) } else { 0 });
                }
            } else {
                c.text(x, by, w, bh, icon, font, WHITE, ae * 0.55, Align::Center);
            }
            // a dot on Claude / Nova when something is going on there
            let dot = match tb {
                Tab::Claude => rim,
                Tab::Notifs if crate::notifs::UNREAD.load(Ordering::Relaxed) > 0 => Some(0xFF6B6B),
                _ => None,
            };
            if let (Some(d), false) = (dot, sel) {
                c.fill_rrect((x + w / 2 + si(7)) as f32, (by + si(6)) as f32, sf(6.0), sf(6.0), sf(3.0), d, ae);
            }
            hits.push((RECT { left: x, top: by, right: x + w, bottom: by + bh }, Hit::Tab(tb)));
            x += w;
        }
        if let Some((lx, ly, lw, lh, pc)) = pill_lens {
            if pc >= 0.02 {
                let unit = sf(1.0);
                c.lens(lx, ly, lw, lh, lh / 2.0, 0.12 * pc, lerp(1.5, 6.0, pc) * unit, ae);
            }
        }
        if !neo {
            c.text(gear_x, by, bh, bh, ICON_GEAR, &f.icon, WHITE, ae * 0.6, Align::Center);
            hits.push((RECT { left: gear_x, top: by, right: gear_x + bh, bottom: by + bh }, Hit::Settings));
        }

        // content area
        // the new tab's content slides in from the side of the old one
        let ix = |t: Tab| TAB_ORDER.iter().position(|x| *x == t).unwrap_or(0);
        let dx = ((1.0 - tp) * sf(22.0)) as i32 * if ix(tab) >= ix(prev) { 1 } else { -1 };

        let ae_bar = ae;
        let ae = ae * tp;
        let ml = ex + pad + lw + si(18) + dx;
        let mr = ex + ew - pad + dx;
        let mt = si(38);
        let mb = by - si(12);
        let mw = mr - ml;
        let mh = mb - mt;
        let area = neo::Area { l: ml, t: mt, r: mr, b: mb };
        let (cal_month, todo_draft) = UI.with(|u| (u.borrow().cal_month, u.borrow().todo_draft.is_some()));
        match tab {
            Tab::Home if neo => neo::home(&mut c, &f, &mut hits, e.dpi, area, ae, &media, cover.as_deref(), accent),
            // Claude is waiting for a permission: that comes first, on any tab
            _ if crate::permit::first().is_some() => {
                if let Some((_, project, tool, text, _)) = crate::permit::first() {
                    neo::permit(&mut c, &f, &mut hits, e.dpi, area, ae, &project, &tool, &text);
                }
            }
            Tab::Claude if neo && !sessions.is_empty() => neo::claude(&mut c, &f, &mut hits, e.dpi, area, ae, &sessions, md_face),
            Tab::Clipboard if neo => neo::clips(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Tray => neo::shelf(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Modes => neo::modes(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Music if neo => neo::music(&mut c, &f, &mut hits, e.dpi, ex, area, ae, &media, cover.as_deref(), accent, e.set.lyrics),
            Tab::Todo if neo && !todo_draft => neo::todo(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Timer if neo => neo::focus(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Calendar if neo && !cal_month && extras::has_calendar() => neo::agenda(&mut c, &f, &mut hits, e.dpi, area, ae),
            Tab::Home => {
                // the time, big, with the greeting and the day beside it
                let ch2 = si(44);
                let hm = format!("{:02}:{:02}", lt.wHour, lt.wMinute);
                c.text(ml - si(2), mt - si(6), si(160), ch2, &hm, &f.clock, WHITE, ae, Align::Left);
                let gx = ml + c.measure(&hm, &f.clock) + si(14);
                let gw = vol_x - si(14) - gx;
                c.text(gx, mt, gw, si(18), greeting(lt.wHour), &f.title, WHITE, ae * 0.9, Align::Left);
                let mut day = format!("{}, {} {}", crate::i18n::day_full(lt.wDayOfWeek as usize % 7), lt.wDay, crate::i18n::month_full((lt.wMonth as usize + 11) % 12));
                if let Some(w) = extras::weather_text() {
                    day = format!("{day} · {w}");
                }
                c.text(gx, mt + si(18), gw, si(16), &day, &f.sub, WHITE, ae * 0.55, Align::Left);
                // the cards picked in the settings: a full one takes a row, halves pair up
                let size = |i: usize| (e.set.home_sizes >> (2 * i)) & 3;
                let mut rows: Vec<Vec<usize>> = Vec::new();
                let mut open_half: Option<usize> = None;
                for i in crate::state::order(e.set.home_order, HOME_WIDGETS.len()).into_iter().filter(|&i| size(i) > 0 && i != GEMINI_CARD) {
                    if size(i) >= 2 {
                        rows.push(vec![i]);
                    } else if let Some(r) = open_half.take() {
                        rows[r].push(i);
                    } else {
                        open_half = Some(rows.len());
                        rows.push(vec![i]);
                    }
                }
                let top = mt + ch2 + si(4);
                let gap = si(8);
                if rows.is_empty() {
                    c.text(ml, top, mw, si(20), "Kart yok · Ayarlar › Ana sayfa'dan ekle", &f.sub, WHITE, ae * 0.5, Align::Left);
                }
                let vis = rows.len().clamp(1, 2);
                let rh = (mb - top - gap * (vis as i32 - 1)) / vis as i32;
                let start = UI.with(|u| u.borrow().list_scroll).min(rows.len().saturating_sub(vis));
                UI.with(|u| u.borrow_mut().list_len = rows.len().saturating_sub(vis));
                let half = (mw - gap) / 2;
                for (ri, row) in rows.iter().enumerate().skip(start).take(vis) {
                    let y = top + (ri - start) as i32 * (rh + gap);
                    for (k, &wi) in row.iter().enumerate() {
                        let w = if size(wi) >= 2 { mw } else { half };
                        let x = ml + k as i32 * (half + gap);
                        let (x, y, h) = (x, y, rh);
                        card(&mut c, x, y, w, h, sf(14.0), ae);
                        let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
                        match wi {
                            0 => match &media {
                                Some(md) => {
                                    let cs = (h - si(16)).min(si(48));
                                    draw_cover(&mut c, cover.as_deref(), (x + si(8)) as f32, (y + (h - cs) / 2) as f32, cs as f32, sf(8.0), false, &f.icon, ae);
                                    let tx = x + si(8) + cs + si(10);
                                    let bw = si(32);
                                    let room2 = w >= si(220);
                                    let tw2 = x + w - si(10) - if room2 { bw + si(8) } else { 0 } - tx;
                                    scroll_text(&mut c, tx, y + h / 2 - si(19), tw2, si(20), &raw(&md.title), &f.title, WHITE, ae, e.dpi);
                                    scroll_text(&mut c, tx, y + h / 2, tw2, si(18), &raw(&md.artist), &f.sub, WHITE, ae * 0.6, e.dpi);
                                    if room2 {
                                        let bx = x + w - si(10) - bw;
                                        let byy = y + (h - bw) / 2;
                                        c.surface(bx as f32, byy as f32, bw as f32, bw as f32, bw as f32 / 2.0, WHITE, 0.12 * ae);
                                        let g = if md.playing { ICON_PAUSE } else { ICON_PLAY };
                                        c.text(bx, byy, bw, bw, g, &f.icon, WHITE, ae, Align::Center);
                                        hits.push((RECT { left: bx, top: byy, right: bx + bw, bottom: byy + bw }, Hit::Media(Cmd::Toggle)));
                                    }
                                    hits.push((r, Hit::Tab(Tab::Music)));
                                }
                                None => c.text(x, y, w, h, "Şu an bir şey çalmıyor", &f.sub, WHITE, ae * 0.5, Align::Center),
                            },
                            1 => {
                                let (st, line) = match headline(&sessions).or(sessions.first()) {
                                    Some(s) => (s.state, raw(&s.project)),
                                    None if claude::hooks_installed() => (CState::Idle, "Boşta".into()),
                                    None => (CState::Idle, "Bağlı değil".into()),
                                };
                                draw_orb(&mut c, (x + si(12)) as f32, (y + (h - si(14)) / 2) as f32, sf(14.0), st, ae, &f.small);
                                let us = crate::usage::USAGE.lock().unwrap().clone();
                                let lim = if us.ready { format!("Claude · 5 sa {}%{:.0}", if us.exact { "" } else { "~" }, us.window_pct * 100.0) } else { "Claude".into() };
                                mini_text(&mut c, &f, x + si(34), y, w - si(42), h, &lim, &line, ae, e.dpi);
                                hits.push((r, Hit::Tab(Tab::Claude)));
                            }
                            _ => {
                                // the small info cards: icon, a label and one line
                                let (icon, col, label, line, go) = home_info(wi, &batts);
                                c.text(x + si(10), y, si(22), h, icon, &f.icon, col, ae, Align::Center);
                                mini_text(&mut c, &f, x + si(38), y, w - si(46), h, &label, &line, ae, e.dpi);
                                if let Some(tb) = go {
                                    hits.push((r, Hit::Tab(tb)));
                                }
                            }
                        }
                    }
                }
            }            Tab::Music => match &media {
                None => c.text(ml, mt, mw, mh, "Şu an bir şey çalmıyor", &f.sub, WHITE, ae * 0.5, Align::Center),
                Some(md) => {
                    let cs = si(84);
                    draw_cover(&mut c, cover.as_deref(), ml as f32, (mt + si(2)) as f32, cs as f32, sf(14.0), false, &f.icon, ae);
                    let rx = ml + cs + si(16);
                    let rw = mr - rx;
                    scroll_text(&mut c, rx, mt, rw, si(24), &raw(&md.title), &f.title_big, WHITE, ae, e.dpi);
                    scroll_text(&mut c, rx, mt + si(24), rw, si(18), &raw(&md.artist), &f.sub, WHITE, ae * 0.65, e.dpi);
                    let ctl_y = mt + si(44);
                    let bh2 = si(30);
                    let mut bx = rx - si(6);
                    let play = if md.playing { ICON_PAUSE } else { ICON_PLAY };
                    for (g, cmd, bigb) in [(ICON_PREV, Cmd::Prev, false), (play, Cmd::Toggle, true), (ICON_NEXT, Cmd::Next, false)] {
                        let bw = si(36);
                        if bigb {
                            c.surface(bx as f32 + sf(3.0), ctl_y as f32, (bw - si(6)) as f32, bh2 as f32, bh2 as f32 / 2.0, WHITE, 0.12 * ae);
                        }
                        c.text(bx, ctl_y, bw, bh2, g, if bigb { &f.icon_big } else { &f.icon }, WHITE, ae, Align::Center);
                        hits.push((RECT { left: bx, top: ctl_y, right: bx + bw, bottom: ctl_y + bh2 }, Hit::Media(cmd)));
                        bx += bw + si(2);
                    }
                    // the song's own volume (drag the knob); the PC's is in the header
                    let lv = *audio::LEVELS.lock().unwrap();
                    let x = bx + si(12);
                    let ic = si(20);
                    c.text(x, ctl_y, ic, bh2, ICON_MUSIC, &f.icon, WHITE, ae * 0.7, Align::Center);
                    let (x1, w1) = (x + ic + si(8), mr - x - ic - si(8));
                    match dragged(Hit::Vol(true)).or(lv.app) {
                        Some(v) => {
                            slider(&mut c, x1, ctl_y, w1, bh2, v, WHITE, ae, sf(1.0));
                            hits.push((RECT { left: x1 - si(4), top: ctl_y, right: x1 + w1 + si(4), bottom: ctl_y + bh2 }, Hit::Vol(true)));
                        }
                        None => c.text(x1, ctl_y, w1, bh2, "Bu uygulamanın sesi ayarlanamıyor", &f.small, WHITE, ae * 0.35, Align::Left),
                    }
                    // timeline: click anywhere on it to jump there
                    let tl_y = ctl_y + bh2 + si(4);
                    if md.end > 0 {
                        let drag = dragged(Hit::Seek);
                        let frac = drag.unwrap_or(position(md) as f32 / md.end as f32);
                        let tw0 = si(40);
                        let tx0 = rx + tw0;
                        let pw2 = mr - tw0 - tx0;
                        slider(&mut c, tx0, tl_y - si(2), pw2, si(20), frac, lerp_color(accent, WHITE, 0.2), ae, sf(1.0));
                        let shown = drag.map_or(position(md), |v| (md.end as f64 * v as f64) as i64);
                        c.text(rx, tl_y, tw0 - si(6), si(16), &fmt_time(shown), &f.small, WHITE, ae * 0.5, Align::Left);
                        c.text(mr - tw0 + si(6), tl_y, tw0 - si(6), si(16), &fmt_time(md.end), &f.small, WHITE, ae * 0.5, Align::Right);
                        hits.push((RECT { left: tx0, top: tl_y - si(4), right: tx0 + pw2, bottom: tl_y + si(16) }, Hit::Seek));
                    }
                    // lyrics, big and readable
                    let ly = tl_y + si(20);
                    if e.set.lyrics {
                        match lyrics::at(position(md)) {
                            Some((cur, next)) => {
                                c.text(ml, ly, mw, si(24), &raw(&cur), &f.lyric, WHITE, ae, Align::Left);
                                c.text(ml, ly + si(24), mw, si(18), &raw(&next), &f.sub, WHITE, ae * 0.42, Align::Left);
                            }
                            None => c.text(ml, ly + si(6), mw, si(18), "Bu şarkının sözleri bulunamadı", &f.sub, WHITE, ae * 0.32, Align::Left),
                        }
                    }
                }
            },
            Tab::Claude => match headline(&sessions).or(sessions.first()) {
                None => {
                    let (msg, hint) = if claude::hooks_installed() {
                        ("Açık Claude Code oturumu yok", "Bir istek gönderince burada görünür")
                    } else {
                        ("Claude Code bağlı değil", "Ayarlar › Claude Code'a bağla")
                    };
                    // with nothing running, the usage takes the tab
                    let uh = mh - si(24);
                    draw_usage(&mut c, ml, mt, mw, uh, &f, ae, e.dpi);
                    c.text(ml, mb - si(18), mw, si(18), &format!("{msg} · {hint}"), &f.small, WHITE, ae * 0.4, Align::Left);
                }
                Some(s) => {
                    let title = raw(if s.prompt.is_empty() { &s.project } else { &s.prompt });
                    let lw = si(220);
                    scroll_text(&mut c, ml, mt, mw - lw - si(12), si(24), &title, &f.title_big, WHITE, ae, e.dpi);
                    draw_limits(&mut c, mr - lw, mt - si(3), lw, &f, ae, e.dpi);
                    // the latest actions, like a little log
                    let ly = mt + si(30);
                    let lh2 = si(64);
                    card(&mut c, ml, ly, mw, lh2, sf(10.0), ae);
                    c.text(ml + si(10), ly + si(4), mw - si(20), si(16), &upper(&raw(&s.project)), &f.label, WHITE, ae * 0.45, Align::Left);
                    let others = sessions.len().saturating_sub(1);
                    let us = crate::usage::USAGE.lock().unwrap().clone();
                    let mut right = match us.window_start {
                        Some(_) => format!("5 sa: {} token", crate::usage::short(us.window_tokens)),
                        None => String::new(),
                    };
                    if others > 0 {
                        right = if right.is_empty() { format!("+{others} oturum") } else { format!("+{others} oturum · {right}") };
                    }
                    c.text(ml, ly + si(4), mw - si(10), si(16), &right, &f.label, WHITE, ae * 0.45, Align::Right);
                    let lines: Vec<&String> = s.recent.iter().rev().take(2).collect();
                    for (i, l) in lines.iter().rev().enumerate() {
                        let yy = ly + si(22) + i as i32 * si(19);
                        let newest = i + 1 == lines.len();
                        let col = if newest { 0xF7B08C } else { WHITE };
                        c.text(ml + si(10), yy, si(14), si(18), "›", &f.mono, col, ae * 0.8, Align::Left);
                        scroll_text(&mut c, ml + si(24), yy, mw - si(34), si(18), &crate::i18n::mixed(l), &f.mono, WHITE, ae * if newest { 0.95 } else { 0.55 }, e.dpi);
                    }
                    if lines.is_empty() {
                        c.text(ml + si(10), ly + si(26), mw - si(20), si(18), &crate::i18n::mixed(&s.detail), &f.mono, WHITE, ae * 0.7, Align::Left);
                    }
                    // steps
                    let sy = ly + lh2 + si(12);
                    let steps = ["OKU", "DÜZENLE", "TEST", "BİTTİ"];
                    let gap = si(8);
                    let sw = (mw - gap * 3) / 4;
                    for (i, name) in steps.iter().enumerate() {
                        let sx = ml + i as i32 * (sw + gap);
                        let reached = s.state == CState::Done || ((i as u8) <= s.phase && s.state != CState::Idle);
                        let current = i as u8 == s.phase && s.state == CState::Working;
                        let col = if s.state == CState::Done { 0x6CCB5F } else { 0xE8916A };
                        let (bc, ba) = if reached { (col, ae) } else { (WHITE, 0.15 * ae) };
                        c.fill_rrect(sx as f32, sy as f32, sw as f32, sf(3.0), sf(1.5), bc, ba);
                        let a2 = if current { 1.0 } else if reached { 0.7 } else { 0.35 };
                        c.text(sx, sy + si(6), sw, si(16), name, &f.label, WHITE, ae * a2, Align::Left);
                    }
                }
            },
            // the old Nova tab: never shown
            Tab::Gemini => {}
            Tab::System => {
                let s = sysmon::get();
                if !s.ready {
                    c.text(ml, mt, mw, mh, "Ölçülüyor…", &f.sub, WHITE, ae * 0.5, Align::Center);
                } else {
                    let gap = si(8);
                    let tw3 = (mw - gap) / 2;
                    let th = (mh - gap) / 2;
                    let tiles: [Tile; 4] = [
                        ("CPU", format!("%{:.0}", s.cpu), String::new(), s.cpu, Some(&s.hist_cpu), 0x7FB8FF),
                        ("GPU", format!("%{:.0}", s.gpu), format!("{} GB VRAM", gb(s.vram_used)), s.gpu, Some(&s.hist_gpu), 0xB69CFF),
                        (
                            "RAM",
                            format!("{} GB", gb(s.ram_used)),
                            format!("/ {} GB", gb(s.ram_total)),
                            s.ram_used as f32 * 100.0 / s.ram_total.max(1) as f32,
                            None,
                            0x6CCB8F,
                        ),
                        (
                            "DİSK C:",
                            format!("{} GB boş", gb(s.disk_free)),
                            format!("%{:.0} meşgul", s.disk_busy),
                            100.0 - s.disk_free as f32 * 100.0 / s.disk_total.max(1) as f32,
                            None,
                            0xFFB86B,
                        ),
                    ];
                    for (i, (name, val, sub, frac, hist, col)) in tiles.iter().enumerate() {
                        let tx = ml + (i as i32 % 2) * (tw3 + gap);
                        let ty = mt + (i as i32 / 2) * (th + gap);
                        card(&mut c, tx, ty, tw3, th, sf(12.0), ae);
                        c.text(tx + si(10), ty + si(6), si(80), si(14), name, &f.label, WHITE, ae * 0.55, Align::Left);
                        c.text(tx + si(10), ty + si(20), tw3 - si(20), si(26), val, &f.big_num, WHITE, ae, Align::Left);
                        if !sub.is_empty() {
                            c.text(tx, ty + si(6), tw3 - si(10), si(14), sub, &f.small, WHITE, ae * 0.5, Align::Right);
                        }
                        match hist {
                            Some(hs) if hs.len() > 1 => {
                                let v: Vec<f32> = hs.iter().copied().collect();
                                let (sx, sy) = ((tx + tw3 / 2) as f32, (ty + si(24)) as f32);
                                sparkline(&mut c, sx, sy, (tw3 / 2 - si(10)) as f32, (th - si(32)) as f32, &v, *col, sf(1.6), ae);
                            }
                            _ => {
                                let bw = (tw3 - si(20)) as f32;
                                let byy = (ty + th - si(10)) as f32;
                                c.surface((tx + si(10)) as f32, byy, bw, sf(4.0), sf(2.0), WHITE, 0.14 * ae);
                                c.fill_rrect((tx + si(10)) as f32, byy, bw * (frac / 100.0).clamp(0.0, 1.0), sf(4.0), sf(2.0), *col, ae);
                            }
                        }
                    }
                    // network sits under the left column's label
                    let net = format!("↓ {}   ↑ {}", rate(s.net_down), rate(s.net_up));
                    c.text(ex + pad, si(176), lw, si(16), &net, &f.small, WHITE, ae * 0.55, Align::Center);
                }
            }
            Tab::Devices => {
                if batts.is_empty() {
                    c.text(ml, mt, mw, mh, "Bağlı kablosuz cihaz yok", &f.sub, WHITE, ae * 0.5, Align::Center);
                } else {
                    let n = batts.len() as i32;
                    let gap = si(8);
                    let cols = if n <= 3 { n } else { (n + 1) / 2 };
                    let rows = (n + cols - 1) / cols;
                    let cw2 = (mw - gap * (cols - 1)) / cols;
                    let chh = (mh - gap * (rows - 1)) / rows;
                    let tall = rows == 1;
                    for (i, b) in batts.iter().enumerate() {
                        let x = ml + (i as i32 % cols) * (cw2 + gap);
                        let y = mt + (i as i32 / cols) * (chh + gap);
                        card(&mut c, x, y, cw2, chh, sf(12.0), ae);
                        let top = if tall { si(10) } else { si(6) };
                        c.text(x + si(10), y + top, si(22), si(20), kind_icon(b.kind), &f.icon, WHITE, ae * 0.9, Align::Left);
                        scroll_text(&mut c, x + si(32), y + top, cw2 - si(42), si(20), &raw(&b.name), &f.small, WHITE, ae * 0.65, e.dpi);
                        let (num, col) = match b.level {
                            Some(l) => (format!("%{l}"), level_color(Some(l), b.charging, WHITE)),
                            None => ("–".into(), 0x9A9A9A),
                        };
                        let ny = if tall { y + si(42) } else { y + si(24) };
                        let nw = c.measure(&num, &f.big_num);
                        c.text(x + si(10), ny, nw + 2, si(28), &num, &f.big_num, col, ae, Align::Left);
                        if b.charging {
                            c.text(x + si(12) + nw, ny, si(18), si(28), ICON_BOLT, &f.icon, 0x5AD15A, ae, Align::Left);
                        }
                        let bar_w = (cw2 - si(20)) as f32;
                        let byy = (y + chh - si(if tall { 16 } else { 9 })) as f32;
                        c.surface((x + si(10)) as f32, byy, bar_w, sf(4.0), sf(2.0), WHITE, 0.14 * ae);
                        if let Some(l) = b.level {
                            let fill = level_color(Some(l), b.charging, 0x5AD15A);
                            c.fill_rrect((x + si(10)) as f32, byy, bar_w * l as f32 / 100.0, sf(4.0), sf(2.0), fill, ae);
                        }
                    }
                }
            }
            Tab::Timer => {
                let tm = extras::TIMER.lock().unwrap();
                let (active, running, rem, total) = (tm.active(), tm.running(), tm.remaining(), tm.total);
                drop(tm);
                c.text(ml, mt, mw, si(24), "Odak zamanlayıcı", &f.title_big, WHITE, ae, Align::Left);
                let sub = if running {
                    "Odaktasın; bitince Nova haber verir"
                } else if active {
                    "Duraklatıldı"
                } else {
                    "Bir süre seç ve başla"
                };
                c.text(ml, mt + si(24), mw, si(18), sub, &f.sub, WHITE, ae * 0.55, Align::Left);
                // presets
                let py = mt + si(52);
                let ph2 = si(30);
                let gap = si(8);
                let presets = [(5u64, "5 dk"), (15, "15 dk"), (25, "25 dk"), (50, "50 dk")];
                let pw2 = (mw - gap * 3) / 4;
                let prects: Vec<(f32, f32, f32, f32)> = (0..presets.len()).map(|i| ((ml + i as i32 * (pw2 + gap)) as f32, py as f32, pw2 as f32, ph2 as f32)).collect();
                let psel = presets.iter().position(|(min, _)| active && total.as_secs() == min * 60);
                let pslide = motion::select("timer-presets", &prects, psel, None);
                for (i, (min, _)) in presets.iter().enumerate() {
                    let x = ml + i as i32 * (pw2 + gap);
                    if psel != Some(i) || pslide.is_none() {
                        c.fill_rrect(x as f32, py as f32, pw2 as f32, ph2 as f32, ph2 as f32 / 2.0, WHITE, 0.09 * ae);
                    }
                    hits.push((RECT { left: x, top: py, right: x + pw2, bottom: py + ph2 }, Hit::TimerStart(*min)));
                }
                if let Some(s) = &pslide {
                    motion::sel_under(&mut c, s, false, WHITE, 0.22, ae);
                }
                for (i, (_, lbl)) in presets.iter().enumerate() {
                    let x = ml + i as i32 * (pw2 + gap);
                    let k = pslide.map_or(if psel == Some(i) { 1.0 } else { 0.0 }, |s| s.cover(prects[i].0, prects[i].1, prects[i].2, prects[i].3));
                    c.text(x, py, pw2, ph2, lbl, &f.title, WHITE, ae * lerp(0.8, 1.0, k), Align::Center);
                }
                if let Some(s) = &pslide {
                    motion::sel_over(&mut c, s, sf(1.0), ae);
                }
                // progress
                let by2 = py + ph2 + si(16);
                let frac = if active && !total.is_zero() { 1.0 - rem.as_secs_f32() / total.as_secs_f32() } else { 0.0 };
                c.surface(ml as f32, by2 as f32, mw as f32, sf(5.0), sf(2.5), WHITE, 0.14 * ae);
                c.fill_rrect(ml as f32, by2 as f32, mw as f32 * frac.clamp(0.0, 1.0), sf(5.0), sf(2.5), 0xF7B08C, ae);
                if active {
                    let cy2 = by2 + si(14);
                    let bw = si(110);
                    let lbl = if running { "Duraklat" } else { "Devam et" };
                    let sw = motion::swell(motion::key("timer-btn", 0), ml as f32, cy2 as f32, bw as f32, ph2 as f32);
                    let (sx, sy, sw2, sh) = motion::swollen(ml as f32, cy2 as f32, bw as f32, ph2 as f32, sw);
                    c.surface(sx, sy, sw2, sh, sh / 2.0, WHITE, 0.14 * ae);
                    c.text(ml, cy2, bw, ph2, lbl, &f.title, WHITE, ae, Align::Center);
                    hits.push((RECT { left: ml, top: cy2, right: ml + bw, bottom: cy2 + ph2 }, Hit::TimerToggle));
                    let rx = ml + bw + gap;
                    let sw = motion::swell(motion::key("timer-btn", 1), rx as f32, cy2 as f32, bw as f32, ph2 as f32);
                    let (sx, sy, sw2, sh) = motion::swollen(rx as f32, cy2 as f32, bw as f32, ph2 as f32, sw);
                    c.surface(sx, sy, sw2, sh, sh / 2.0, WHITE, 0.07 * ae);
                    c.text(rx, cy2, bw, ph2, "Sıfırla", &f.title, WHITE, ae * 0.8, Align::Center);
                    hits.push((RECT { left: rx, top: cy2, right: rx + bw, bottom: cy2 + ph2 }, Hit::TimerReset));
                }
            }
            Tab::Calendar => {
                if !extras::has_calendar() {
                    c.text(ml, mt + si(8), mw, si(24), "Telefonundaki takvim", &f.title_big, WHITE, ae, Align::Left);
                    c.text(ml, mt + si(34), mw, si(18), "Google ya da iCloud takviminin gizli iCal adresini ekle;", &f.sub, WHITE, ae * 0.55, Align::Left);
                    c.text(ml, mt + si(52), mw, si(18), "etkinlikler 15 dakikada bir güncellenir.", &f.sub, WHITE, ae * 0.55, Align::Left);
                    let (bw, bh3) = (si(130), si(30));
                    let byy = mt + si(84);
                    c.surface(ml as f32, byy as f32, bw as f32, bh3 as f32, sf(15.0), WHITE, 0.14 * ae);
                    c.text(ml, byy, bw, bh3, "Ayarları aç", &f.title, WHITE, ae, Align::Center);
                    hits.push((RECT { left: ml, top: byy, right: ml + bw, bottom: byy + bh3 }, Hit::Settings));
                } else {
                    let loading = extras::EVENTS.lock().unwrap().is_none();
                    let evs = extras::EVENTS.lock().unwrap().clone().unwrap_or_default();
                    let err = extras::CAL_ERROR.lock().unwrap().clone();
                    let (today, _) = extras::today();
                    let (off, sel) = UI.with(|u| {
                        let u = u.borrow();
                        (u.cal_off, u.cal_sel)
                    });
                    // the month shown: this one moved by `off`
                    let (ty, tmo, _) = extras::civil_from_days(today);
                    let tot = ty * 12 + (tmo - 1) + off as i64;
                    let (yy, mm) = (tot.div_euclid(12), tot.rem_euclid(12) + 1);
                    let first = extras::days_from_civil(yy, mm, 1);
                    let next_first = extras::days_from_civil((tot + 1).div_euclid(12), (tot + 1).rem_euclid(12) + 1, 1);
                    let ndays = next_first - first;
                    let lead = extras::weekday(first);
                    let sel = sel.filter(|d| (first..next_first).contains(d)).unwrap_or(if off == 0 { today } else { first });
                    // ---- month grid
                    let gw = si(238);
                    let hh2 = si(20);
                    let gy0 = mt - si(4);
                    let title = format!("{} {}", crate::i18n::month_full((mm - 1) as usize), yy);
                    c.text(ml + si(26), gy0, gw - si(52), hh2, &title, &f.title, WHITE, ae, Align::Center);
                    for (x, glyph, hit) in [(ml, "\u{E76B}", Hit::CalPrev), (ml + gw - si(24), "\u{E76C}", Hit::CalNext)] {
                        c.surface(x as f32, gy0 as f32, si(24) as f32, hh2 as f32, sf(10.0), WHITE, 0.08 * ae);
                        c.text(x, gy0, si(24), hh2, glyph, &f.small_icon, WHITE, ae * 0.8, Align::Center);
                        hits.push((RECT { left: x, top: gy0, right: x + si(24), bottom: gy0 + hh2 }, hit));
                    }
                    let cw = gw / 7;
                    let wy = gy0 + hh2 + si(2);
                    for (i, d) in ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"].iter().enumerate() {
                        c.text(ml + i as i32 * cw, wy, cw, si(14), d, &f.small, WHITE, ae * 0.4, Align::Center);
                    }
                    let gy = wy + si(15);
                    let rows = ((lead + ndays + 6) / 7) as i32;
                    let chh = ((mb + si(4) - gy) / rows).min(si(22));
                    let dia = (cw.min(chh) - si(1)) as f32;
                    let drects: Vec<(f32, f32, f32, f32)> = (0..ndays)
                        .map(|k| {
                            let cell = lead + k;
                            let (cx, cy) = (ml + (cell % 7) as i32 * cw, gy + (cell / 7) as i32 * chh);
                            (cx as f32 + (cw as f32 - dia) / 2.0, cy as f32 + (chh as f32 - dia) / 2.0, dia, dia)
                        })
                        .collect();
                    // the chosen day travels as a lens (today keeps its own fill over it)
                    let dslide = motion::select("cal-day", &drects, Some((sel - first) as usize), Some(dia / 2.0));
                    if let Some(s) = &dslide {
                        motion::sel_under(&mut c, s, false, WHITE, 0.2, ae);
                    }
                    for k in 0..ndays {
                        let cell = lead + k;
                        let (cx, cy) = (ml + (cell % 7) as i32 * cw, gy + (cell / 7) as i32 * chh);
                        let day = first + k;
                        let (ox, oy) = (drects[k as usize].0, drects[k as usize].1);
                        let is_today = day == today;
                        if is_today {
                            c.fill_rrect(ox, oy, dia, dia, dia / 2.0, 0xF7B08C, ae);
                        }
                        let weekend = cell % 7 >= 5;
                        let (tc, ta) = if is_today { (BLACK, 1.0) } else if weekend { (WHITE, 0.55) } else { (WHITE, 0.9) };
                        c.text(cx, cy - si(1), cw, chh, &(k + 1).to_string(), &f.small, tc, ae * ta, Align::Center);
                        if let Some(evt) = evs.iter().find(|e| e.day == day) {
                            let col = if is_today { BLACK } else { extras::CAL_COLORS[evt.cal % extras::CAL_COLORS.len()] };
                            c.fill_rrect((cx + cw / 2) as f32 - sf(1.5), oy + dia - sf(4.5), sf(3.0), sf(3.0), sf(1.5), col, ae);
                        }
                        hits.push((RECT { left: cx, top: cy, right: cx + cw, bottom: cy + chh }, Hit::CalDay(day)));
                    }
                    if let Some(s) = &dslide {
                        motion::sel_over(&mut c, s, sf(1.0), ae);
                    }
                    // ---- the chosen day's events
                    let rx = ml + gw + si(16);
                    let rw = mr - rx;
                    c.surface((rx - si(8)) as f32, mt as f32, 1.0, (mh - si(4)) as f32, 0.0, WHITE, 0.08 * ae);
                    let (_, sm, sd) = extras::civil_from_days(sel);
                    let wd = crate::i18n::day_full((extras::weekday(sel) as usize + 1) % 7);
                    let head = match sel - today {
                        0 => format!("Bugün · {sd} {}", crate::i18n::month_full((sm - 1) as usize)),
                        1 => format!("Yarın · {sd} {}", crate::i18n::month_full((sm - 1) as usize)),
                        _ => format!("{sd} {} {wd}", crate::i18n::month_full((sm - 1) as usize)),
                    };
                    c.text(rx, gy0, rw, hh2, &head, &f.title, WHITE, ae, Align::Left);
                    let ly0 = gy0 + hh2 + si(6);
                    let day_ev: Vec<&extras::Event> = evs.iter().filter(|e| e.day == sel).collect();
                    if let Some(er) = err {
                        c.text(rx, ly0, rw, si(36), &er, &f.sub, 0xFF8A80, ae, Align::Left);
                    } else if loading {
                        c.text(rx, ly0, rw, si(18), "Takvim alınıyor…", &f.sub, WHITE, ae * 0.5, Align::Left);
                    } else if day_ev.is_empty() {
                        c.text(rx, ly0, rw, si(18), "Etkinlik yok", &f.sub, WHITE, ae * 0.45, Align::Left);
                    } else {
                        let rh = si(28);
                        let per = ((mb + si(4) - ly0) / rh).max(1) as usize;
                        let start = UI.with(|u| u.borrow().list_scroll).min(day_ev.len().saturating_sub(per));
                        UI.with(|u| u.borrow_mut().list_len = day_ev.len().saturating_sub(per));
                        for (i, evt) in day_ev.iter().skip(start).take(per).enumerate() {
                            let y = ly0 + i as i32 * rh;
                            card(&mut c, rx, y, rw, rh - si(4), sf(8.0), ae);
                            let cc = extras::CAL_COLORS[evt.cal % extras::CAL_COLORS.len()];
                            c.fill_rrect((rx + si(5)) as f32, (y + si(6)) as f32, sf(3.0), (rh - si(16)) as f32, sf(1.5), cc, ae);
                            let tl = evt.min.map_or("Tüm gün".to_string(), |m| format!("{:02}:{:02}", m / 60, m % 60));
                            c.text(rx + si(14), y, si(52), rh - si(4), &tl, &f.label, WHITE, ae * 0.6, Align::Left);
                            scroll_text(&mut c, rx + si(66), y, rw - si(74), rh - si(4), &raw(&evt.title), &f.body, WHITE, ae, e.dpi);
                        }
                    }
                }
            }
            Tab::Clipboard => {
                let clips = extras::CLIPS.lock().unwrap().clone();
                if clips.is_empty() {
                    c.text(ml, mt + si(30), mw, si(22), "Henüz bir şey kopyalanmadı", &f.title, WHITE, ae * 0.85, Align::Left);
                    c.text(ml, mt + si(52), mw, si(18), "Kopyaladığın yazılar ve resimler burada birikir; tıklayınca yeniden kopyalanır.", &f.sub, WHITE, ae * 0.45, Align::Left);
                    c.text(ml, mt + si(70), mw, si(18), "Yalnız bellekte tutulur, şifre yöneticilerininkiler alınmaz.", &f.sub, WHITE, ae * 0.45, Align::Left);
                } else {
                    let rh = si(34);
                    let per = (mh / rh).max(1) as usize;
                    let start = UI.with(|u| u.borrow().list_scroll).min(clips.len().saturating_sub(per));
                    let flash = UI.with(|u| u.borrow().copied_at.filter(|c| c.1.elapsed() < Duration::from_millis(1200)).map(|c| c.0));
                    UI.with(|u| u.borrow_mut().list_len = clips.len().saturating_sub(per));
                    for (i, clip) in clips.iter().enumerate().skip(start).take(per) {
                        let y = mt + (i - start) as i32 * rh;
                        card(&mut c, ml, y, mw, rh - si(4), sf(9.0), ae);
                        match clip {
                            extras::Clip::Text(t) => {
                                let one: String = t.chars().take(300).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
                                c.text(ml + si(12), y, mw - si(110), rh - si(4), &raw(&one), &f.body, WHITE, ae * 0.9, Align::Left);
                            }
                            extras::Clip::Image(img) => {
                                let ts = rh - si(10);
                                c.image(&img.thumb, (ml + si(6)) as f32, (y + si(3)) as f32, ts as f32, sf(5.0), ae);
                                let lbl = format!("Resim · {}×{}", img.w, img.h);
                                c.text(ml + si(14) + ts, y, mw - si(120) - ts, rh - si(4), &lbl, &f.body, WHITE, ae * 0.9, Align::Left);
                            }
                        }
                        let (lbl, a2) = if flash == Some(i) { ("Kopyalandı", 1.0) } else { ("Kopyala", 0.45) };
                        c.text(mr - si(124), y, si(86), rh - si(4), lbl, &f.label, WHITE, ae * a2, Align::Right);
                        // × forgets it
                        let dx = mr - si(32);
                        c.surface((dx + si(4)) as f32, (y + si(5)) as f32, si(20) as f32, si(20) as f32, sf(10.0), WHITE, 0.08 * ae);
                        c.text(dx + si(4), y + si(5), si(20), si(20), ICON_CLEAR, &f.small_icon, WHITE, ae * 0.7, Align::Center);
                        hits.push((RECT { left: dx, top: y, right: mr, bottom: y + rh - si(4) }, Hit::ClipDel(i)));
                        hits.push((RECT { left: ml, top: y, right: dx, bottom: y + rh - si(4) }, Hit::Copy(i)));
                    }
                }
            }
            Tab::Notifs => {
                crate::notifs::seen();
                let ns: Vec<_> = crate::notifs::NOTIFS.lock().unwrap().iter().cloned().collect();
                if ns.is_empty() {
                    c.text(ml, mt + si(24), mw, si(22), "Bildirim yok", &f.title, WHITE, ae * 0.85, Align::Left);
                    c.text(ml, mt + si(46), mw, si(18), "Goller, kartlar, ilk 11'ler, Claude ve sayaç burada birikir.", &f.sub, WHITE, ae * 0.5, Align::Left);
                } else {
                    let rh = si(36);
                    let per = ((mh + si(4)) / rh).max(1) as usize;
                    let start = UI.with(|u| u.borrow().list_scroll).min(ns.len().saturating_sub(per));
                    UI.with(|u| u.borrow_mut().list_len = ns.len().saturating_sub(per));
                    let now = crate::usage::now_unix();
                    for (i, n) in ns.iter().enumerate().skip(start).take(per) {
                        let y = mt + (i - start) as i32 * rh;
                        let hgt = rh - si(4);
                        card(&mut c, ml, y, mw - si(70), hgt, sf(8.0), ae);
                        use crate::notifs::Icon;
                        let (g, col, font) = match n.icon {
                            Icon::Goal => ("\u{26BD}", 0x5BD68A, &f.sym),
                            Icon::Red => ("", 0xFF4D4D, &f.sym),
                            Icon::Match => ("\u{26BD}", WHITE, &f.sym),
                            Icon::Lineup => ("\u{E716}", 0x7FB8FF, &f.small_icon),
                            Icon::Claude => (SYM_CLAUDE, 0xE8916A, &f.sym),
                            Icon::Battery => ("\u{E850}", 0xF5B83B, &f.small_icon),
                            Icon::Timer => ("\u{E916}", 0xF7B08C, &f.small_icon),
                            Icon::Todo => ("\u{E73A}", 0x9AD0A0, &f.small_icon),
                            Icon::Update => ("\u{E896}", 0x7FB8FF, &f.small_icon),
                        };
                        if g.is_empty() {
                            c.fill_rrect((ml + si(12)) as f32, (y + hgt / 2 - si(6)) as f32, sf(9.0), sf(12.0), sf(2.0), col, ae);
                        } else {
                            c.text(ml + si(6), y, si(22), hgt, g, font, col, ae, Align::Center);
                        }
                        let tx = ml + si(34);
                        let tw = mw - si(70) - si(40) - si(34);
                        c.text(tx, y + si(2), tw, si(16), &crate::i18n::mixed(&n.title), &f.title, WHITE, ae, Align::Left);
                        c.text(tx, y + si(17), tw, si(14), &raw(&crate::i18n::mixed_plain(&n.body).replace('\n', "  ·  ")), &f.small, WHITE, ae * 0.55, Align::Left);
                        let ago = now - n.at;
                        let when = if ago < 60 { "şimdi".to_string() } else if ago < 3600 { format!("{} dk", ago / 60) } else { clock_at(n.at) };
                        c.text(ml + mw - si(70) - si(48), y, si(40), hgt, &when, &f.small, WHITE, ae * 0.45, Align::Right);
                        if n.link.is_some() {
                            hits.push((RECT { left: ml, top: y, right: ml + mw - si(70), bottom: y + hgt }, Hit::NotifOpen(i)));
                        }
                    }
                    let (bw, bh3) = (si(62), si(26));
                    c.surface((mr - bw) as f32, mt as f32, bw as f32, bh3 as f32, sf(13.0), WHITE, 0.1 * ae);
                    c.text(mr - bw, mt, bw, bh3, "Temizle", &f.label, WHITE, ae * 0.85, Align::Center);
                    hits.push((RECT { left: mr - bw, top: mt, right: mr, bottom: mt + bh3 }, Hit::NotifClear));
                }
            }
            Tab::Football if UI.with(|u| !u.borrow().fb_nav.is_empty()) => {
                draw_fb_detail(&mut c, &f, &mut hits, (ml, mt, mr, mb), ae, e.dpi);
            }
            Tab::Football => {
                use crate::football::{Phase, LEAGUES};
                let ms = crate::football::MATCHES.lock().unwrap().clone();
                match ms {
                    None => c.text(ml, mt, mw, mh, "Skorlar alınıyor…", &f.sub, WHITE, ae * 0.5, Align::Center),
                    Some(ms) if ms.is_empty() => {
                        c.text(ml, mt + si(24), mw, si(22), "Takip ettiğin maç yok", &f.title, WHITE, ae * 0.85, Align::Left);
                        c.text(ml, mt + si(46), mw, si(18), "Ayarlar › Futbol'dan lig ve favori takım seç.", &f.sub, WHITE, ae * 0.5, Align::Left);
                        let (bw, bh3) = (si(130), si(30));
                        let byy = mt + si(76);
                        c.surface(ml as f32, byy as f32, bw as f32, bh3 as f32, sf(15.0), WHITE, 0.14 * ae);
                        c.text(ml, byy, bw, bh3, "Ayarları aç", &f.title, WHITE, ae, Align::Center);
                        hits.push((RECT { left: ml, top: byy, right: ml + bw, bottom: byy + bh3 }, Hit::Settings));
                    }
                    Some(ms) => {
                        // grouped by competition like SofaScore: a header, then
                        // each match with the time on the left and the sides stacked
                        let (today, _) = extras::today();
                        let red = 0xFF4D4D;
                        enum Item<'a> {
                            Head(usize, usize),
                            Row(usize, &'a crate::football::Match),
                        }
                        // filter pills, like a score app's top bar
                        let filter = UI.with(|u| u.borrow().fb_filter).min(2);
                        let live_n = ms.iter().filter(|m| m.phase == Phase::Live).count();
                        let fav_n = ms.iter().filter(|m| m.fav).count();
                        let pills = [format!("Tümü {}", ms.len()), format!("Canlı {live_n}"), format!("Favoriler {fav_n}")];
                        let ph = si(22);
                        let mut px = ml;
                        let pws: Vec<i32> = pills.iter().map(|l| c.measure(l, &f.label) + si(22)).collect();
                        let mut frects = Vec::new();
                        let mut fx = ml;
                        for pw in &pws {
                            frects.push((fx as f32, mt as f32, *pw as f32, ph as f32));
                            fx += pw + si(6);
                        }
                        let fcol = if filter == 1 && live_n > 0 { red } else { WHITE };
                        let fslide = motion::select("fb-filter", &frects, Some(filter as usize), None);
                        for (k, pw) in pws.iter().enumerate() {
                            if k as u8 != filter {
                                c.fill_rrect(px as f32, mt as f32, *pw as f32, ph as f32, ph as f32 / 2.0, WHITE, 0.07 * ae);
                            }
                            px += pw + si(6);
                        }
                        if let Some(s) = &fslide {
                            motion::sel_under(&mut c, s, false, fcol, 0.22, ae);
                        }
                        px = ml;
                        for (k, lbl) in pills.iter().enumerate() {
                            let pw = pws[k];
                            if k == 1 && live_n > 0 {
                                c.fill_rrect((px + si(9)) as f32, (mt + ph / 2 - si(3)) as f32, sf(6.0), sf(6.0), sf(3.0), red, ae);
                            }
                            let tx0 = if k == 1 && live_n > 0 { px + si(8) } else { px };
                            let cov = fslide.map_or(0.0, |s| s.cover(frects[k].0, frects[k].1, frects[k].2, frects[k].3));
                            c.text(tx0, mt, pw, ph, lbl, &f.label, WHITE, ae * lerp(0.65, 1.0, cov), Align::Center);
                            hits.push((RECT { left: px, top: mt, right: px + pw, bottom: mt + ph }, Hit::FbFilter(k as u8)));
                            px += pw + si(6);
                        }
                        if let Some(s) = &fslide {
                            motion::sel_over(&mut c, s, sf(1.0), ae);
                        }
                        let keep = |m: &crate::football::Match| match filter {
                            1 => m.phase == Phase::Live,
                            2 => m.fav,
                            _ => true,
                        };
                        let (mt, mh) = (mt + ph + si(8), mh - ph - si(8));
                        let mut order: Vec<usize> = Vec::new();
                        for m in ms.iter().filter(|m| keep(m)) {
                            if !order.contains(&m.league) {
                                order.push(m.league);
                            }
                        }
                        let mut items = Vec::new();
                        for lg in order {
                            let n = ms.iter().filter(|m| m.league == lg && keep(m)).count();
                            items.push(Item::Head(lg, n));
                            items.extend(ms.iter().enumerate().filter(|(_, m)| m.league == lg && keep(m)).map(|(i, m)| Item::Row(i, m)));
                        }
                        let (hh2, rh) = (si(20), si(38));
                        let height = |it: &Item| if matches!(it, Item::Head(..)) { hh2 } else { rh };
                        // how many items fit from each start, to know how far it scrolls
                        let fits = |from: usize| {
                            let mut y = 0;
                            let mut n = 0;
                            for it in &items[from..] {
                                y += height(it);
                                if y > mh + si(4) {
                                    break;
                                }
                                n += 1;
                            }
                            n
                        };
                        let mut last = items.len();
                        while last > 0 && fits(last - 1) + last - 1 >= items.len() {
                            last -= 1;
                        }
                        if items.is_empty() {
                            let msg = if filter == 1 { "Şu an canlı maç yok" } else { "Favori takımının maçı yok" };
                            c.text(ml, mt + si(10), mw, si(20), msg, &f.sub, WHITE, ae * 0.5, Align::Left);
                        }
                        let start = UI.with(|u| u.borrow().list_scroll).min(last);
                        UI.with(|u| u.borrow_mut().list_len = last);
                        let mut y = mt;
                        for it in items.iter().skip(start) {
                            if y + height(it) > mb + si(4) {
                                break;
                            }
                            match it {
                                Item::Head(lg, n) => {
                                    c.fill_rrect(ml as f32, (y + si(5)) as f32, sf(3.0), sf(10.0), sf(1.5), 0xF7B08C, ae);
                                    c.text(ml + si(9), y, mw / 2, hh2, &raw(LEAGUES[*lg].1), &f.label, WHITE, ae * 0.85, Align::Left);
                                    c.text(mr - si(60), y, si(60), hh2, &format!("{n} maç"), &f.small, WHITE, ae * 0.35, Align::Right);
                                }
                                Item::Row(k, m) => {
                                    card(&mut c, ml, y, mw, rh - si(3), sf(8.0), ae);
                                    let hgt = rh - si(3);
                                    // status column: time or minute, and what it means
                                    let sw = si(50);
                                    let (when, wc, sub) = match m.phase {
                                        Phase::Live => (m.clock.clone(), red, "Canlı".to_string()),
                                        Phase::Done => ("MS".to_string(), 0x9A9A9A, String::new()),
                                        Phase::Pre if m.day == today => (format!("{:02}:{:02}", m.min / 60, m.min % 60), WHITE, "Bugün".into()),
                                        Phase::Pre if m.day == today + 1 => (format!("{:02}:{:02}", m.min / 60, m.min % 60), WHITE, "Yarın".into()),
                                        Phase::Pre => {
                                            let (_, mo, d) = extras::civil_from_days(m.day);
                                            (format!("{:02}:{:02}", m.min / 60, m.min % 60), WHITE, format!("{d} {}", crate::i18n::month((mo as usize + 11) % 12)))
                                        }
                                    };
                                    c.text(ml + si(6), y + si(3), sw, si(16), &when, &f.label, wc, ae, Align::Center);
                                    c.text(ml + si(6), y + si(18), sw, si(14), &sub, &f.small, WHITE, ae * 0.4, Align::Center);
                                    c.surface((ml + sw + si(10)) as f32, (y + si(7)) as f32, sf(1.0), (hgt - si(14)) as f32, 0.0, WHITE, 0.1 * ae);
                                    let tx = ml + sw + si(20);
                                    // scores sit in a column at the right, before the star
                                    let scx = mr - si(34);
                                    let lh = (hgt - si(4)) / 2;
                                    for (row, (name, id, goals, other)) in [(&m.home, &m.home_id, m.hs, m.aws), (&m.away, &m.away_id, m.aws, m.hs)].into_iter().enumerate() {
                                        let ry = y + si(2) + row as i32 * lh;
                                        match crate::football::logo(id) {
                                            Some(lg) => c.image(&lg, tx as f32, (ry + (lh - si(14)) / 2) as f32, sf(14.0), 0.0, ae),
                                            None => c.surface(tx as f32 + sf(2.0), (ry + lh / 2 - si(5)) as f32, sf(10.0), sf(10.0), sf(5.0), WHITE, 0.15 * ae),
                                        }
                                        let lost = m.phase == Phase::Done && goals < other;
                                        let fw = if m.phase != Phase::Pre && goals > other { &f.title } else { &f.body };
                                        c.text(tx + si(20), ry, mw / 2 - si(20), lh, &raw(name), fw, WHITE, ae * if lost { 0.55 } else { 1.0 }, Align::Left);
                                        if m.phase != Phase::Pre {
                                            let sc = if m.phase == Phase::Live { red } else { WHITE };
                                            c.text(scx - si(24), ry, si(20), lh, &goals.to_string(), &f.title, sc, ae * if lost { 0.55 } else { 1.0 }, Align::Right);
                                        }
                                    }
                                    // the right side: the latest goal, or the favourite's star
                                    let ix = tx + mw / 2 + si(6);
                                    let info = m.events.iter().rev().find(|e| e.kind.goal()).map(|e| format!("\u{26BD} {} {}", e.min, e.player.rsplit(' ').next().unwrap_or(""))).unwrap_or_default();
                                    c.text(ix, y, scx - si(36) - ix, hgt, &raw(&info), &f.small, WHITE, ae * 0.55, Align::Right);
                                    c.surface((scx - si(30)) as f32, (y + si(7)) as f32, sf(1.0), (hgt - si(14)) as f32, 0.0, WHITE, 0.1 * ae);
                                    let star = if m.fav { "\u{E735}" } else { "\u{E734}" };
                                    c.text(mr - si(30), y, si(24), hgt, star, &f.small_icon, if m.fav { 0xF7B08C } else { WHITE }, ae * if m.fav { 1.0 } else { 0.3 }, Align::Center);
                                    hits.push((RECT { left: ml, top: y, right: mr, bottom: y + hgt }, Hit::FbMatch(*k)));
                                }
                            }
                            y += height(it);
                        }                    }
                }
            }
            Tab::Tools => {
                let orange = 0xF7B08C;
                let view = UI.with(|u| u.borrow().tool_view);
                audio::WANT_MIX.store(ae > 0.0 && view == 1, Ordering::Relaxed);
                // sub-views share a header with a back button
                let head = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>, title: &str, right: &str| {
                    let hh = si(24);
                    c.surface(ml as f32, mt as f32, hh as f32, hh as f32, sf(12.0), WHITE, 0.1 * ae);
                    c.text(ml, mt, hh, hh, "\u{E72B}", &f.small_icon, WHITE, ae * 0.9, Align::Center);
                    hits.push((RECT { left: ml, top: mt, right: ml + hh, bottom: mt + hh }, Hit::Tool(ToolAct::Back)));
                    c.text(ml + hh + si(10), mt, mw / 2, hh, title, &f.title, WHITE, ae, Align::Left);
                    c.text(ml + mw / 2, mt, mw / 2, hh, right, &f.small, WHITE, ae * 0.5, Align::Right);
                };
                match view {
                    1 => {
                        let apps = audio::MIXER.lock().unwrap().clone();
                        head(&mut c, &mut hits, "Ses karıştırıcı", "Uygulamaların sesi");
                        let top = mt + si(32);
                        let rh = si(28);
                        let per = ((mb - top) / rh).max(1) as usize;
                        if apps.is_empty() {
                            c.text(ml, top, mw, si(22), "Şu an ses çalan uygulama yok", &f.sub, WHITE, ae * 0.5, Align::Left);
                        }
                        let start = UI.with(|u| u.borrow().list_scroll).min(apps.len().saturating_sub(per));
                        UI.with(|u| u.borrow_mut().list_len = apps.len().saturating_sub(per));
                        let nw = si(130);
                        for (i, a) in apps.iter().enumerate().skip(start).take(per) {
                            let y = top + (i - start) as i32 * rh;
                            let hgt = rh - si(4);
                            c.text(ml + si(4), y, nw - si(8), hgt, &raw(&a.name), &f.body, WHITE, ae * if a.muted { 0.45 } else { 0.95 }, Align::Left);
                            let mx = mr - si(26);
                            let mi = if a.muted || a.vol == 0.0 { "\u{E74F}" } else { "\u{E767}" };
                            c.text(mx, y, si(24), hgt, mi, &f.small_icon, if a.muted { 0xFF6B6B } else { WHITE }, ae * 0.8, Align::Center);
                            hits.push((RECT { left: mx, top: y, right: mx + si(24), bottom: y + hgt }, Hit::MixMute(i)));
                            let px = mx - si(44);
                            let v = dragged(Hit::Mix(i)).unwrap_or(if a.muted { 0.0 } else { a.vol });
                            c.text(px, y, si(40), hgt, &format!("%{:.0}", v * 100.0), &f.small, WHITE, ae * 0.6, Align::Right);
                            let (x1, w1) = (ml + nw, px - si(12) - (ml + nw));
                            slider(&mut c, x1, y, w1, hgt, v, orange, ae, sf(1.0));
                            hits.push((RECT { left: x1 - si(4), top: y, right: x1 + w1 + si(4), bottom: y + hgt }, Hit::Mix(i)));
                        }
                    }
                    2 => {
                        let games = crate::games::GAMES.lock().unwrap().clone();
                        let n = games.as_ref().map_or(0, |g| g.len());
                        head(&mut c, &mut hits, "Oyun kütüphanesi", &if n > 0 { format!("{n} oyun · Steam, Epic") } else { String::new() });
                        let top = mt + si(32);
                        match games {
                            None => c.text(ml, top, mw, si(22), "Oyunlar aranıyor…", &f.sub, WHITE, ae * 0.5, Align::Left),
                            Some(g) if g.is_empty() => {
                                c.text(ml, top, mw, si(22), "Steam ya da Epic'te kurulu oyun bulunamadı", &f.sub, WHITE, ae * 0.5, Align::Left)
                            }
                            Some(g) => {
                                let gap = si(6);
                                let rh = si(30);
                                let cols = 3usize;
                                let cw = (mw - gap * (cols as i32 - 1)) / cols as i32;
                                let rows = ((mb - top + gap) / rh).max(1) as usize;
                                let total_rows = g.len().div_ceil(cols);
                                let start = UI.with(|u| u.borrow().list_scroll).min(total_rows.saturating_sub(rows));
                                UI.with(|u| u.borrow_mut().list_len = total_rows.saturating_sub(rows));
                                for (i, game) in g.iter().enumerate().skip(start * cols).take(rows * cols) {
                                    let k = i - start * cols;
                                    let x = ml + (k % cols) as i32 * (cw + gap);
                                    let y = top + (k / cols) as i32 * rh;
                                    let hgt = rh - si(6);
                                    c.surface(x as f32, y as f32, cw as f32, hgt as f32, sf(8.0), WHITE, 0.07 * ae);
                                    c.text(x + si(8), y, si(16), hgt, "\u{E768}", &f.small_icon, orange, ae * 0.8, Align::Left);
                                    let epic = game.store == "Epic";
                                    c.text(x + si(26), y, cw - if epic { si(64) } else { si(32) }, hgt, &raw(&game.name), &f.body, WHITE, ae, Align::Left);
                                    if epic {
                                        c.text(x + cw - si(40), y, si(34), hgt, "Epic", &f.label, WHITE, ae * 0.35, Align::Right);
                                    }
                                    hits.push((RECT { left: x, top: y, right: x + cw, bottom: y + hgt }, Hit::Game(i)));
                                }
                            }
                        }
                    }
                    _ => {
                        let tl = tools::TOOLS.lock().unwrap();
                        let (awake, color, calc, sw, sw_run, rec, memo) =
                            (tl.awake, tl.color, tl.calc.clone(), tl.stopwatch(), tl.sw_running(), tl.recording(), tl.last_memo.is_some());
                        drop(tl);
                        let (ping_on, ping_hist) = {
                            let p = tools::PING.lock().unwrap();
                            (p.on, p.history.clone())
                        };
                        let pin = UI.with(|u| u.borrow().pin_open);
                        let nclips = extras::CLIPS.lock().unwrap().len();
                        let ping_txt = match ping_hist.last() {
                            _ if !ping_on => "1.1.1.1 · kapalı".to_string(),
                            Some(Some(ms)) => format!("{ms} ms"),
                            Some(None) => "Bağlantı yok".into(),
                            None => "Ölçülüyor…".into(),
                        };
                        // (icon, name, status line, lit, action)
                        let tiles: [(&str, &str, String, bool, ToolAct); 16] = [
                            ("\u{E706}", "Uyanık tut", if awake { "Açık · uyumaz".into() } else { "Ctrl+Alt+C".into() }, awake, ToolAct::Awake),
                            ("\u{E722}", "Ekran al", "Ctrl+Alt+S".into(), false, ToolAct::Shot),
                            ("\u{E790}", "Renk seç", "Ctrl+Alt+P".into(), false, ToolAct::Color),
                            ("\u{E8EF}", "Hesapla", calc.as_ref().map_or("Ctrl+Alt+K".into(), |(_, r)| format!("= {r}")), false, ToolAct::Calc),
                            ("\u{E916}", "Kronometre", if sw_run || !sw.is_zero() { fmt_dur(sw) } else { "Başlat".into() }, sw_run, ToolAct::Stopwatch),
                            ("\u{E720}", "Ses kaydı", rec.map_or("Ctrl+Alt+R".into(), |r| format!("● {}", fmt_dur(r))), rec.is_some(), ToolAct::Memo),
                            ("\u{E718}", "Adayı sabitle", if pin { "Açık kalıyor".into() } else { "Ctrl+Alt+N".into() }, pin, ToolAct::Pin),
                            ("\u{E74D}", "Panoyu sil", format!("{nclips} öğe"), false, ToolAct::ClearClips),
                            ("\u{E714}", "Ekran kaydı", "Win+Alt+R".into(), false, ToolAct::Record),
                            ("\u{E701}", "Ping", ping_txt, ping_on, ToolAct::Ping),
                            // 10, 11: the API tools, gone (see tools::GONE); kept so saved orders stay right
                            ("", "", String::new(), false, ToolAct::Back),
                            ("", "", String::new(), false, ToolAct::Back),
                            ("\u{E9E9}", "Ses karıştırıcı", "Uygulama sesleri".into(), false, ToolAct::Mixer),
                            ("\u{E7FC}", "Oyunlar", "Steam · Epic".into(), false, ToolAct::Games),
                            ("", "", String::new(), false, ToolAct::Back),
                            ("", "", String::new(), false, ToolAct::Back),
                        ];
                        let hidden = e.set.tools_hidden;
                        let mut slots: Vec<_> = tiles.into_iter().map(Some).collect();
                        let tiles: Vec<_> = crate::state::order(e.set.tool_order, slots.len()).into_iter().filter(|&i| hidden & (1 << i) == 0 && !tools::GONE.contains(&i)).filter_map(|i| slots[i].take()).collect();
                        let cols = e.set.tool_cols.clamp(3, 5) as i32;
                        let per_page = cols as usize * 2;
                        let pages = tiles.len().div_ceil(per_page).max(1);
                        let page = UI.with(|u| u.borrow().list_scroll).min(pages - 1);
                        UI.with(|u| u.borrow_mut().list_len = pages - 1);
                        if tiles.is_empty() {
                            c.text(ml, mt, mw, mh, "Tüm araçlar gizli · Ayarlar › Araçlar", &f.sub, WHITE, ae * 0.5, Align::Center);
                        }
                        let gap = si(8);
                        let dots_w = si(14);
                        let tw = (mw - dots_w - gap * cols) / cols;
                        let th = (mh - gap) / 2;
                        for (k, (icon, name, status, lit, act)) in tiles.iter().enumerate().skip(page * per_page).take(per_page) {
                            let i = (k - page * per_page) as i32;
                            let x = ml + (i % cols) * (tw + gap);
                            let y = mt + (i / cols) * (th + gap);
                            let fill = lerp(0.07, 0.16, motion::follow(motion::key("tool-lit", k as u64), if *lit { 1.0 } else { 0.0 }, motion::PRESS_SPRING));
                            let sp = motion::swell(motion::key("tool-tile", k as u64), x as f32, y as f32, tw as f32, th as f32);
                            let (bx, by, bw, bh) = motion::swollen(x as f32, y as f32, tw as f32, th as f32, sp);
                            c.fill_rrect(bx, by, bw, bh, sf(12.0), WHITE, fill * ae);
                            let ic_col = if *lit { if *act == ToolAct::Memo { 0xFF6B6B } else { orange } } else { WHITE };
                            c.text(x + si(10), y + si(8), si(20), si(20), icon, &f.icon, ic_col, ae * 0.9, Align::Left);
                            c.text(x + si(10), y + th - si(40), tw - si(14), si(18), name, &f.title, WHITE, ae, Align::Left);
                            let sx = if *act == ToolAct::Color && color.is_some() { si(16) } else { 0 };
                            if let (ToolAct::Color, Some(col)) = (act, color) {
                                c.fill_rrect((x + si(10)) as f32, (y + th - si(19)) as f32, sf(11.0), sf(11.0), sf(3.0), col, ae);
                            }
                            let st = match (act, color) {
                                (ToolAct::Color, Some(col)) => format!("#{col:06X}"),
                                _ => status.clone(),
                            };
                            c.text(x + si(10) + sx, y + th - si(22), tw - si(14) - sx, si(16), &st, &f.small, WHITE, ae * 0.55, Align::Left);
                            hits.push((RECT { left: x, top: y, right: x + tw, bottom: y + th }, Hit::Tool(*act)));
                            if *act == ToolAct::Ping && ping_hist.len() > 1 {
                                let data: Vec<f32> = ping_hist.iter().map(|p| p.map_or(0.0, |v| v as f32)).collect();
                                sparkline(&mut c, (x + tw - si(64)) as f32, (y + si(10)) as f32, si(54) as f32, si(18) as f32, &data, orange, sf(1.5), ae);
                            }
                            // a small second button on a few tiles
                            let small = match act {
                                ToolAct::Stopwatch if !sw.is_zero() || sw_run => Some(("\u{E777}", ToolAct::StopwatchReset)),
                                ToolAct::Memo if memo && rec.is_none() => Some(("\u{E838}", ToolAct::MemoOpen)),
                                _ => None,
                            };
                            if let Some((g, a2)) = small {
                                let bx = x + tw - si(28);
                                let by = y + si(6);
                                c.surface(bx as f32, by as f32, si(22) as f32, si(22) as f32, sf(11.0), WHITE, 0.1 * ae);
                                c.text(bx, by, si(22), si(22), g, &f.small_icon, WHITE, ae * 0.8, Align::Center);
                                hits.insert(0, (RECT { left: bx, top: by, right: bx + si(22), bottom: by + si(22) }, Hit::Tool(a2)));
                            }
                        }
                        // page dots on the right; click or scroll to flip
                        let dx = mr - si(8);
                        for p in 0..if pages > 1 { pages as i32 } else { 0 } {
                            let dy = mt + mh / 2 - si(7) * pages as i32 + p * si(14);
                            let on = p as usize == page;
                            c.fill_rrect(dx as f32 - sf(3.0), dy as f32, sf(6.0), if on { sf(10.0) } else { sf(6.0) }, sf(3.0), WHITE, if on { 0.8 } else { 0.25 } * ae);
                        }
                        hits.push((RECT { left: mr - dots_w, top: mt, right: mr, bottom: mb }, Hit::Tool(ToolAct::NextPage)));
                    }
                }
                // the calculator's box opens along the bottom row
                UI.with(|u| u.borrow_mut().ask_rect = RECT { left: ml, top: mb - si(34), right: mr, bottom: mb });
            }
            Tab::Weather => match extras::weather() {
                None => {
                    c.text(ml, mt + si(24), mw, si(22), "Hava durumu alınıyor…", &f.title, WHITE, ae * 0.85, Align::Left);
                    c.text(ml, mt + si(46), mw, si(18), "Open-Meteo · birkaç saniye sürebilir", &f.sub, WHITE, ae * 0.5, Align::Left);
                }
                Some(w) => {
                    // now: glyph, temperature, sky, today's range
                    let gh = si(42);
                    let (g, gc) = wx_glyph(w.code, w.is_day);
                    c.text(ml - si(4), mt - si(2), si(50), gh, g, &f.sym_big, gc, ae, Align::Center);
                    let temp = format!("{:.0}°", w.temp);
                    let tx = ml + si(52);
                    c.text(tx, mt - si(2), si(100), gh, &temp, &f.big_left, WHITE, ae, Align::Left);
                    let sx = tx + c.measure(&temp, &f.big_left) + si(12);
                    c.text(sx, mt + si(4), si(220), si(18), extras::sky(w.code), &f.title, WHITE, ae, Align::Left);
                    let range = match w.daily.first() {
                        Some(d) => raw(&format!("Bağcılar · {} {:.0}° · {} {:.0}°", crate::i18n::t("En yüksek"), d.1, crate::i18n::t("En düşük"), d.2)),
                        None => raw("Bağcılar"),
                    };
                    c.text(sx, mt + si(22), mw - (sx - ml) - si(150), si(16), &range, &f.sub, WHITE, ae * 0.55, Align::Left);
                    // Saatlik / 7 gün
                    let sub = UI.with(|u| u.borrow().wx_sub).min(1);
                    let pw = si(64);
                    let ph = si(24);
                    let wrects: Vec<(f32, f32, f32, f32)> = (0..2).map(|k| ((mr - (2 - k) * (pw + si(4)) + si(4)) as f32, (mt + si(4)) as f32, pw as f32, ph as f32)).collect();
                    let wslide = motion::select("wx-sub", &wrects, Some(sub as usize), None);
                    for (k, _) in ["Saatlik", "7 gün"].iter().enumerate() {
                        if k as u8 != sub {
                            c.fill_rrect(wrects[k].0, wrects[k].1, pw as f32, ph as f32, ph as f32 / 2.0, WHITE, 0.06 * ae);
                        }
                    }
                    if let Some(s) = &wslide {
                        motion::sel_under(&mut c, s, false, WHITE, 0.18, ae);
                    }
                    for (k, lbl) in ["Saatlik", "7 gün"].iter().enumerate() {
                        let x = mr - (2 - k as i32) * (pw + si(4)) + si(4);
                        let cov = wslide.map_or(0.0, |s| s.cover(wrects[k].0, wrects[k].1, wrects[k].2, wrects[k].3));
                        c.text(x, mt + si(4), pw, ph, lbl, &f.label, WHITE, ae * lerp(0.6, 1.0, cov), Align::Center);
                        hits.push((RECT { left: x, top: mt + si(4), right: x + pw, bottom: mt + si(4) + ph }, Hit::WxSub(k as u8)));
                    }
                    if let Some(s) = &wslide {
                        motion::sel_over(&mut c, s, sf(1.0), ae);
                    }
                    // details on one line: dim label, bright value
                    let dy = mt + gh + si(2);
                    let hm = |m: i32| format!("{:02}:{:02}", m / 60, m % 60);
                    let cells = [
                        ("Hissedilen", format!("{:.0}°", w.feels)),
                        ("Nem", format!("%{:.0}", w.humidity)),
                        ("Rüzgar", format!("{:.0} km/s", w.wind)),
                        ("UV", format!("{:.0}", w.uv)),
                        ("Gün", format!("{} – {}", hm(w.sunrise), hm(w.sunset))),
                    ];
                    let mut x = ml;
                    for (l, v) in cells.iter() {
                        let lw2 = c.measure(l, &f.small);
                        let vw = c.measure(v, &f.label);
                        if x + lw2 + vw + si(6) > mr {
                            break;
                        }
                        c.text(x, dy, lw2 + si(2), si(16), l, &f.small, WHITE, ae * 0.5, Align::Left);
                        c.text(x + lw2 + si(5), dy, vw + si(2), si(16), v, &f.label, WHITE, ae * 0.9, Align::Left);
                        x += lw2 + vw + si(18);
                    }
                    // the forecast columns
                    let fy = dy + si(22);
                    let fh = mb - fy;
                    let rain_col = 0x7FB8FF;
                    let (n, start) = if sub == 0 {
                        let per = 8usize;
                        let start = UI.with(|u| u.borrow().list_scroll).min(w.hourly.len().saturating_sub(per));
                        UI.with(|u| u.borrow_mut().list_len = w.hourly.len().saturating_sub(per));
                        (per, start)
                    } else {
                        UI.with(|u| u.borrow_mut().list_len = 0);
                        (w.daily.len().max(1), 0)
                    };
                    let gap = si(6);
                    let colw = (mw - gap * (n as i32 - 1)) / n as i32;
                    let lh = si(15);
                    let ry = fy + si(3) + lh;
                    for k in 0..n {
                        let x = ml + k as i32 * (colw + gap);
                        // (label, code, is day, main °, second °, rain %)
                        let (lbl, code, day, t1, t2, rain) = if sub == 0 {
                            let Some((hr, t, code, rain)) = w.hourly.get(start + k) else { break };
                            let lbl = if start + k == 0 { "Şimdi".to_string() } else { format!("{hr:02}:00") };
                            (lbl, *code, *hr * 60 >= w.sunrise && *hr * 60 < w.sunset, *t, None, *rain)
                        } else {
                            let Some((d, mx, mn, code, rain)) = w.daily.get(k) else { break };
                            let lbl = if k == 0 { "Bugün".to_string() } else { crate::i18n::day((extras::weekday(*d) as usize + 1) % 7).to_string() };
                            (lbl, *code, true, *mx, Some(*mn), *rain)
                        };
                        let first = start + k == 0;
                        c.fill_rrect(x as f32, fy as f32, colw as f32, fh as f32, sf(10.0), WHITE, if first { 0.12 } else { 0.06 } * ae);
                        c.text(x, fy + si(3), colw, lh, &lbl, &f.small, WHITE, ae * if first { 0.95 } else { 0.55 }, Align::Center);
                        // glyph and temperature(s), centred together
                        let (g, gc) = wx_glyph(code, day);
                        let gw = si(18);
                        let s1 = format!("{t1:.0}°");
                        let s2 = t2.map(|v| format!("{v:.0}°")).unwrap_or_default();
                        let w1 = c.measure(&s1, &f.title);
                        let w2 = if s2.is_empty() { 0 } else { c.measure(&s2, &f.sub) + si(4) };
                        let x0 = x + (colw - (gw + si(3) + w1 + w2)) / 2;
                        c.text(x0, ry, gw, si(20), g, &f.sym, gc, ae, Align::Center);
                        c.text(x0 + gw + si(3), ry, w1 + si(2), si(20), &s1, &f.title, WHITE, ae, Align::Left);
                        if !s2.is_empty() {
                            c.text(x0 + gw + si(3) + w1 + si(4), ry, w2, si(20), &s2, &f.sub, WHITE, ae * 0.5, Align::Left);
                        }
                        if rain > 0 && ry + si(20) + lh <= fy + fh {
                            c.text(x, ry + si(20), colw, lh, &format!("%{rain}"), &f.small, rain_col, ae * 0.9, Align::Center);
                        }
                    }
                }
            },
            Tab::Todo if UI.with(|u| u.borrow().todo_draft.is_some()) => {
                let (text, day, time) = UI.with(|u| u.borrow().todo_draft.clone()).unwrap_or_default();
                let green = 0x9AD0A0;
                let bh = si(26);
                // the text, with Vazgeç / Ekle on the right
                let addw = c.measure("Ekle", &f.title) + si(28);
                let canw = c.measure("Vazgeç", &f.sub) + si(24);
                let bx2 = mr - addw;
                let bx1 = bx2 - si(6) - canw;
                scroll_text(&mut c, ml, mt - si(4), bx1 - ml - si(10), bh, &raw(&text), &f.title, WHITE, ae, e.dpi);
                let sp = motion::swell(motion::key("draft-btn", 0), bx1 as f32, (mt - si(4)) as f32, canw as f32, bh as f32);
                let (sx, sy, sw, sh) = motion::swollen(bx1 as f32, (mt - si(4)) as f32, canw as f32, bh as f32, sp);
                c.surface(sx, sy, sw, sh, sh / 2.0, WHITE, 0.09 * ae);
                c.text(bx1, mt - si(4), canw, bh, "Vazgeç", &f.sub, WHITE, ae * 0.75, Align::Center);
                hits.push((RECT { left: bx1, top: mt - si(4), right: bx1 + canw, bottom: mt - si(4) + bh }, Hit::TodoPick(10)));
                let sp = motion::swell(motion::key("draft-btn", 1), bx2 as f32, (mt - si(4)) as f32, addw as f32, bh as f32);
                let (sx, sy, sw, sh) = motion::swollen(bx2 as f32, (mt - si(4)) as f32, addw as f32, bh as f32, sp);
                c.fill_rrect(sx, sy, sw, sh, sh / 2.0, green, 0.9 * ae);
                c.text(bx2, mt - si(4), addw, bh, "Ekle", &f.title, 0x102010, ae, Align::Center);
                hits.push((RECT { left: bx2, top: mt - si(4), right: mr, bottom: mt - si(4) + bh }, Hit::TodoPick(11)));

                let (today, _) = extras::today();
                let lw = si(44);
                // one pill; returns its right edge
                // `on`: it is the chosen one (its highlight is the travelling selection); `cov`: how much of it that covers
                let pill = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>, x: i32, y: i32, s: &str, on: bool, cov: f32, k: u8| -> i32 {
                    let w = c.measure(s, &f.sub) + si(20);
                    if x + w > mr {
                        return x;
                    }
                    if !on {
                        c.fill_rrect(x as f32, y as f32, w as f32, bh as f32, bh as f32 / 2.0, WHITE, 0.08 * ae);
                    }
                    c.text(x, y, w, bh, s, &f.sub, lerp_color(WHITE, green, cov), ae * lerp(0.8, 1.0, cov), Align::Center);
                    hits.push((RECT { left: x, top: y, right: x + w, bottom: y + bh }, Hit::TodoPick(k)));
                    x + w + si(6)
                };
                // a ‹ value › stepper; returns its right edge
                let stepper = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>, x: i32, y: i32, val: &str, vw: i32, on: bool, dec: u8, inc: u8| -> i32 {
                    let aw = si(24);
                    c.surface(x as f32, y as f32, (aw * 2 + vw) as f32, bh as f32, bh as f32 / 2.0, WHITE, 0.08 * ae);
                    c.text(x, y, aw, bh, "\u{E76B}", &f.small_icon, WHITE, ae * 0.7, Align::Center);
                    c.text(x + aw, y, vw, bh, val, &f.title, if on { green } else { WHITE }, ae * if on { 1.0 } else { 0.45 }, Align::Center);
                    c.text(x + aw + vw, y, aw, bh, "\u{E76C}", &f.small_icon, WHITE, ae * 0.7, Align::Center);
                    hits.push((RECT { left: x, top: y, right: x + aw, bottom: y + bh }, Hit::TodoPick(dec)));
                    hits.push((RECT { left: x + aw + vw, top: y, right: x + aw * 2 + vw, bottom: y + bh }, Hit::TodoPick(inc)));
                    x + aw * 2 + vw + si(6)
                };

                let y1 = mt + si(36);
                let y2 = y1 + bh + si(10);
                // where each pill lands, for the travelling selections (same advance as the drawing below)
                let pw = |c: &Canvas, s: &str| c.measure(s, &f.sub) + si(20);
                let mut drects = Vec::new();
                let mut dx = ml + lw;
                for s in ["Yok", "Bugün", "Yarın"] {
                    let w = pw(&c, s);
                    drects.push((dx as f32, y1 as f32, w as f32, bh as f32));
                    dx += w + si(6);
                }
                let tpresets = [("09:00", 540), ("12:00", 720), ("18:00", 1080)];
                let mut trects = Vec::new();
                let mut tx0 = ml + lw;
                let w = pw(&c, "Yok");
                trects.push((tx0 as f32, y2 as f32, w as f32, bh as f32));
                // two steppers (each aw*2+vw+6 wide) sit between "Yok" and the presets
                tx0 += w + si(6) + (si(48) + si(28) + si(6)) * 2;
                for (s, _) in tpresets {
                    let w = pw(&c, s);
                    trects.push((tx0 as f32, y2 as f32, w as f32, bh as f32));
                    tx0 += w + si(6);
                }
                let dsel = if day.is_none() { Some(0) } else if day == Some(today) { Some(1) } else if day == Some(today + 1) { Some(2) } else { None };
                let tsel = if time.is_none() { Some(0) } else { tpresets.iter().position(|(_, m)| time == Some(*m)).map(|p| p + 1) };
                let dslide = motion::select("draft-day", &drects, dsel, None);
                let tslide = motion::select("draft-time", &trects, tsel, None);
                for s in [&dslide, &tslide].into_iter().flatten() {
                    motion::sel_under(&mut c, s, false, green, 0.22, ae);
                }
                let dcov = |i: usize| dslide.map_or(0.0, |s| s.cover(drects[i].0, drects[i].1, drects[i].2, drects[i].3));
                let tcov = |i: usize| tslide.map_or(0.0, |s| s.cover(trects[i].0, trects[i].1, trects[i].2, trects[i].3));

                // date row
                c.text(ml, y1, lw, bh, "Tarih", &f.label, WHITE, ae * 0.5, Align::Left);
                let mut x = ml + lw;
                x = pill(&mut c, &mut hits, x, y1, "Yok", dsel == Some(0), dcov(0), 0);
                x = pill(&mut c, &mut hits, x, y1, "Bugün", dsel == Some(1), dcov(1), 1);
                x = pill(&mut c, &mut hits, x, y1, "Yarın", dsel == Some(2), dcov(2), 2);
                let dl = match day {
                    Some(d) => {
                        let (_, m, dd) = extras::civil_from_days(d);
                        format!("{} {dd} {}", crate::i18n::day((extras::weekday(d) as usize + 1) % 7), crate::i18n::month((m as usize + 11) % 12))
                    }
                    None => "—".to_string(),
                };
                let _ = stepper(&mut c, &mut hits, x, y1, &dl, si(92), day.is_some(), 3, 4);
                if let Some(s) = &dslide {
                    motion::sel_over(&mut c, s, sf(1.0), ae);
                }

                // time row
                c.text(ml, y2, lw, bh, "Saat", &f.label, WHITE, ae * 0.5, Align::Left);
                let mut x = ml + lw;
                x = pill(&mut c, &mut hits, x, y2, "Yok", tsel == Some(0), tcov(0), 5);
                let (hh, mm) = time.map_or(("--".to_string(), "--".to_string()), |t| (format!("{:02}", t / 60), format!("{:02}", t % 60)));
                x = stepper(&mut c, &mut hits, x, y2, &hh, si(28), time.is_some(), 6, 7);
                c.text(x - si(6), y2, si(6), bh, ":", &f.title, WHITE, ae * 0.6, Align::Center);
                x = stepper(&mut c, &mut hits, x, y2, &mm, si(28), time.is_some(), 8, 9);
                for (k, (lbl, _)) in tpresets.iter().enumerate() {
                    x = pill(&mut c, &mut hits, x, y2, lbl, tsel == Some(k + 1), tcov(k + 1), 12 + k as u8);
                }
                if let Some(s) = &tslide {
                    motion::sel_over(&mut c, s, sf(1.0), ae);
                }
            }
            Tab::Todo => {
                let ts = crate::todo::all();
                let ord = crate::todo::sorted(&ts);
                let ah = si(32);
                let ay = mb - ah;
                let area = ay - si(8) - mt;
                if ts.is_empty() {
                    c.text(ml, mt + si(10), mw, si(22), "Yapılacak yok", &f.title, WHITE, ae * 0.85, Align::Left);
                    c.text(ml, mt + si(32), mw, si(18), "Yazınca tarih ve saat seçersin; zamanı gelince hatırlatırım", &f.sub, WHITE, ae * 0.45, Align::Left);
                } else {
                    let rh = si(30);
                    let per = (area / rh).max(1) as usize;
                    let start = UI.with(|u| u.borrow().list_scroll).min(ord.len().saturating_sub(per));
                    UI.with(|u| u.borrow_mut().list_len = ord.len().saturating_sub(per));
                    let (today, now) = extras::today();
                    for (k, &i) in ord.iter().enumerate().skip(start).take(per) {
                        let t = &ts[i];
                        let y = mt + (k - start) as i32 * rh;
                        let h = rh - si(4);
                        // the box
                        let bs = si(16);
                        let bx = ml + si(2);
                        let byy = y + (h - bs) / 2;
                        let chk = motion::follow(motion::key("todo-chk-classic", i as u64), if t.done { 1.0 } else { 0.0 }, motion::PRESS_SPRING);
                        let ca = chk.clamp(0.0, 1.0);
                        if ca > 0.01 {
                            // the fill grows in from the center, a touch past full
                            let (cs, cc) = (bs as f32 * (0.6 + 0.4 * chk), bs as f32 / 2.0);
                            c.fill_rrect(bx as f32 + cc - cs / 2.0, byy as f32 + cc - cs / 2.0, cs, cs, sf(4.0) * cs / bs as f32, 0x5BD68A, ca * ae);
                            c.text(bx, byy, bs, bs, "\u{E73E}", &f.small_icon, 0x101010, ca * ae, Align::Center);
                        }
                        if ca < 0.99 {
                            c.stroke_rrect(bx as f32, byy as f32, bs as f32, bs as f32, sf(4.0), sf(1.5), WHITE, 0.55 * (1.0 - ca) * ae);
                        }
                        hits.push((RECT { left: ml, top: y, right: ml + si(28), bottom: y + h }, Hit::TodoToggle(i)));
                        // when
                        let (lbl, col) = todo_due(t, today, now);
                        let lw = if lbl.is_empty() { 0 } else { c.measure(&lbl, &f.small) + si(16) };
                        let xw = si(28);
                        let tx = ml + si(28);
                        let tw = mw - si(28) - lw - xw - si(6);
                        scroll_text(&mut c, tx, y, tw, h, &raw(&t.text), &f.body, WHITE, ae * if t.done { 0.4 } else { 0.92 }, e.dpi);
                        if t.done {
                            let sw2 = c.measure(&raw(&t.text), &f.body).min(tw);
                            c.fill_rrect(tx as f32, (y + h / 2) as f32, sw2 as f32, sf(1.0), 0.0, WHITE, 0.4 * ae);
                        }
                        if !lbl.is_empty() {
                            let px = mr - xw - lw;
                            c.fill_rrect(px as f32, (y + si(4)) as f32, (lw - si(4)) as f32, (h - si(8)) as f32, sf(8.0), col, 0.16 * ae);
                            c.text(px, y, lw - si(4), h, &lbl, &f.small, col, ae, Align::Center);
                        }
                        c.text(mr - si(26), y, si(24), h, ICON_CLEAR, &f.icon, WHITE, ae * 0.4, Align::Center);
                        hits.push((RECT { left: mr - xw, top: y, right: mr, bottom: y + h }, Hit::TodoDel(i)));
                    }
                }
                c.surface(ml as f32, ay as f32, mw as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.09 * ae);
                c.text(ml + si(14), ay, si(20), ah, "\u{E710}", &f.icon, 0x9AD0A0, ae, Align::Left);
                c.text(ml + si(40), ay, mw - si(60), ah, "Yapılacak ekle…", &f.sub, WHITE, ae * 0.5, Align::Left);
                let r = RECT { left: ml, top: ay, right: mr, bottom: ay + ah };
                hits.push((r, Hit::TodoAdd));
                UI.with(|u| u.borrow_mut().ask_rect = r);
            }
            Tab::Notes => {
                let notes = extras::notes();
                let ah = si(32);
                let ay = mb - ah;
                let area = ay - si(8) - mt;
                if notes.is_empty() {
                    c.text(ml, mt + si(10), mw, si(22), "Not yok", &f.title, WHITE, ae * 0.85, Align::Left);
                    c.text(ml, mt + si(32), mw, si(18), "Aklına geleni hemen yaz; burada kalır.", &f.sub, WHITE, ae * 0.45, Align::Left);
                } else {
                    let rh = si(30);
                    let per = (area / rh).max(1) as usize;
                    let start = UI.with(|u| u.borrow().list_scroll).min(notes.len().saturating_sub(per));
                    UI.with(|u| u.borrow_mut().list_len = notes.len().saturating_sub(per));
                    for (i, n) in notes.iter().enumerate().skip(start).take(per) {
                        let y = mt + (i - start) as i32 * rh;
                        c.fill_rrect((ml + si(4)) as f32, (y + rh / 2 - si(5)) as f32, sf(4.0), sf(4.0), sf(2.0), 0xF7B08C, ae);
                        scroll_text(&mut c, ml + si(16), y, mw - si(52), rh - si(4), &raw(n), &f.body, WHITE, ae * 0.92, e.dpi);
                        c.text(mr - si(26), y, si(24), rh - si(4), ICON_CLEAR, &f.icon, WHITE, ae * 0.4, Align::Center);
                        hits.push((RECT { left: mr - si(28), top: y, right: mr, bottom: y + rh - si(4) }, Hit::NoteDel(i)));
                    }
                }
                c.surface(ml as f32, ay as f32, mw as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.09 * ae);
                c.text(ml + si(14), ay, si(20), ah, "\u{E70B}", &f.icon, 0xF7B08C, ae, Align::Left);
                c.text(ml + si(40), ay, mw - si(60), ah, "Not ekle…", &f.sub, WHITE, ae * 0.5, Align::Left);
                let r = RECT { left: ml, top: ay, right: mr, bottom: ay + ah };
                hits.push((r, Hit::NoteAdd));
                UI.with(|u| u.borrow_mut().ask_rect = r);
            }
        }
        // the new look's status line goes on top of everything (Müzik's art)
        if neo {
            crate::state::perf::time("başlık", || neo::header(&mut c, &f, &mut hits, e.dpi, ex, ew, ae_bar, tab, md_face, eh));
        }
    }
    if let Some(mut base) = under.take() {
        // keep the layer for the rest of the move, then lay it on this frame
        std::mem::swap(&mut c, &mut base);
        let layer = base.snapshot();
        c.blend(&layer, ww, 0, ae_shown);
        let lhits: Vec<(RECT, Hit)> = hits[hits_before..].to_vec();
        CONTENT.with(|cc| *cc.borrow_mut() = Some((ww, layer, lhits)));
    }
    let x0 = (e.mon.left + e.mon.right) / 2 - ww / 2;
    let y0 = e.mon.top;
    if pre {
        // only the content layer was wanted: nothing is shown
        return true;
    }
    c.opacity = ghost_opacity().0;
    crate::state::perf::time("sunum", || c.present(h, x0, y0));
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.hits = hits;
        u.isl_origin = POINT { x: x0, y: y0 };
        u.notch = RECT { left: x0 + pxi, top: y0, right: x0 + pxi + pwi, bottom: y0 + ph as i32 };
    });

    // sample system usage only while someone looks at it
    let home_sys = tab == Tab::Home && (e.set.home_sizes >> (2 * 6)) & 3 != 0;
    sysmon::WANT.store(ae > 0.0 && (tab == Tab::System || home_sys), Ordering::Relaxed);
    let want_audio = ae > 0.0;
    if want_audio && !audio::WANT.swap(true, Ordering::Relaxed) {
        audio::refresh();
    }
    if !want_audio {
        audio::WANT.store(false, Ordering::Relaxed);
    }
    if !(ae > 0.0 && tab == Tab::Tools) {
        audio::WANT_MIX.store(false, Ordering::Relaxed);
    }

    // keep the face alive while something is going on
    let blinking = UI.with(|u| {
        let u = u.borrow();
        let now = Instant::now();
        u.blink_until.is_some_and(|b| now < b) || u.wink_until.is_some_and(|b| now < b) || u.gesture.is_some()
    });
    let need = blinking || !matches!(md_face, Mood::Calm | Mood::Sleep | Mood::Happy) || rim.is_some();
    set_face_timer(need);
    true
}

/// The big number and label under Nova's face, per tab.
fn left_status(tab: Tab, media: &Option<Media>, sessions: &[Session], batts: &[Battery]) -> (String, String, u32) {
    let green = 0x6CCB5F;
    let grey = 0x9A9A9A;
    match tab {
        Tab::Music => match media {
            Some(m) if m.playing => (fmt_time(position(m)), "ÇALIYOR".into(), green),
            Some(m) => (fmt_time(position(m)), "DURAKLADI".into(), grey),
            None => ("—".into(), "SESSİZ".into(), grey),
        },
        Tab::Claude => match headline(sessions).or(sessions.first()) {
            Some(s) => {
                let (lbl, col) = match s.state {
                    CState::Working => (["OKUYOR", "DÜZENLİYOR", "TEST", "BİTİRİYOR"][s.phase.min(3) as usize], 0xE8916A),
                    CState::Permission => ("İZİN BEKLİYOR", 0xF29D2E),
                    CState::Done => ("BİTTİ", green),
                    CState::Idle => ("BOŞTA", grey),
                };
                let clock = if s.state == CState::Idle { "—".into() } else { fmt_dur(s.prompt_at.elapsed()) };
                (clock, lbl.into(), col)
            }
            None => ("—".into(), "BOŞTA".into(), grey),
        },
        Tab::System => {
            let s = sysmon::get();
            (format!("%{:.0}", s.cpu), "CPU".into(), 0x7FB8FF)
        }
        Tab::Timer => {
            let t = extras::TIMER.lock().unwrap();
            if !t.active() {
                ("—".into(), "HAZIR".into(), grey)
            } else {
                let r = t.remaining();
                let lbl = if t.running() { "ODAK" } else { "DURAKLADI" };
                (fmt_dur(r + Duration::from_millis(999)), lbl.into(), if t.running() { 0xF7B08C } else { grey })
            }
        }
        Tab::Calendar => match extras::next_event() {
            Some(ev) => {
                let (today, _) = extras::today();
                let big = match ev.min {
                    Some(m) if ev.day == today => format!("{:02}:{:02}", m / 60, m % 60),
                    _ if ev.day == today => "Bugün".into(),
                    _ if ev.day == today + 1 => "Yarın".into(),
                    _ => format!("{} gün", ev.day - today),
                };
                (big, "SIRADAKİ".into(), 0xF7B08C)
            }
            None => ("—".into(), if extras::has_calendar() { "BOŞ".into() } else { "BAĞLI DEĞİL".into() }, grey),
        },
        Tab::Clipboard => (extras::CLIPS.lock().unwrap().len().to_string(), "KOPYA".into(), 0x7FB8FF),
        Tab::Notifs => (crate::notifs::NOTIFS.lock().unwrap().len().to_string(), "BİLDİRİM".into(), 0xF7B08C),
        Tab::Notes => (extras::notes().len().to_string(), "NOT".into(), 0xF7B08C),
        Tab::Tray => (crate::shelf::all().len().to_string(), "DOSYA".into(), 0x7FB8FF),
        Tab::Modes => match crate::modes::active() {
            Some(i) => (crate::modes::NAMES[i].into(), "AÇIK".into(), green),
            None => ("—".into(), "MOD YOK".into(), grey),
        },
        Tab::Weather => match extras::weather() {
            Some(w) => (format!("{:.0}°", w.temp), upper(extras::sky(w.code)), wx_glyph(w.code, w.is_day).1),
            None => ("—".into(), "HAVA".into(), grey),
        },
        Tab::Todo => {
            let (today, now) = extras::today();
            let ts = crate::todo::all();
            let open = ts.iter().filter(|t| !t.done).count();
            let late = ts.iter().filter(|t| !t.done && t.due.is_some_and(|d| d < today || (d == today && t.time.is_some_and(|m| m <= now)))).count();
            if late > 0 {
                (late.to_string(), "GECİKEN".into(), 0xFF6B6B)
            } else {
                (open.to_string(), "YAPILACAK".into(), 0x9AD0A0)
            }
        }
        Tab::Football => {
            use crate::football::Phase;
            let ms = crate::football::MATCHES.lock().unwrap().clone().unwrap_or_default();
            let live = ms.iter().filter(|m| m.phase == Phase::Live).count();
            match ms.iter().find(|m| m.fav && m.phase == Phase::Live).or(ms.iter().find(|m| m.phase == Phase::Live)) {
                Some(m) => (format!("{}-{}", m.hs, m.aws), if live > 1 { format!("{live} CANLI MAÇ") } else { "CANLI".into() }, 0xFF6B6B),
                None => (ms.len().to_string(), "MAÇ".into(), grey),
            }
        }
        Tab::Tools => {
            let t = tools::TOOLS.lock().unwrap();
            if let Some(r) = t.recording() {
                (fmt_dur(r), "KAYIT".into(), 0xFF6B6B)
            } else if t.sw_running() || !t.stopwatch().is_zero() {
                (fmt_dur(t.stopwatch()), "KRONOMETRE".into(), if t.sw_running() { 0xF7B08C } else { grey })
            } else if t.awake {
                ("☕".into(), "UYANIK".into(), 0xF7B08C)
            } else {
                ("—".into(), "ARAÇLAR".into(), grey)
            }
        }
        Tab::Devices => match batts.iter().filter_map(|b| b.level.map(|l| (l, b.kind))).min_by_key(|x| x.0) {
            Some((l, k)) => (format!("%{l}"), upper(kind_name(k)), level_color(Some(l), false, green)),
            None => ("—".into(), "CİHAZ YOK".into(), grey),
        },
        Tab::Home | Tab::Gemini => {
            (state::BUDDY.into(), "HAZIR".into(), green)
        }
    }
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

/// Puts dropped files on Raf and shows them there.
fn shelve(files: Vec<std::path::PathBuf>) {
    if files.is_empty() {
        return;
    }
    crate::shelf::add(&files);
    let msg = if files.len() == 1 { raw(&format!("{} · {}", crate::i18n::t("Rafa kondu"), crate::shelf::name(&files[0]))) } else { format!("{} dosya rafa kondu", files.len()) };
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.tab = Tab::Tray;
        u.list_scroll = 0;
        u.notice = Some((msg, Instant::now()));
    });
    render();
}

// ---- click-through ----------------------------------------------------------

/// While small, the notch lets clicks fall through to whatever is below it
/// (a browser's tab strip, say). Resting the mouse on it opens it.
fn set_clickthru(on: bool) {
    let was = UI.with(|u| std::mem::replace(&mut u.borrow_mut().clickthru, on));
    if was == on {
        return;
    }
    unsafe {
        let h = state::island();
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let t = WS_EX_TRANSPARENT.0 as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, if on { ex | t } else { ex & !t });
    }
}

/// How much of the island shows (it fades for a mouse passing by from the
/// side), and whether that is still changing.
fn ghost_opacity() -> (f32, bool) {
    UI.with(|u| {
        let u = u.borrow();
        if let Some(t) = u.ghost {
            let k = (t.elapsed().as_secs_f32() / GHOST_SECS).min(1.0);
            return (lerp(1.0, GHOST_LEFT, ease(k)), k < 1.0);
        }
        if let Some(t) = u.ghost_end {
            let k = (t.elapsed().as_secs_f32() / GHOST_SECS).min(1.0);
            return (lerp(GHOST_LEFT, 1.0, ease(k)), k < 1.0);
        }
        (1.0, false)
    })
}

/// The island tracks the mouse itself, by position, every 100 ms. Window
/// messages are unreliable here: while it lets clicks through it gets none,
/// and right after that changes Windows can report a leave that never was.
fn poll_cursor() {
    let (clickthru, r, hovered, vis) = UI.with(|u| {
        let u = u.borrow();
        (u.clickthru, u.notch, u.isl_hover.is_some(), u.isl_vis)
    });
    if state::paused() || !vis {
        return;
    }
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let m = if hovered { 3 } else { 0 };
    let inside = pt.x >= r.left - m && pt.x < r.right + m && pt.y >= r.top && pt.y < r.bottom + m;
    let held = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) } < 0;
    if hovered {
        let left = UI.with(|u| {
            let mut u = u.borrow_mut();
            if !held {
                u.drag_in = false;
            }
            // files are being dragged over it: it waits for the drop
            if inside || u.drag_in {
                u.leave_at = None;
                return false;
            }
            let since = *u.leave_at.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(80) {
                u.leave_at = None;
                return true;
            }
            false
        });
        if left {
            on_leave(state::island());
        }
        return;
    }
    // open with the mouse away: it was pinned when the mouse left (an answer,
    // a timed pin, the input box). Close once nothing holds it any more.
    let open = UI.with(|u| {
        let u = u.borrow();
        u.target > 0.0 && u.drag.is_none()
    });
    if open && !inside && !pinned() {
        maybe_collapse();
    }
    // a button held near the small island may be a file drag on its way:
    // take mouse input for a moment so Windows shows the drag to the island
    // (which opens it), but open by itself only for a real drag of files
    let probing = UI.with(|u| u.borrow().drag_probe);
    let near_drag = held && pt.x >= r.left - 24 && pt.x < r.right + 24 && pt.y < r.bottom + 24;
    if near_drag && clickthru {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.drag_probe = true;
            u.ghost = None;
            u.dwell = None;
        });
        set_clickthru(false);
        return;
    }
    if probing {
        if near_drag {
            return;
        }
        UI.with(|u| u.borrow_mut().drag_probe = false);
        set_clickthru(true);
        return;
    }
    if !clickthru {
        if inside {
            on_hover(state::island());
        }
        return;
    }
    // came in from the left or right, at the island's height: the mouse is
    // passing by (a browser's tabs are under it), not reaching for it. Fade
    // away and let the clicks through until it leaves; coming up from below
    // still opens it.
    let ghost = UI.with(|u| {
        let mut u = u.borrow_mut();
        // a few px of slack so it does not flicker on the edge
        let near = pt.x >= r.left - 6 && pt.x < r.right + 6 && pt.y < r.bottom + 6;
        if u.ghost.is_some() {
            if near {
                return true;
            }
            u.ghost = None;
            u.ghost_end = Some(Instant::now());
            u.last_out = Some(pt);
            return false;
        }
        if inside && u.dwell.is_none() && u.last_out.is_some_and(|p| p.y < r.bottom) {
            u.ghost = Some(Instant::now());
            u.ghost_end = None;
            return true;
        }
        false
    });
    let fading = UI.with(|u| {
        let u = u.borrow();
        u.ghost.is_some_and(|t| t.elapsed().as_secs_f32() < GHOST_SECS) || u.ghost_end.is_some_and(|t| t.elapsed().as_secs_f32() < GHOST_SECS)
    });
    if fading {
        unsafe {
            SetTimer(Some(state::overlay()), T_GHOST, 15, None);
        }
    }
    if ghost {
        UI.with(|u| u.borrow_mut().dwell = None);
        return;
    }
    let dwell = UI.with(|u| {
        let mut u = u.borrow_mut();
        if !inside {
            u.dwell = None;
            u.last_out = Some(pt);
            return None;
        }
        Some(*u.dwell.get_or_insert_with(Instant::now))
    });
    if dwell.is_some_and(|d| d.elapsed() >= Duration::from_millis(90)) {
        // the mouse button held down while arriving: something is being dragged in
        let dragging = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) } < 0;
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.dwell = None;
            if dragging {
                u.tab = Tab::Tray;
            }
        });
        set_clickthru(false);
        on_hover(state::island());
    }
}

// ---- games ------------------------------------------------------------------

const GAMES: [&str; 22] = [
    "valorant-win64-shipping.exe",
    "cs2.exe",
    "csgo.exe",
    "fortniteclient-win64-shipping.exe",
    "r5apex.exe",
    "r5apex_dx12.exe",
    "leagueoflegends.exe",
    "overwatch.exe",
    "gta5.exe",
    "gta5_enhanced.exe",
    "rdr2.exe",
    "rocketleague.exe",
    "dota2.exe",
    "tslgame.exe",
    "rainbowsix.exe",
    "rainbowsix_be.exe",
    "cod.exe",
    "destiny2.exe",
    "eldenring.exe",
    "robloxplayerbeta.exe",
    "marvel-win64-shipping.exe",
    "minecraft.windows.exe",
];

fn exe_of(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit('\\').next().unwrap_or("").to_lowercase()
    }
}

/// The window in front is Windows itself, not something to step aside for:
/// the desktop, the taskbar, Start, Search, the notification center (these
/// cover the whole screen, often invisibly, once you are back on the
/// desktop), a window that is hidden, minimized or cloaked, or Tepe's own.
pub(crate) fn not_an_app(fg: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return true;
        }
        let mut cloaked = 0u32;
        if windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(fg, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return true;
        }
        let mut cls = [0u16; 96];
        let n = GetClassNameW(fg, &mut cls);
        let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "XamlExplorerHostIslandWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "NotifyIconOverflowWindow"
                | "ForegroundStaging"
                | "MultitaskingViewFrame"
                | "TaskSwitcherWnd"
                | "XamlWindow"
        ) {
            return true;
        }
        matches!(
            exe_of(fg).as_str(),
            "explorer.exe" | "searchhost.exe" | "searchapp.exe" | "startmenuexperiencehost.exe" | "shellexperiencehost.exe" | "shellhost.exe" | "textinputhost.exe" | "lockapp.exe"
        )
    }
}

/// A game, a fullscreen video or a presentation is in front.
fn game_running() -> bool {
    unsafe {
        // a presentation, wherever it runs
        if matches!(SHQueryUserNotificationState(), Ok(QUNS_PRESENTATION_MODE)) {
            return true;
        }
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == state::overlay() || fg == state::island() || not_an_app(fg) {
            return false;
        }
        // only what is in front on the island's own monitor counts: a window
        // clicked on another monitor never hides it. (Windows' own "busy"
        // answer is not used: it is one answer for every monitor, and it says
        // busy for the desktop too.)
        let mine = MonitorFromWindow(state::island(), MONITOR_DEFAULTTONEAREST);
        let theirs = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if mine != theirs {
            return false;
        }
        // a game by name, or anything covering the whole monitor (taskbar
        // included) without just being maximized
        if GAMES.contains(&exe_of(fg).as_str()) {
            return true;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(fg, &mut r);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(theirs, &mut mi);
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom && !IsZoomed(fg).as_bool()
    }
}

fn check_game() {
    let set = state::settings();
    let now = set.game_hide && game_running();
    if now == state::paused() {
        return;
    }
    state::PAUSED.store(now, Ordering::Relaxed);
    let h = state::overlay();
    unsafe {
        if now {
            // step aside completely: hidden, no timers, no sampling
            input::close();
            for t in [T_ANIM, T_PROGRESS, T_MARQUEE, T_FACE, T_BLINK, T_POLL] {
                let _ = KillTimer(Some(h), t);
            }
            fast_timers(false);
            ANIM_CHAIN.store(false, Ordering::Relaxed);
            UI.with(|u| u.borrow_mut().anim_last = None);
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.face_on = false;
                u.t = 0.0;
                u.target = 0.0;
                u.isl_hover = None;
                u.strip_hover = None;
            });
            sysmon::WANT.store(false, Ordering::Relaxed);
            let _ = ShowWindow(state::overlay(), SW_HIDE);
            let _ = ShowWindow(state::island(), SW_HIDE);
        } else {
            SetTimer(Some(h), T_BLINK, 3700, None);
            SetTimer(Some(h), T_POLL, 30, None);
            render();
        }
    }
}

// ---- render / visibility ----------------------------------------------------

fn prepare() -> Option<Env> {
    if state::paused() {
        return None;
    }
    let e = env()?;
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.env = Some(e);
        u.marquee = false;
    });
    Some(e)
}

thread_local! {
    /// set while the open island's content is drawn ahead of a move
    static PREBUILD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// the expanded content drawn once for the current open / close move:
    /// (canvas width, pixels, its hits)
    static CONTENT: std::cell::RefCell<Option<(i32, Vec<u32>, Vec<(RECT, Hit)>)>> = const { std::cell::RefCell::new(None) };
    /// the frame being drawn is the open / close move's own
    static IN_ANIM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn render_isl_only(e: &Env) {
    // while the island moves only the move draws it, one frame per tick;
    // anything else that wants a frame is drawn by the next one anyway
    if UI.with(|u| u.borrow().anim_last.is_some()) && !IN_ANIM.with(|f| f.get()) {
        return;
    }
    let h = state::island();
    let vis = e.set.island() && {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.cur_hover = u.isl_hover;
        });
        crate::state::perf::time(crate::state::perf::ISLAND, || render_island(h, e))
    };
    if !vis {
        set_face_timer(false);
        sysmon::WANT.store(false, Ordering::Relaxed);
    }
    UI.with(|u| u.borrow_mut().isl_vis = vis);
    // small and idle: let clicks through
    let small = UI.with(|u| {
        let u = u.borrow();
        u.t == 0.0 && u.target == 0.0 && u.isl_hover.is_none()
    });
    set_clickthru(vis && small && !pinned());
}

fn render() {
    let Some(e) = prepare() else { return };
    let strip_vis = e.set.strip() && {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.cur_hover = u.strip_hover;
        });
        crate::state::perf::time(crate::state::perf::STRIP, || render_strip(state::overlay(), &e))
    };
    UI.with(|u| u.borrow_mut().strip_vis = strip_vis);
    if !strip_vis {
        crate::taskbar::STRIP_W.store(0, Ordering::Relaxed);
    }
    render_isl_only(&e);
    update_visibility();
}

fn render_island_frame() {
    let marquee = UI.with(|u| u.borrow().marquee);
    let Some(e) = prepare() else { return };
    render_isl_only(&e);
    if marquee {
        UI.with(|u| u.borrow_mut().marquee = true);
    }
}

fn update_visibility() {
    let paused = state::paused();
    let (sv, iv) = UI.with(|u| {
        let u = u.borrow();
        (u.strip_vis, u.isl_vis)
    });
    for (h, vis) in [(state::overlay(), sv), (state::island(), iv)] {
        unsafe {
            if !vis || paused {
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
    if input::is_open() || state::paused() {
        return;
    }
    for h in [state::overlay(), state::island()] {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }
    crate::taskbar::restack();
}

/// Tooltip text, lyrics lookup and one-time low battery notifications.
fn on_update(h: HWND) {
    let (media, _, batts) = snapshot();
    let set = state::settings();
    let mut tip = String::from(state::APP);
    if let Some(s) = headline(&claude::snapshot()) {
        tip.push_str(&format!("\nClaude · {}: {}", s.project, crate::i18n::mixed_plain(&s.detail)));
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
        if set.lyrics && set.island() && !m.title.trim().is_empty() && !state::paused() {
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

    if !set.low_alert || state::paused() {
        return;
    }
    UI.with(|u| {
        let mut u = u.borrow_mut();
        for b in &batts {
            let crit_key = format!("{}!", b.name);
            if b.charging || b.level.is_some_and(|l| l > 25) {
                u.alerted.retain(|k| *k != b.name && *k != crit_key);
                continue;
            }
            let Some(l) = b.level else { continue };
            let msg = format!("{}: %{}", b.name, l);
            if l <= 10 {
                if !u.alerted.contains(&crit_key) {
                    u.alerted.push(crit_key);
                    if !u.alerted.contains(&b.name) {
                        u.alerted.push(b.name.clone());
                    }
                    tray::balloon(h, "Pil çok azaldı", &msg);
                    crate::notifs::push(crate::notifs::Icon::Battery, "Pil çok azaldı", &msg, None);
                }
            } else if l <= 20 && !u.alerted.contains(&b.name) {
                u.alerted.push(b.name.clone());
                tray::balloon(h, "Pil azaldı", &msg);
                crate::notifs::push(crate::notifs::Icon::Battery, "Pil azaldı", &msg, None);
            }
        }
    });
}

fn on_claude(h: HWND, json: &str) {
    let alert = claude::apply(json);
    UI.with(|u| u.borrow_mut().last_active = Instant::now());
    if state::settings().claude_alert && !state::paused() {
        match alert {
            claude::Alert::Done { project, text } => {
                crate::notifs::push(crate::notifs::Icon::Claude, &format!("Claude bitirdi · {project}"), &text, None);
                tray::balloon(h, &format!("Claude bitirdi · {project}"), &text)
            }
            claude::Alert::Permission { project, text } => {
                crate::notifs::push(crate::notifs::Icon::Claude, &format!("Claude izin bekliyor · {project}"), &text, None);
                tray::balloon(h, &format!("Claude izin bekliyor · {project}"), &text)
            }
            claude::Alert::None => {}
        }
    }
    on_update(h);
    render();
    settings_win::refresh();
}

/// A tool from its tile or its Ctrl+Alt shortcut.
fn tool(a: ToolAct, hotkey: bool) {
    let h = state::overlay();
    match a {
        ToolAct::Awake => {
            let on = tools::toggle_awake();
            if hotkey {
                tray::balloon(h, "Uyanık tut", if on { "Bilgisayar ve ekran uyumayacak" } else { "Kapandı; normal uyku ayarları geçerli" });
            }
        }
        ToolAct::Shot => tools::screenshot(),
        ToolAct::Color if hotkey => tools::pick_color(h),
        ToolAct::Color => tray::balloon(h, "Renk seç", "Fareyi istediğin rengin üstüne götür ve Ctrl+Alt+P'ye bas"),
        ToolAct::Calc => {
            let ready = UI.with(|u| {
                let u = u.borrow();
                u.t >= 1.0 && u.tab == Tab::Tools
            });
            if ready {
                open_input(Purpose::Calc);
            } else if state::settings().island() && !state::paused() {
                UI.with(|u| {
                    let mut u = u.borrow_mut();
                    u.calc_after_open = true;
                    u.pin_until = Some(Instant::now() + Duration::from_secs(4));
                });
                open_island(Tab::Tools);
            }
        }
        ToolAct::Stopwatch => tools::stopwatch_toggle(),
        ToolAct::StopwatchReset => tools::stopwatch_reset(),
        ToolAct::Memo => tools::memo_toggle(h),
        ToolAct::MemoOpen => tools::open_memos(),
        ToolAct::Pin => {
            let on = UI.with(|u| {
                let mut u = u.borrow_mut();
                u.pin_open = !u.pin_open;
                u.pin_open
            });
            if on {
                if UI.with(|u| u.borrow().t) < 1.0 {
                    open_island(UI.with(|u| u.borrow().tab));
                }
            } else {
                maybe_collapse();
            }
        }
        ToolAct::ClearClips => extras::clear_clips(),
        ToolAct::Record => tools::record_screen(),
        ToolAct::Ping => tools::ping_toggle(),
        ToolAct::Mixer => {
            tool_view(1);
            audio::WANT_MIX.store(true, Ordering::Relaxed);
            audio::refresh();
        }
        ToolAct::Games => {
            if crate::games::GAMES.lock().unwrap().is_none() {
                crate::games::scan();
            }
            tool_view(2);
        }
        ToolAct::Back => tool_view(0),
        ToolAct::NextPage => UI.with(|u| {
            let mut u = u.borrow_mut();
            u.list_scroll = if u.list_scroll < u.list_len { u.list_scroll + 1 } else { 0 };
        }),
    }
    if tools::ticking() {
        unsafe {
            SetTimer(Some(h), T_TIMER, 1000, None);
        }
    }
    render();
}

/// Futbol's match and team pages, under a header with a back button.
fn draw_fb_detail(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, (ml, mt, mr, mb): (i32, i32, i32, i32), ae: f32, dpi: u32) {
    use crate::football::{Kind, Phase};
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let mw = mr - ml;
    let hh = si(24);
    let back = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>| {
        c.surface(ml as f32, mt as f32, hh as f32, hh as f32, sf(12.0), WHITE, 0.1 * ae);
        c.text(ml, mt, hh, hh, "\u{E72B}", &f.small_icon, WHITE, ae * 0.9, Align::Center);
        hits.push((RECT { left: ml, top: mt, right: ml + hh, bottom: mt + hh }, Hit::FbBack));
    };
    let note = |c: &mut Canvas, s: &str| c.text(ml, mt, mw, mb - mt, s, &f.sub, WHITE, ae * 0.5, Align::Center);
    let orange = 0xF7B08C;
    let blue = 0x7FB8FF;
    let red = 0xFF6B6B;
    let crest = |c: &mut Canvas, id: &str, x: i32, y: i32, s: f32| match crate::football::logo(id) {
        Some(lg) => c.image(&lg, x as f32, y as f32, s, 0.0, ae),
        None => c.surface(x as f32 + s * 0.15, y as f32 + s * 0.15, s * 0.7, s * 0.7, s * 0.35, WHITE, 0.15 * ae),
    };
    let (page, sub) = UI.with(|u| (u.borrow().fb_nav.last().cloned(), u.borrow().fb_sub));
    if let Some(FbPage::Team(tid, tname)) = page {
        back(c, hits);
        crest(c, &tid, ml + hh + si(8), mt + si(2), sf(20.0));
        c.text(ml + hh + si(34), mt, mw / 2, hh, &raw(&tname), &f.title_big, WHITE, ae, Align::Left);
        let team = crate::football::TEAM.lock().unwrap().clone();
        let t = match team {
            None => return note(c, "Takım yükleniyor…"),
            Some(Err(e)) => return note(c, &e),
            Some(Ok(t)) => t,
        };
        c.text(ml + mw / 2, mt, mw / 2, hh, "tüm turnuvalar · maça tıkla", &f.small, WHITE, ae * 0.4, Align::Right);
        let top = mt + si(32);
        let cw = (mw - si(10)) / 2;
        let rh = si(24);
        let per = ((mb - top - si(18)) / rh).max(1) as usize;
        let more = t.results.len().max(t.fixtures.len()).saturating_sub(per);
        let scroll = UI.with(|u| u.borrow().list_scroll).min(more);
        UI.with(|u| u.borrow_mut().list_len = more);
        for (col, (title, games)) in [("Son maçlar", &t.results), ("Sıradaki maçlar", &t.fixtures)].into_iter().enumerate() {
            let x = ml + col as i32 * (cw + si(10));
            c.text(x, top, cw, si(16), title, &f.label, WHITE, ae * 0.5, Align::Left);
            if games.is_empty() {
                c.text(x, top + si(20), cw, si(20), "—", &f.sub, WHITE, ae * 0.4, Align::Left);
            }
            for (i, g) in games.iter().enumerate().skip(scroll.min(games.len().saturating_sub(per))).take(per) {
                let k = i - scroll.min(games.len().saturating_sub(per));
                let y = top + si(18) + k as i32 * rh;
                card(c, x, y, cw, rh - si(3), sf(7.0), ae);
                let (_, mo, d) = extras::civil_from_days(g.day);
                c.text(x + si(7), y, si(36), rh - si(3), &format!("{d:02}.{mo:02}"), &f.small, WHITE, ae * 0.55, Align::Left);
                // competition tag
                let cx = x + si(42);
                let tw = c.measure(&raw(&g.comp), &f.small) + si(8);
                c.surface(cx as f32, (y + si(4)) as f32, tw as f32, (rh - si(11)) as f32, sf(4.0), WHITE, 0.1 * ae);
                c.text(cx, y, tw, rh - si(3), &raw(&g.comp), &f.small, WHITE, ae * 0.75, Align::Center);
                let ox = cx + tw + si(6);
                crest(c, &g.opp_id, ox, y + si(3), sf(15.0));
                let opp = raw(&format!("{}{}", if g.at_home { "" } else { "@ " }, g.opp));
                let right = if g.score.is_some() { si(52) } else { si(40) };
                c.text(ox + si(19), y, x + cw - right - (ox + si(19)), rh - si(3), &opp, &f.body, WHITE, ae, Align::Left);
                match g.score {
                    Some((a, b)) => {
                        let en = crate::i18n::en();
                        let (lt, col2) = if a > b { (if en { "W" } else { "G" }, 0x5BD68A) } else if a < b { (if en { "L" } else { "M" }, red) } else { (if en { "D" } else { "B" }, 0x9A9A9A) };
                        let bx = x + cw - si(22);
                        c.text(bx - si(32), y, si(30), rh - si(3), &format!("{a}-{b}"), &f.label, WHITE, ae * 0.9, Align::Right);
                        c.fill_rrect(bx as f32, (y + si(4)) as f32, sf(15.0), sf(14.0), sf(4.0), col2, ae);
                        c.text(bx, y + si(4), si(15), si(14), lt, &f.label, 0x101010, ae, Align::Center);
                    }
                    None => c.text(x + cw - si(44), y, si(38), rh - si(3), &format!("{:02}:{:02}", g.min / 60, g.min % 60), &f.small, WHITE, ae * 0.6, Align::Right),
                }
                hits.push((RECT { left: x, top: y, right: x + cw, bottom: y + rh - si(3) }, Hit::FbGame(col == 0, i)));
            }
        }
        return;
    }
    back(c, hits);
    let det = crate::football::DETAIL.lock().unwrap().clone();
    let d = match det {
        None => return note(c, "Maç yükleniyor…"),
        Some(Err(e)) => return note(c, &e),
        Some(Ok(d)) => d,
    };
    // header: crest home  score  away crest; the clock and competition under the score
    let mid = ml + mw / 2;
    let sw = si(96);
    let nw = mw / 2 - sw / 2 - hh - si(40);
    let hy = mt - si(2);
    let hl = hh + si(4);
    let hx = mid - sw / 2 - nw - si(6);
    c.text(hx, hy, nw, hl, &raw(&d.home.1), &f.title_big, WHITE, ae, Align::Right);
    let tw = c.measure(&raw(&d.home.1), &f.title_big).min(nw);
    crest(c, &d.home.0, mid - sw / 2 - si(6) - tw - si(26), hy + hl / 2 - si(10), sf(20.0));
    hits.push((RECT { left: hx - si(26), top: hy, right: mid - sw / 2, bottom: hy + hl }, Hit::FbTeam(true)));
    let ax = mid + sw / 2 + si(6);
    c.text(ax, hy, nw, hl, &raw(&d.away.1), &f.title_big, WHITE, ae, Align::Left);
    let tw = c.measure(&raw(&d.away.1), &f.title_big).min(nw);
    crest(c, &d.away.0, ax + tw + si(6), hy + hl / 2 - si(10), sf(20.0));
    hits.push((RECT { left: mid + sw / 2, top: hy, right: ax + nw + si(26), bottom: hy + hl }, Hit::FbTeam(false)));
    let score = if d.phase == Phase::Pre { "–".to_string() } else { format!("{} - {}", d.hs, d.aws) };
    c.text(mid - sw / 2, hy - si(2), sw, hl, &score, &f.big_num, WHITE, ae, Align::Center);
    let ccol = if d.phase == Phase::Live { red } else { WHITE };
    if d.phase == Phase::Live {
        let cw2 = c.measure(&d.clock, &f.label);
        c.fill_rrect((mid - cw2 / 2 - si(10)) as f32, (hy + hl + si(5)) as f32, sf(6.0), sf(6.0), sf(3.0), red, ae);
    }
    c.text(mid - sw, hy + hl, sw * 2, si(16), &d.clock, &f.label, ccol, ae * 0.85, Align::Center);
    c.text(mid + sw, hy + hl, mr - mid - sw, si(16), &raw(&d.comp), &f.small, WHITE, ae * 0.4, Align::Right);
    // sub-tabs: summary / line-ups
    let py = hy + hl;
    let mut px = ml;
    let names = ["Özet", "Kadrolar"];
    let mut srects = Vec::new();
    for name in names {
        let w = c.measure(name, &f.label) + si(16);
        srects.push((px as f32, py as f32, w as f32, si(17) as f32));
        px += w + si(6);
    }
    let sslide = motion::select("fb-sub", &srects, Some(sub as usize), None);
    for (i, r) in srects.iter().enumerate() {
        if sub as usize != i {
            c.fill_rrect(r.0, r.1, r.2, r.3, sf(8.5), WHITE, 0.06 * ae);
        }
    }
    if let Some(s) = &sslide {
        motion::sel_under(c, s, false, WHITE, 0.18, ae);
    }
    for (i, name) in names.iter().enumerate() {
        let r = srects[i];
        let cov = sslide.map_or(0.0, |s| s.cover(r.0, r.1, r.2, r.3));
        c.text(r.0 as i32, py, r.2 as i32, si(17), name, &f.label, WHITE, ae * lerp(0.6, 1.0, cov), Align::Center);
        hits.push((RECT { left: r.0 as i32, top: py, right: (r.0 + r.2) as i32, bottom: py + si(17) }, Hit::FbSub(i as u8)));
    }
    if let Some(s) = &sslide {
        motion::sel_over(c, s, sf(1.0), ae);
    }
    let top = py + si(22);
    if sub == 1 {
        // the two elevens on one pitch, home attacking to the right
        let Some((hl_, al_)) = &d.lineups else {
            return c.text(ml, top, mw, mb - top, "Kadrolar henüz açıklanmadı · maçtan ~1 saat önce gelir", &f.sub, WHITE, ae * 0.5, Align::Center);
        };
        let (px0, py0, pw, ph) = (ml, top, mw, mb - top + si(6));
        c.fill_rrect(px0 as f32, py0 as f32, pw as f32, ph as f32, sf(8.0), 0x2F6B3F, 0.35 * ae);
        c.stroke_rrect(px0 as f32, py0 as f32, pw as f32, ph as f32, sf(8.0), 1.0, WHITE, 0.15 * ae);
        c.surface((px0 + pw / 2) as f32, py0 as f32, 1.0, ph as f32, 0.0, WHITE, 0.15 * ae);
        c.stroke_rrect((px0 + pw / 2 - si(18)) as f32, (py0 + ph / 2 - si(18)) as f32, sf(36.0), sf(36.0), sf(18.0), 1.0, WHITE, 0.15 * ae);
        for (lu, home) in [(hl_, true), (al_, false)] {
            let col = if home { orange } else { blue };
            let n = lu.lines.len().max(2) as i32;
            // names sit on the outer side of each dot, so the halves never meet
            let span = pw / 2 - si(78);
            c.text(if home { px0 + si(6) } else { px0 + pw - si(80) }, py0 + si(1), si(74), si(14), &lu.formation, &f.small, WHITE, ae * 0.55, if home { Align::Left } else { Align::Right });
            for (li, line) in lu.lines.iter().enumerate() {
                let off = si(8) + li as i32 * span / (n - 1);
                let x = if home { px0 + off } else { px0 + pw - off - si(14) };
                let k = line.len().max(1) as i32;
                for (j, pl) in line.iter().enumerate() {
                    // a side's left is up when it attacks right
                    let j = if home { j as i32 } else { k - 1 - j as i32 };
                    let y = py0 + si(6) + (2 * j + 1) * (ph - si(12)) / (2 * k) - si(7);
                    c.fill_rrect(x as f32, y as f32, sf(14.0), sf(14.0), sf(7.0), col, ae);
                    c.text(x - si(3), y, si(20), si(14), &pl.num, &f.small, 0x101010, ae, Align::Center);
                    let nw = (span / (n - 1) - si(18)).clamp(si(30), si(54));
                    if home {
                        c.text(x + si(16), y, nw, si(14), &raw(&pl.name), &f.small, WHITE, ae * 0.9, Align::Left);
                    } else {
                        c.text(x - nw - si(2), y, nw, si(14), &raw(&pl.name), &f.small, WHITE, ae * 0.9, Align::Right);
                    }
                }
            }
        }
        return;
    }
    // summary: left, what happened; right, the numbers
    let ew = mw * 9 / 20;
    let sx = ml + ew + si(14);
    let sw2 = mr - sx;
    let rh = si(20);
    let evs: Vec<_> = d.events.iter().filter(|e| e.kind != Kind::Sub).collect();
    let per = ((mb - top) / rh).max(1) as usize;
    let srh = si(22);
    let sper = ((mb - top + si(4)) / srh).max(1) as usize;
    // one wheel scrolls both columns
    let more = evs.len().saturating_sub(per).max(d.stats.len().saturating_sub(sper));
    let scroll = UI.with(|u| u.borrow().list_scroll).min(more);
    UI.with(|u| u.borrow_mut().list_len = more);
    let start = scroll.min(evs.len().saturating_sub(per));
    if evs.is_empty() {
        c.text(ml, top, ew, rh, if d.phase == Phase::Pre { "Maç henüz başlamadı" } else { "Henüz önemli an yok" }, &f.sub, WHITE, ae * 0.45, Align::Left);
    }
    for (i, e) in evs.iter().skip(start).take(per).enumerate() {
        let y = top + i as i32 * rh;
        let (ic, col) = match e.kind {
            Kind::Goal | Kind::PenGoal => ("\u{26BD}", WHITE),
            Kind::OwnGoal => ("\u{26BD}", red),
            Kind::PenMiss => ("\u{2715}", red),
            Kind::Yellow => ("", 0xF5D33B),
            Kind::Red => ("", red),
            _ => ("·", WHITE),
        };
        // "Marc Pubill" -> "M. Pubill"
        let name = match e.player.split_once(' ') {
            Some((a, b)) if e.player.chars().count() > 10 => format!("{}. {b}", a.chars().next().unwrap_or(' ')),
            _ => e.player.clone(),
        };
        let who = match e.kind {
            Kind::OwnGoal => format!("{name} {}", crate::i18n::t("(k.k.)")),
            Kind::PenGoal => format!("{name} {}", crate::i18n::t("(pen.)")),
            Kind::PenMiss => format!("{name} {}", crate::i18n::t("kaçırdı")),
            _ => name,
        };
        let who = raw(&who);
        let half = ew / 2;
        let x = if e.home { ml } else { ml + half };
        c.text(x, y, si(30), rh, &e.min, &f.label, WHITE, ae * 0.5, Align::Left);
        let ix = x + si(32);
        if ic.is_empty() {
            c.fill_rrect(ix as f32 + sf(2.0), (y + rh / 2 - si(6)) as f32, sf(9.0), sf(12.0), sf(2.0), col, ae);
        } else {
            c.text(ix, y, si(14), rh, ic, &f.sym, col, ae, Align::Center);
        }
        let bold = if e.kind.goal() { &f.label } else { &f.small };
        c.text(ix + si(18), y, half - si(52), rh, &who, bold, WHITE, ae * 0.9, Align::Left);
    }
    c.surface((sx - si(8)) as f32, top as f32, sf(1.0), (mb - top) as f32, 0.0, WHITE, 0.08 * ae);
    if d.stats.is_empty() {
        c.text(sx, top, sw2, rh, "İstatistik yok", &f.sub, WHITE, ae * 0.45, Align::Left);
    }
    let sstart = scroll.min(d.stats.len().saturating_sub(sper));
    for (i, s) in d.stats.iter().skip(sstart).take(sper).enumerate() {
        let y = top + i as i32 * srh;
        c.text(sx, y, si(36), si(15), &s.home, &f.label, WHITE, ae, Align::Left);
        c.text(sx, y, sw2, si(15), s.label, &f.small, WHITE, ae * 0.6, Align::Center);
        c.text(mr - si(36), y, si(36), si(15), &s.away, &f.label, WHITE, ae, Align::Right);
        let by = y + si(16);
        let hw = (sw2 as f32 * s.frac).round();
        c.surface(sx as f32, by as f32, sw2 as f32, sf(3.0), sf(1.5), WHITE, 0.15 * ae);
        c.fill_rrect(sx as f32, by as f32, hw, sf(3.0), sf(1.5), if s.frac >= 0.5 { orange } else { 0xC9C9C9 }, ae);
    }
}
/// Genel's cards, in their order; settings sizes each one.
pub const HOME_WIDGETS: [&str; 11] = ["Müzik", "Claude", "Gemini", "Takvim", "Hava", "Futbol", "Sistem", "Piller", "Sayaç", "Bildirimler", "Yapılacaklar"];

/// A weather code as a Segoe UI Symbol glyph and its color.
fn wx_glyph(code: u32, day: bool) -> (&'static str, u32) {
    match code {
        0 if day => ("\u{2600}", 0xFFD15C),
        0 => ("\u{263E}", 0xC9D4FF),
        1 | 2 => ("\u{26C5}", 0xFFE08A),
        51..=67 | 80..=82 => ("\u{2602}", 0x7FB8FF),
        71..=77 | 85 | 86 => ("\u{2744}", 0xE0F0FF),
        95..=99 => ("\u{26A1}", 0xFFD15C),
        _ => ("\u{2601}", 0xC9C9C9),
    }
}

/// When a to-do is due, as a short label and its color.
fn todo_due(t: &crate::todo::Todo, today: i64, now: i32) -> (String, u32) {
    let Some(d) = t.due else { return (String::new(), 0) };
    let day = match d - today {
        0 => "Bugün".to_string(),
        1 => "Yarın".to_string(),
        -1 => "Dün".to_string(),
        2..=6 => crate::i18n::day((extras::weekday(d) as usize + 1) % 7).to_string(),
        _ => {
            let (_, m, dd) = extras::civil_from_days(d);
            format!("{dd} {}", crate::i18n::month((m as usize + 11) % 12))
        }
    };
    let txt = match t.time {
        Some(m) => format!("{day} {:02}:{:02}", m / 60, m % 60),
        None => day,
    };
    let late = d < today || (d == today && t.time.is_some_and(|m| m <= now));
    let col = if t.done {
        0x9A9A9A
    } else if late {
        0xFF6B6B
    } else if d == today {
        0xF7B08C
    } else {
        0x7FB8FF
    };
    (txt, col)
}
/// music full, Claude and Nova half
pub const HOME_DEFAULT: u32 = 2 | (1 << 2) | (1 << 4);

/// Tab names in the bar's order, for the settings.
/// The old Nova tab in TABS and its Genel card: gone, but their places stay
/// so saved orders, sizes and hidden bits keep meaning the same things.
pub const GEMINI_CARD: usize = 2;

pub fn tab_names() -> Vec<&'static str> {
    TABS.iter().map(|t| t.2).collect()
}

/// TABS entries the settings never offer (Nova, Araçlar).
pub const GONE_TABS: [usize; 2] = [3, 8];

/// A label over one line, centred in a card.
#[allow(clippy::too_many_arguments)]
fn mini_text(c: &mut Canvas, f: &Fonts, x: i32, y: i32, w: i32, h: i32, label: &str, line: &str, ae: f32, dpi: u32) {
    let si = |v: i32| v * dpi as i32 / 96;
    c.text(x, y + h / 2 - si(17), w, si(16), label, &f.small, WHITE, ae * 0.5, Align::Left);
    scroll_text(c, x, y + h / 2 - si(2), w, si(20), line, &f.title, WHITE, ae, dpi);
}

/// What the small Genel cards say: (icon, color, label, line, tab it opens).
fn home_info(i: usize, batts: &[Battery]) -> (&'static str, u32, String, String, Option<Tab>) {
    let grey = 0x9A9A9A;
    match i {
        3 => match extras::next_event() {
            Some(ev) => {
                let (today, _) = extras::today();
                let when = match ev.min {
                    Some(m) if ev.day == today => format!("{:02}:{:02}", m / 60, m % 60),
                    _ if ev.day == today => "Bugün".into(),
                    _ if ev.day == today + 1 => "Yarın".into(),
                    _ => format!("{} gün sonra", ev.day - today),
                };
                ("\u{E787}", 0xF7B08C, format!("Takvim · {when}"), raw(&ev.title), Some(Tab::Calendar))
            }
            None => ("\u{E787}", grey, "Takvim".into(), "Yaklaşan bir şey yok".into(), Some(Tab::Calendar)),
        },
        4 => match extras::weather() {
            Some(w) => {
                let (_, col) = wx_glyph(w.code, w.is_day);
                let lbl = match w.daily.first() {
                    Some(d) => format!("Hava · {:.0}° / {:.0}°", d.1, d.2),
                    None => "Hava".into(),
                };
                ("\u{E753}", col, lbl, format!("{:.0}° {}", w.temp, extras::sky(w.code)), Some(Tab::Weather))
            }
            None => ("\u{E753}", grey, "Hava".into(), "—".into(), Some(Tab::Weather)),
        },
        10 => {
            let ts = crate::todo::all();
            let open: Vec<_> = crate::todo::sorted(&ts).into_iter().filter(|&i| !ts[i].done).collect();
            match open.first() {
                Some(&i) => {
                    let (today, now) = extras::today();
                    let (when, col) = todo_due(&ts[i], today, now);
                    let lbl = if when.is_empty() { format!("Yapılacak · {}", open.len()) } else { format!("Yapılacak · {when}") };
                    ("\u{E73A}", if when.is_empty() { 0x9AD0A0 } else { col }, lbl, raw(&ts[i].text), Some(Tab::Todo))
                }
                None => ("\u{E73A}", grey, "Yapılacaklar".into(), "Hepsi tamam".into(), Some(Tab::Todo)),
            }
        }
        5 => {
            use crate::football::Phase;
            let ms = crate::football::MATCHES.lock().unwrap().clone().unwrap_or_default();
            let m = ms.iter().find(|m| m.phase == Phase::Live && m.fav).or(ms.iter().find(|m| m.phase == Phase::Live)).or(ms.iter().find(|m| m.fav)).or(ms.first());
            match m {
                Some(m) if m.phase == Phase::Pre => ("\u{26BD}", WHITE, format!("Futbol · {:02}:{:02}", m.min / 60, m.min % 60), raw(&format!("{} - {}", m.home, m.away)), Some(Tab::Football)),
                Some(m) => {
                    let lbl = if m.phase == Phase::Live { format!("Canlı · {}", m.clock) } else { "Futbol · MS".into() };
                    ("\u{26BD}", if m.phase == Phase::Live { 0xFF4D4D } else { WHITE }, lbl, raw(&format!("{} {}-{} {}", m.home_abbr, m.hs, m.aws, m.away_abbr)), Some(Tab::Football))
                }
                None => ("\u{26BD}", grey, "Futbol".into(), "Maç yok".into(), Some(Tab::Football)),
            }
        }
        6 => {
            let s = sysmon::get();
            let ram = if s.ram_total > 0 { s.ram_used as f32 / s.ram_total as f32 * 100.0 } else { 0.0 };
            ("\u{E950}", 0x7FB8FF, "Sistem".into(), format!("CPU %{:.0} · RAM %{:.0}", s.cpu, ram), Some(Tab::System))
        }
        7 => match batts.iter().filter_map(|b| b.level.map(|l| (l, b))).min_by_key(|x| x.0) {
            Some((l, b)) => ("\u{E83F}", level_color(Some(l), false, 0x6CCB5F), "En düşük pil".into(), raw(&format!("{} %{l}", b.name)), Some(Tab::Devices)),
            None => ("\u{E83F}", grey, "Piller".into(), "Cihaz yok".into(), Some(Tab::Devices)),
        },
        8 => {
            let t = extras::TIMER.lock().unwrap();
            if t.active() {
                ("\u{E916}", 0xF7B08C, if t.running() { "Odak".into() } else { "Duraklatıldı".into() }, fmt_dur(t.remaining() + Duration::from_millis(999)), Some(Tab::Timer))
            } else {
                ("\u{E916}", grey, "Sayaç".into(), "Başlatmak için tıkla".into(), Some(Tab::Timer))
            }
        }
        _ => {
            let n = crate::notifs::NOTIFS.lock().unwrap();
            let unread = crate::notifs::UNREAD.load(Ordering::Relaxed);
            match n.front() {
                Some(x) => ("\u{EA8F}", if unread > 0 { 0xFF6B6B } else { WHITE }, if unread > 0 { format!("{unread} yeni bildirim") } else { "Bildirimler".into() }, crate::i18n::mixed(&x.title), Some(Tab::Notifs)),
                None => ("\u{EA8F}", grey, "Bildirimler".into(), "Bildirim yok".into(), Some(Tab::Notifs)),
            }
        }
    }
}

/// Opens a page of the Futbol tab on top of the current one.
fn fb_go(p: FbPage, sub: u8) {
    fb_load(&p);
    UI.with(|u| {
        let mut u = u.borrow_mut();
        if u.fb_nav.last() != Some(&p) {
            u.fb_nav.push(p);
        }
        u.fb_sub = sub;
        u.list_scroll = 0;
    });
}

fn fb_load(p: &FbPage) {
    match p {
        FbPage::Match(id) => crate::football::open_match(id),
        FbPage::Team(id, name) => crate::football::open_team(id, name),
    }
}

fn tool_view(v: u8) {
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.tool_view = v;
        // back on the tiles: the second page, where these tools live
        u.list_scroll = if v == 0 { 1 } else { 0 };
    });
}

fn open_island(tab: Tab) {
    set_clickthru(false);
    let start = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.tab = tab;
        u.target = 1.0;
        u.t < 1.0
    });
    if start {
        unsafe {
            SetTimer(Some(state::overlay()), T_ANIM, 10, None);
        }
    } else {
        render();
    }
}

/// While the settings are open, the island shows the tab their page changes.
pub fn settings_preview(page: Option<usize>) {
    let tab = page.and_then(|p| match p {
        0 | 8 => Some(Tab::Home),
        1 => Some(Tab::Music),
        3 => Some(Tab::Calendar),
        4 => Some(Tab::Claude),
        6 => Some(Tab::Football),
        7 => Some(Tab::Tools),
        _ => None,
    });
    match tab {
        Some(t) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.pin_until = Some(Instant::now() + Duration::from_secs(3600));
                u.tool_view = 0;
                u.fb_nav.clear();
                u.list_scroll = 0;
            });
            open_island(t);
        }
        None => {
            UI.with(|u| u.borrow_mut().pin_until = None);
            maybe_collapse();
        }
    }
}

fn maybe_collapse() {
    let hovered = UI.with(|u| u.borrow().isl_hover.is_some() || u.borrow().drag.is_some());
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
            SetTimer(Some(state::overlay()), T_ANIM, 10, None);
        }
    }
}

/// A to-do was typed: the Yapılacaklar tab asks for its date and time.
/// A date written at the end ("yarın 14:30") is picked already.
pub fn todo_draft(line: &str) {
    let (text, due, time) = crate::todo::parse(line.trim());
    if text.is_empty() {
        return;
    }
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.todo_draft = Some((text, due, time));
        u.tab = Tab::Todo;
        u.pin_until = Some(Instant::now() + Duration::from_secs(90));
    });
    render();
}

/// The picker's buttons: 0 no date, 1 today, 2 tomorrow, 3/4 a day back/on,
/// 5 no time, 6/7 an hour back/on, 8/9 15 minutes back/on, 10 cancel,
/// 11 add, 12.. a ready time (09:00, 12:00, 18:00).
fn todo_pick(k: u8) {
    let (today, now) = extras::today();
    let done = UI.with(|u| {
        let mut u = u.borrow_mut();
        // keep the island up while picking
        u.pin_until = Some(Instant::now() + Duration::from_secs(90));
        let Some((text, day, time)) = u.todo_draft.as_mut() else { return None };
        let set_time = |t: i32, day: &mut Option<i64>, time: &mut Option<i32>| {
            let t = t.rem_euclid(1440);
            *time = Some(t);
            if day.is_none() {
                *day = Some(if t > now { today } else { today + 1 });
            }
        };
        let start = time.unwrap_or(((now / 60 + 1) * 60).min(23 * 60));
        match k {
            0 => {
                *day = None;
                *time = None;
            }
            1 => *day = Some(today),
            2 => *day = Some(today + 1),
            3 => *day = Some(day.map_or(today, |d| (d - 1).max(today))),
            4 => *day = Some(day.map_or(today, |d| d + 1)),
            5 => *time = None,
            6 => set_time(if time.is_some() { start - 60 } else { start }, day, time),
            7 => set_time(if time.is_some() { start + 60 } else { start }, day, time),
            8 => set_time(if time.is_some() { start - 15 } else { start }, day, time),
            9 => set_time(if time.is_some() { start + 15 } else { start }, day, time),
            10 => return Some(None),
            11 => return Some(Some((text.clone(), *day, *time))),
            _ => set_time([540, 720, 1080][((k - 12) as usize).min(2)], day, time),
        }
        None
    });
    if let Some(item) = done {
        if let Some((text, day, time)) = item {
            crate::todo::add_item(&text, day, time);
        }
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.todo_draft = None;
            u.pin_until = Some(Instant::now() + Duration::from_secs(3));
        });
    }
}

fn open_input(purpose: Purpose) {
    let Some(e) = UI.with(|u| u.borrow().env) else { return };
    let (r, o) = UI.with(|u| {
        let u = u.borrow();
        (u.ask_rect, u.isl_origin)
    });
    if r.right <= r.left {
        return;
    }
    let sr = RECT { left: o.x + r.left, top: o.y + r.top, right: o.x + r.right, bottom: o.y + r.bottom };
    input::open(purpose, sr, e.dpi, None);
}

// ---- input ------------------------------------------------------------------

fn track_leave(h: HWND) {
    unsafe {
        let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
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
            // it opens again on the tab it was left on (only the old Nova
            // tab, which is gone, falls back to Genel)
            if u.t == 0.0 && u.tab == Tab::Gemini {
                u.tab = Tab::Home;
            }
        }
        true
    });
    if start {
        if !island {
            track_leave(h);
        }
        unsafe {
            if island && set.expand {
                SetTimer(Some(state::overlay()), T_ANIM, 10, None);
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

/// How long opening (or closing) takes, start to end.
const ANIM_SECS: f32 = 0.17;

/// While the island moves, Windows' timers tick every millisecond or so
/// instead of every 15.6 ms, so the frames come evenly.
fn fast_timers(on: bool) {
    static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ON.swap(on, Ordering::Relaxed) != on {
        unsafe {
            if on {
                windows::Win32::Media::timeBeginPeriod(1);
            } else {
                windows::Win32::Media::timeEndPeriod(1);
            }
        }
    }
}

/// The move is running: each frame posts the next one after the screen's
/// refresh, so frames land evenly, once per refresh.
static ANIM_CHAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A tick of the starting timer: it only starts the chain of frames.
fn anim_tick(h: HWND) {
    unsafe {
        let _ = KillTimer(Some(h), T_ANIM);
    }
    if !ANIM_CHAIN.swap(true, Ordering::Relaxed) {
        prebuild_content();
        anim_step(h);
    }
}

/// Draws the open island's content into its layer before a move starts, so
/// no frame of the move has to (it is the slow part): the island stands
/// still while this runs, so the time it takes is not seen.
fn prebuild_content() {
    CONTENT.with(|cc| *cc.borrow_mut() = None);
    let Some(e) = prepare() else { return };
    if !e.set.island() || !e.set.expand {
        return;
    }
    PREBUILD.with(|p| p.set(true));
    let _ = render_island(state::island(), &e);
    PREBUILD.with(|p| p.set(false));
}

fn anim_step(h: HWND) {
    // by the clock, not by frames: a slow frame skips ahead instead of
    // slowing the whole move down
    let (done, t) = UI.with(|u| {
        let mut u = u.borrow_mut();
        let now = Instant::now();
        let dt = u.anim_last.map_or(1.0 / 60.0, |l| now.duration_since(l).as_secs_f32()).clamp(0.001, 0.05);
        u.anim_last = Some(now);
        let step = dt / ANIM_SECS;
        u.t = if u.target > u.t { (u.t + step).min(u.target) } else { (u.t - step).max(u.target) };
        (u.t == u.target, u.t)
    });
    if !done {
        fast_timers(true);
    }
    IN_ANIM.with(|f| f.set(true));
    render_island_frame();
    IN_ANIM.with(|f| f.set(false));
    if !done {
        // wait for the refresh, then the next frame (other messages are
        // handled in between)
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            let _ = PostMessageW(Some(h), state::WM_APP_ANIM, WPARAM(0), LPARAM(0));
        }
    }
    if done {
        ANIM_CHAIN.store(false, Ordering::Relaxed);
        UI.with(|u| u.borrow_mut().anim_last = None);
        CONTENT.with(|cc| *cc.borrow_mut() = None);
        if t >= 1.0 {
            // drawn for real once it stands still: live text, exact hits
            render_island_frame();
        }
        fast_timers(false);
        unsafe {
            let _ = KillTimer(Some(h), T_ANIM);
            if t >= 1.0 {
                SetTimer(Some(h), T_PROGRESS, 500, None);
                if UI.with(|u| std::mem::take(&mut u.borrow_mut().calc_after_open)) {
                    open_input(Purpose::Calc);
                }
            } else {
                let _ = KillTimer(Some(h), T_PROGRESS);
                input::close();
                render_island_frame();
            }
        }
    }
}

/// Claude Code use: the current 5-hour window and the last seven days.
#[allow(clippy::too_many_arguments)]
fn draw_usage(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, f: &Fonts, ae: f32, dpi: u32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let u = crate::usage::USAGE.lock().unwrap().clone();
    let orange = 0xE8916A;
    if !u.ready {
        c.text(x, y, w, si(22), "Kullanım hesaplanıyor…", &f.title, WHITE, ae * 0.6, Align::Left);
        return;
    }
    let half = (w - si(12)) / 2;
    // left card: the 5-hour window
    card(c, x, y, half, h, sf(10.0), ae);
    let ix = x + si(12);
    let iw = half - si(24);
    // without Claude's own report these are estimates from the logs
    let est = if u.exact { "" } else { " · TAHMİNİ" };
    c.text(ix, y + si(8), iw, si(16), &format!("5 SAATLİK SINIR{est}"), &f.label, WHITE, ae * 0.45, Align::Left);
    match u.window_start {
        Some(st) => {
            let now = crate::usage::now_unix();
            let left = (st + 5 * 3600 - now).max(0);
            c.text(ix, y + si(26), iw, si(26), &format!("%{:.0}", u.window_pct * 100.0), &f.big_num, limit_color(u.window_pct), ae, Align::Left);
            c.text(ix, y + si(54), iw, si(16), &format!("{} token · {} mesaj", crate::usage::short(u.window_tokens), u.window_msgs), &f.small, WHITE, ae * 0.55, Align::Left);
            let by = y + h - si(30);
            c.surface(ix as f32, by as f32, iw as f32, sf(5.0), sf(2.5), WHITE, 0.14 * ae);
            c.fill_rrect(ix as f32, by as f32, iw as f32 * u.window_pct, sf(5.0), sf(2.5), limit_color(u.window_pct), ae);
            let at = clock_at(st + 5 * 3600);
            c.text(ix, by + si(8), iw, si(16), &format!("{at}'de yenilenir · {} sa {} dk", left / 3600, left % 3600 / 60), &f.small, WHITE, ae * 0.6, Align::Left);
        }
        None => {
            c.text(ix, y + si(28), iw, si(22), "Açık pencere yok", &f.title, WHITE, ae * 0.85, Align::Left);
            c.text(ix, y + si(50), iw, si(16), "İlk mesajla 5 saatlik pencere başlar", &f.small, WHITE, ae * 0.5, Align::Left);
        }
    }
    // right card: seven days
    let rx = x + half + si(12);
    card(c, rx, y, half, h, sf(10.0), ae);
    let jx = rx + si(12);
    let jw = half - si(24);
    c.text(jx, y + si(8), jw, si(16), &format!("HAFTALIK SINIR{est}"), &f.label, WHITE, ae * 0.45, Align::Left);
    c.text(jx, y + si(26), jw, si(26), &format!("%{:.0}", u.week_pct * 100.0), &f.big_num, limit_color(u.week_pct), ae, Align::Left);
    c.text(jx + si(64), y + si(26), jw - si(64), si(26), &format!("{} yenilenir", week_at(u.week_reset)), &f.small, WHITE, ae * 0.55, Align::Right);
    c.text(jx, y + si(54), jw, si(16), &format!("7 günde {} token · {} mesaj", crate::usage::short(u.week_tokens), u.week_msgs), &f.small, WHITE, ae * 0.55, Align::Left);
    let max = u.days.iter().copied().max().unwrap_or(0).max(1);
    let (bt, bb) = (y + si(74), y + h - si(22));
    let bw = jw / 7;
    let (today, _) = extras::today();
    for (i, d) in u.days.iter().enumerate() {
        let bh = ((bb - bt) as f32 * (*d as f32 / max as f32)).max(sf(2.0));
        let bx = jx + i as i32 * bw + si(3);
        let col = if i == 6 { orange } else { WHITE };
        c.fill_rrect(bx as f32, bb as f32 - bh, (bw - si(6)) as f32, bh, sf(2.0), col, if i == 6 { ae } else { 0.35 * ae });
        let wd = extras::weekday(today - (6 - i as i64));
        c.text(bx, bb + si(3), bw - si(6), si(14), &*if crate::i18n::en() { ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"][wd as usize] } else { ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pa"][wd as usize] }, &f.small, WHITE, ae * 0.45, Align::Center);
    }
}

/// orange while there is room, red near the limit
fn limit_color(p: f32) -> u32 {
    if p >= 0.9 {
        0xFF6B6B
    } else if p >= 0.7 {
        0xF5B83B
    } else {
        0x5AA9F0
    }
}

/// unix seconds → "07:40" local
fn clock_at(t: i64) -> String {
    let m = (t + extras::utc_offset() as i64 * 60).rem_euclid(86400) / 60;
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// unix seconds → "Çar 18:00" local
fn week_at(t: i64) -> String {
    let day = (t + extras::utc_offset() as i64 * 60).div_euclid(86400);
    let wd = extras::weekday(day) as usize;
    format!("{} {}", crate::i18n::day((wd + 1) % 7), clock_at(t))
}

/// Two small meters like Claude's own: the 5-hour window and the week.
fn draw_limits(c: &mut Canvas, x: i32, y: i32, w: i32, f: &Fonts, ae: f32, dpi: u32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let u = crate::usage::USAGE.lock().unwrap().clone();
    if !u.ready {
        return;
    }
    let rows = [
        ("5 saat", u.window_start.map_or(0.0, |_| u.window_pct), u.window_start.map_or("—".to_string(), |s| clock_at(s + 5 * 3600))),
        ("Hafta", u.week_pct, week_at(u.week_reset)),
    ];
    let rh = si(15);
    for (i, (name, p, at)) in rows.iter().enumerate() {
        let ry = y + i as i32 * rh;
        let lw = si(40);
        c.text(x, ry, lw, rh, name, &f.small, WHITE, ae * 0.55, Align::Left);
        let pw = si(32);
        let tw = si(58);
        let bx = x + lw;
        let bw = w - lw - pw - tw - si(8);
        let by = ry + rh / 2 - si(2);
        c.surface(bx as f32, by as f32, bw as f32, sf(4.0), sf(2.0), WHITE, 0.14 * ae);
        c.fill_rrect(bx as f32, by as f32, (bw as f32 * p).max(sf(4.0)), sf(4.0), sf(2.0), limit_color(*p), ae);
        c.text(bx + bw + si(4), ry, pw, rh, &format!("%{:.0}", p * 100.0), &f.label, WHITE, ae * 0.9, Align::Right);
        c.text(x + w - tw, ry, tw, rh, at, &f.small, WHITE, ae * 0.45, Align::Right);
    }
}

fn lp_point(lp: LPARAM) -> POINT {
    POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 }
}

fn bar_frac(r: &RECT, x: i32) -> f32 {
    // the bars have a few px of slack on each side
    let k = ((x - r.left) as f32 / (r.right - r.left).max(1) as f32).clamp(0.0, 1.0);
    ((k - 0.02) / 0.96).clamp(0.0, 1.0)
}

fn apply_drag(kind: Hit, v: f32, done: bool) {
    match kind {
        Hit::Vol(true) => audio::set_app(v),
        Hit::Vol(false) => audio::set_master(v),
        Hit::Mix(i) => {
            let stem = audio::MIXER.lock().unwrap().get(i).map(|a| a.stem.clone());
            if let Some(s) = stem {
                audio::set_session(&s, v);
            }
        }
        Hit::Seek if done => {
            let end = state::STATE.lock().unwrap().media.as_ref().map_or(0, |m| m.end);
            if end > 0 {
                state::media_cmd(Cmd::Seek((end as f64 * v as f64) as i64));
            }
        }
        Hit::FocusDial if done => set_focus(v),
        Hit::ClockSize if done => neo::set_clock_size(v),
        _ => {}
    }
}

/// The focus length picked on the ruler (0..1 → 1..60 minutes).
fn set_focus(v: f32) {
    let m = ((v * 60.0).round() as u64).clamp(1, 60);
    UI.with(|u| u.borrow_mut().focus_min = m);
}

/// Moving with the button held on a shelf file drags it (or the header:
/// all of them) out of the island, into any app or folder.
fn shelf_drag(h: HWND, wp: WPARAM, lp: LPARAM) -> bool {
    let Some((at, which)) = UI.with(|u| u.borrow().shelf_press) else { return false };
    let pt = lp_point(lp);
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    let slack = 6 * dpi / 96;
    if wp.0 & 1 == 0 {
        UI.with(|u| u.borrow_mut().shelf_press = None);
        unsafe {
            let _ = ReleaseCapture();
        }
        return false;
    }
    if (pt.x - at.x).abs() < slack && (pt.y - at.y).abs() < slack {
        return true;
    }
    UI.with(|u| u.borrow_mut().shelf_press = None);
    unsafe {
        let _ = ReleaseCapture();
    }
    // a picked file brings the rest of the picked ones along
    let all = crate::shelf::all();
    let files: Vec<_> = match which {
        Some(i) if all.get(i).is_some_and(|p| crate::shelf::is_selected(p)) => crate::shelf::selected(),
        Some(i) => all.get(i).cloned().into_iter().collect(),
        None => crate::shelf::targets(),
    };
    // with Shift held they move instead of being copied
    let mv = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    crate::shelf::drag_out(h, &files, mv);
    UI.with(|u| u.borrow_mut().dragged_out = Some(Instant::now()));
    render_island_frame();
    maybe_collapse();
    true
}

/// Drawing a box on Raf: every file it touches is picked, like on the desktop.
fn pick_box_move(lp: LPARAM) -> bool {
    let pt = lp_point(lp);
    let picked = UI.with(|u| {
        let mut u = u.borrow_mut();
        let (a, _) = u.pick_box?;
        u.pick_box = Some((a, pt));
        let (l, r) = (a.x.min(pt.x), a.x.max(pt.x));
        let (t, b) = (a.y.min(pt.y), a.y.max(pt.y));
        let mut ix: Vec<usize> = u
            .hits
            .iter()
            .filter_map(|(rc, k)| match k {
                Hit::ShelfOpen(i) if rc.left < r && rc.right > l && rc.top < b && rc.bottom > t => Some(*i),
                _ => None,
            })
            .collect();
        ix.dedup();
        Some(ix)
    });
    let Some(ix) = picked else { return false };
    crate::shelf::set_selected(&ix);
    render_island_frame();
    true
}

fn pick_box_end(h: HWND, lp: LPARAM) -> bool {
    let Some((a, _)) = UI.with(|u| u.borrow_mut().pick_box.take()) else { return false };
    unsafe {
        let _ = ReleaseCapture();
    }
    let pt = lp_point(lp);
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    // barely moved: a plain click on the empty space
    if (pt.x - a.x).abs() < 4 * dpi / 96 && (pt.y - a.y).abs() < 4 * dpi / 96 {
        crate::shelf::select_none();
    }
    render();
    true
}

/// Opens Windows' share window (Quick Share, Bağlantılı Telefon …).
fn shelf_share(h: HWND, files: &[std::path::PathBuf]) {
    if !crate::shelf::share(h, files) {
        UI.with(|u| u.borrow_mut().notice = Some(("Paylaşım penceresi açılamadı".into(), Instant::now())));
        render();
    }
}

/// Pressing on a volume bar or the timeline grabs its knob.
fn drag_start(h: HWND, lp: LPARAM) {
    if h != state::island() {
        return;
    }
    let pt = lp_point(lp);
    // a file on the shelf: it may be dragged out once the mouse moves
    let file = UI.with(|u| {
        let u = u.borrow();
        u.hits.iter().find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom).map(|f| f.1)
    });
    if let Some(Hit::ShelfArea) = file {
        UI.with(|u| u.borrow_mut().pick_box = Some((pt, pt)));
        unsafe {
            SetCapture(h);
        }
        return;
    }
    if let Some(Hit::ShelfOpen(_) | Hit::ShelfDragAll) = file {
        let which = if let Some(Hit::ShelfOpen(i)) = file { Some(i) } else { None };
        UI.with(|u| u.borrow_mut().shelf_press = Some((pt, which)));
        unsafe {
            SetCapture(h);
        }
        return;
    }
    let found = UI.with(|u| {
        let u = u.borrow();
        u.hits
            .iter()
            .find(|(r, k)| matches!(k, Hit::Vol(_) | Hit::Seek | Hit::Mix(_) | Hit::FocusDial | Hit::ClockSize) && pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
            .copied()
    });
    if let Some((r, kind)) = found {
        let v = bar_frac(&r, pt.x);
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.drag = Some((r, kind));
            u.drag_val = v;
        });
        unsafe {
            SetCapture(h);
        }
        apply_drag(kind, v, false);
        render_island_frame();
    }
}

fn drag_move(h: HWND, lp: LPARAM) -> bool {
    let Some((r, kind)) = UI.with(|u| u.borrow().drag) else { return false };
    let v = bar_frac(&r, lp_point(lp).x);
    UI.with(|u| u.borrow_mut().drag_val = v);
    apply_drag(kind, v, false);
    let _ = h;
    render_island_frame();
    true
}

fn drag_end(_h: HWND, lp: LPARAM) -> bool {
    let Some((r, kind)) = UI.with(|u| u.borrow_mut().drag.take()) else { return false };
    unsafe {
        let _ = ReleaseCapture();
    }
    apply_drag(kind, bar_frac(&r, lp_point(lp).x), true);
    render_island_frame();
    // released outside the island: let it close as usual
    maybe_collapse();
    true
}

/// While dragging this bar, the knob follows the mouse.
fn dragged(kind: Hit) -> Option<f32> {
    UI.with(|u| {
        let u = u.borrow();
        match u.drag {
            Some((_, k)) if std::mem::discriminant(&k) == std::mem::discriminant(&kind) => match (k, kind) {
                (Hit::Vol(a), Hit::Vol(b)) if a != b => None,
                (Hit::Mix(a), Hit::Mix(b)) if a != b => None,
                _ => Some(u.drag_val),
            },
            _ => None,
        }
    })
}

/// A thin bar with a round knob that expands into a glass lens while held.
#[allow(clippy::too_many_arguments)]
fn slider(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, v: f32, color: u32, a: f32, unit: f32) {
    let yb = (y + h / 2) as f32 - 2.0 * unit;
    let fw = w as f32 * v.clamp(0.0, 1.0);
    c.fill_rrect(x as f32, yb, w as f32, 4.0 * unit, 2.0 * unit, WHITE, 0.16 * a);
    c.fill_rrect(x as f32, yb, fw, 4.0 * unit, 2.0 * unit, color, 0.9 * a);
    let press = UI.with(|u| {
        let mut u = u.borrow_mut();
        let held = u.drag.is_some_and(|(r, _)| r.left < x + w && r.right > x && r.top < y + h && r.bottom > y);
        let sr = RECT { left: x, top: y, right: x + w, bottom: y + h };
        let active = held || (u.drag.is_none() && u.slider_rect == sr && (u.slider_moving || u.slider_press.x != 0.0 || u.slider_press.v != 0.0));
        if !active {
            return 0.0;
        }
        if held {
            u.slider_rect = sr;
        }
        let now = Instant::now();
        let dt = u.slider_t.map_or(0.016, |t| now.duration_since(t).as_secs_f32()).min(0.05);
        u.slider_t = Some(now);
        let moving = u.slider_press.step(if held { 1.0 } else { 0.0 }, 16.0, 0.65, dt);
        u.slider_moving = moving;
        if !moving && !held {
            u.slider_t = None;
        }
        if moving {
            unsafe {
                SetTimer(Some(state::overlay()), T_TABS, 15, None);
            }
        }
        u.slider_press.x
    });
    let p = press.clamp(-0.12, 1.15);
    let pc = press.clamp(0.0, 1.0);
    let kw = lerp(10.0 * unit, 26.0 * unit, p);
    let kh = lerp(10.0 * unit, 18.0 * unit, p);
    let kx = x as f32 + fw - kw / 2.0;
    let ky = (y + h / 2) as f32 - kh / 2.0;
    if pc < 0.02 {
        c.fill_rrect(kx, ky, kw, kh, kh / 2.0, WHITE, a);
    } else {
        c.fill_rrect(kx, ky, kw, kh, kh / 2.0, WHITE, a * (1.0 - pc));
        c.lens(kx, ky, kw, kh, kh / 2.0, 0.0, lerp(1.0, 4.0, pc) * unit, a);
    }
}

fn on_click(h: HWND, lp: LPARAM) {
    let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
    if h != state::island() {
        state::media_cmd(Cmd::Toggle);
        return;
    }
    let found = UI.with(|u| {
        let u = u.borrow();
        u.hits.iter().find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom).copied()
    });
    let hit = found.map(|f| f.1);
    // where along a bar the click landed, 0..1
    let frac = found.map_or(0.0, |(r, _)| ((pt.x - r.left) as f32 / (r.right - r.left).max(1) as f32).clamp(0.0, 1.0));
    match hit {
        Some(Hit::Media(cmd)) => state::media_cmd(cmd),
        Some(Hit::Permit(allow)) => {
            if let Some((id, ..)) = crate::permit::first() {
                crate::permit::answer(id, allow);
            }
            render();
        }
        Some(Hit::Seek) => {
            let end = state::STATE.lock().unwrap().media.as_ref().map_or(0, |m| m.end);
            if end > 0 {
                state::media_cmd(Cmd::Seek((end as f64 * frac as f64) as i64));
            }
        }
        Some(Hit::Vol(app)) => {
            // the bar has a few px of slack on each side
            let v = ((frac - 0.02) / 0.96).clamp(0.0, 1.0);
            if app {
                audio::set_app(v);
            } else {
                audio::set_master(v);
            }
        }
        Some(Hit::Mute) => audio::toggle_mute(),
        Some(Hit::Mix(i)) => apply_drag(Hit::Mix(i), ((frac - 0.02) / 0.96).clamp(0.0, 1.0), true),
        Some(Hit::MixMute(i)) => {
            let stem = audio::MIXER.lock().unwrap().get(i).map(|a| a.stem.clone());
            if let Some(s) = stem {
                audio::toggle_session_mute(&s);
            }
        }
        Some(Hit::Game(i)) => crate::games::launch(i),
        Some(Hit::FbMatch(i)) => {
            let m = crate::football::MATCHES.lock().unwrap().as_ref().and_then(|ms| ms.get(i).cloned());
            if let Some(m) = m {
                fb_go(FbPage::Match(m.id.clone()), 0);
            }
            render_island_frame();
        }
        Some(Hit::FbTeam(home)) => {
            let d = crate::football::DETAIL.lock().unwrap().clone();
            if let Some(Ok(d)) = d {
                let (id, name) = if home { d.home } else { d.away };
                fb_go(FbPage::Team(id, name), 0);
            }
            render_island_frame();
        }
        Some(Hit::FbGame(results, i)) => {
            let t = crate::football::TEAM.lock().unwrap().clone();
            if let Some(Ok(t)) = t {
                if let Some(g) = if results { t.results.get(i) } else { t.fixtures.get(i) } {
                    fb_go(FbPage::Match(g.id.clone()), 0);
                }
            }
            render_island_frame();
        }
        Some(Hit::FbFilter(k)) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.fb_filter = k;
                u.list_scroll = 0;
            });
            render();
        }
        Some(Hit::FbSub(s)) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.fb_sub = s;
                u.list_scroll = 0;
            });
            render_island_frame();
        }
        Some(Hit::FbBack) => {
            let top = UI.with(|u| {
                let mut u = u.borrow_mut();
                u.fb_nav.pop();
                u.list_scroll = 0;
                u.fb_sub = 0;
                u.fb_nav.last().cloned()
            });
            match top {
                Some(p) => fb_load(&p),
                None => crate::football::close_match(),
            }
            render_island_frame();
        }
        Some(Hit::NotifOpen(i)) => {
            let link = crate::notifs::NOTIFS.lock().unwrap().get(i).and_then(|n| n.link.clone());
            if link.as_deref() == Some("update:") {
                settings_win::open_page(9);
            } else if let Some((kind, id)) = link.as_deref().and_then(|l| l.split_once(':')) {
                UI.with(|u| {
                    let mut u = u.borrow_mut();
                    u.tab = Tab::Football;
                    u.fb_nav.clear();
                });
                fb_go(FbPage::Match(id.to_string()), if kind == "lineup" { 1 } else { 0 });
            }
            render_island_frame();
        }
        Some(Hit::NotifClear) => {
            crate::notifs::clear();
            render_island_frame();
        }
        Some(Hit::CalPrev | Hit::CalNext) => {
            let d = if matches!(hit, Some(Hit::CalPrev)) { -1 } else { 1 };
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.cal_off = (u.cal_off + d).clamp(-24, 24);
                u.cal_sel = None;
                u.list_scroll = 0;
            });
            render_island_frame();
        }
        Some(Hit::Tool(a)) => tool(a, false),
        Some(Hit::ClipDel(i)) => {
            extras::remove_clip(i);
            render_island_frame();
        }
        Some(Hit::CalDay(day)) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.cal_sel = Some(day);
                u.list_scroll = 0;
            });
            render_island_frame();
        }
        Some(Hit::Tab(tab)) => {
            input::close();
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.tab = tab;
                u.list_scroll = 0;
                u.tool_view = 0;
                u.fb_nav.clear();
            });
            crate::football::close_match();
            if tab == Tab::Notifs {
                crate::notifs::seen();
            }
            render();
        }
        Some(Hit::Update) => {
            crate::update::install();
            render_island_frame();
        }
        Some(Hit::Settings) => {
            let tab = UI.with(|u| u.borrow().tab);
            if tab == Tab::Football {
                settings_win::open_page(6);
            } else if tab == Tab::Calendar {
                settings_win::open_page(3);
            } else {
                settings_win::open();
            }
        }
        Some(Hit::TimerStart(min)) => {
            extras::timer_start(min);
            unsafe {
                SetTimer(Some(state::overlay()), T_TIMER, 1000, None);
            }
            render();
        }
        Some(Hit::TimerToggle) => {
            extras::timer_toggle();
            unsafe {
                SetTimer(Some(state::overlay()), T_TIMER, 1000, None);
            }
            render();
        }
        Some(Hit::TimerReset) => {
            extras::timer_reset();
            // a mode with a timer ends with it
            if crate::modes::active().is_some_and(|i| crate::modes::MINUTES[i] > 0) {
                crate::modes::end();
            }
            render();
        }
        Some(Hit::TimerAdd(min)) => {
            extras::timer_add(min);
            render();
        }
        Some(Hit::FocusDial) => {
            set_focus(((frac - 0.02) / 0.96).clamp(0.0, 1.0));
            render();
        }
        Some(Hit::CalView(month)) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.cal_month = month;
                u.list_scroll = 0;
            });
            render();
        }
        Some(Hit::CalAdd) => neo::open_url("https://calendar.google.com/calendar/r/eventedit"),
        // once something is picked (or with Ctrl), a click picks instead of opening
        Some(Hit::ShelfOpen(i)) if unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 || !crate::shelf::selected().is_empty() => {
            crate::shelf::toggle_select(i);
            render();
        }
        Some(Hit::ShelfOpen(i)) => crate::shelf::open(i),
        Some(Hit::ShelfSel(i)) => {
            crate::shelf::toggle_select(i);
            render();
        }
        Some(Hit::ShelfSelAll) => {
            if crate::shelf::selected().len() == crate::shelf::all().len() {
                crate::shelf::select_none();
            } else {
                crate::shelf::select_all();
            }
            render();
        }
        Some(Hit::ShelfSelNone) => {
            crate::shelf::select_none();
            render();
        }
        Some(Hit::ShelfMove | Hit::ShelfCopy) => {
            let mv = matches!(hit, Some(Hit::ShelfMove));
            let files = crate::shelf::targets();
            if let Some(dir) = crate::shelf::transfer(h, &files, mv) {
                let n = files.len();
                let place = crate::shelf::name(&dir);
                let msg = raw(&format!("{} · {place}", crate::i18n::t(&if mv { format!("{n} dosya taşındı") } else { format!("{n} dosya kopyalandı") })));
                UI.with(|u| u.borrow_mut().notice = Some((msg, Instant::now())));
            }
            render();
        }
        Some(Hit::ShelfRemoveSel) => {
            crate::shelf::remove_selected();
            render();
        }
        Some(Hit::ShelfReveal(i)) => crate::shelf::reveal(i),
        Some(Hit::ShelfDel(i)) => {
            crate::shelf::remove(i);
            render();
        }
        Some(Hit::ShelfClear) => {
            crate::shelf::select_none();
            crate::shelf::clear();
            render();
        }
        Some(Hit::ShelfShareAll) => shelf_share(h, &crate::shelf::targets()),
        Some(Hit::ShelfDragAll) => {}
        // a click on the shelf's empty space lets go of the picked files
        Some(Hit::ShelfArea) => {
            crate::shelf::select_none();
            render();
        }
        Some(Hit::ShelfAuto) => {
            crate::shelf::set_auto(!crate::shelf::auto());
            render();
        }
        Some(Hit::ModeSel(i)) => {
            crate::modes::select(i);
            render();
        }
        Some(Hit::ModeSwitch(bit)) => {
            crate::modes::toggle(crate::modes::selected(), bit);
            render();
        }
        Some(Hit::ModeStart) => {
            crate::modes::start(crate::modes::selected());
            unsafe {
                SetTimer(Some(state::overlay()), T_TIMER, 1000, None);
            }
            render();
        }
        Some(Hit::ModeEnd) => {
            crate::modes::end();
            render();
        }
        Some(Hit::HomeClock(on)) => {
            state::set_reg_dword(state::KEY, w!("HomeClock"), on as u32);
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.tab = Tab::Home;
                u.clock_edit = false;
            });
            render();
        }
        Some(Hit::ClockEdit(on)) => {
            UI.with(|u| u.borrow_mut().clock_edit = on);
            render();
        }
        Some(Hit::ClockFont(k)) => {
            state::set_reg_dword(state::KEY, w!("ClockFont"), k as u32);
            render();
        }
        Some(Hit::ClockColor(k)) => {
            state::set_reg_dword(state::KEY, w!("ClockColor"), k as u32);
            render();
        }
        Some(Hit::ClockSize) => {
            neo::set_clock_size(((frac - 0.02) / 0.96).clamp(0.0, 1.0));
            render();
        }
        Some(Hit::QuickAdd) => {
            // to Yapılacaklar, and the box opens over its "add" row
            input::close();
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.tab = Tab::Todo;
                u.list_scroll = 0;
                u.todo_draft = None;
            });
            render();
            open_input(Purpose::Todo);
        }
        Some(Hit::Copy(i)) => {
            let clip = extras::CLIPS.lock().unwrap().get(i).cloned();
            if let Some(t) = clip {
                extras::copy_clip(state::overlay(), &t);
                UI.with(|u| u.borrow_mut().copied_at = Some((0, Instant::now())));
                UI.with(|u| u.borrow_mut().list_scroll = 0);
                unsafe {
                    SetTimer(Some(state::overlay()), T_FLASH, 1300, None);
                }
            }
            render();
        }
        Some(Hit::NoteAdd) => open_input(Purpose::Note),
        Some(Hit::TodoAdd) => open_input(Purpose::Todo),
        Some(Hit::TodoPick(k)) => {
            todo_pick(k);
            render();
        }
        Some(Hit::TodoToggle(i)) => {
            crate::todo::toggle(i);
            render();
        }
        Some(Hit::TodoDel(i)) => {
            crate::todo::remove(i);
            render();
        }
        Some(Hit::WxSub(k)) => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.wx_sub = k;
                u.list_scroll = 0;
            });
            render();
        }
        Some(Hit::NoteDel(i)) => {
            extras::remove_note(i);
            render();
        }
        Some(Hit::Face) => {
            UI.with(|u| u.borrow_mut().wink_until = Some(Instant::now() + Duration::from_millis(700)));
            render_island_frame();
        }
        None => {}
    }
}

fn on_wheel(h: HWND, wp: WPARAM) {
    let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
    let list = h == state::island()
        && UI.with(|u| {
            let u = u.borrow();
            matches!(u.tab, Tab::Calendar | Tab::Clipboard | Tab::Notes | Tab::Football | Tab::Tools | Tab::Notifs | Tab::Home | Tab::Weather | Tab::Todo) && u.t >= 1.0
        });
    let music = h == state::island()
        && UI.with(|u| {
            let u = u.borrow();
            u.tab == Tab::Music && u.t >= 1.0
        });
    if music {
        // over the PC bar: speakers; anywhere else: the song's app
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let pc = UI.with(|u| {
            let u = u.borrow();
            let (x, y) = (pt.x - u.isl_origin.x, pt.y - u.isl_origin.y);
            u.hits.iter().any(|(r, k)| matches!(k, Hit::Vol(false) | Hit::Mute) && x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        });
        let has_app = audio::LEVELS.lock().unwrap().app.is_some();
        audio::nudge(!pc && has_app, if delta < 0 { -0.05 } else { 0.05 });
        return;
    }
    if list {
        UI.with(|u| {
            let mut u = u.borrow_mut();
            u.list_scroll = if delta < 0 { (u.list_scroll + 1).min(u.list_len) } else { u.list_scroll.saturating_sub(1) };
        });
        render_island_frame();
        return;
    }
    if h != state::island() || UI.with(|u| u.borrow().t) <= 0.0 {
        // only the closed island and the strip skip tracks; open tabs never do
        state::media_cmd(if delta < 0 { Cmd::Next } else { Cmd::Prev });
    }
}

// ---- menu -------------------------------------------------------------------

const ID_SETTINGS: usize = 1;
const ID_TOGGLE: usize = 10;
const ID_PREV: usize = 11;
const ID_NEXT: usize = 12;
const ID_MODE: usize = 20; // + 0, 1, 2
const ID_REFRESH: usize = 30;
const ID_EXIT: usize = 40;
const ID_UPDATE: usize = 50;

fn show_menu(h: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let set = state::settings();
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        if let crate::update::Status::Available(tag) = crate::update::status() {
            let label = format!("{} {tag}", crate::i18n::t("Güncelle:"));
            let _ = AppendMenuW(m, MF_STRING, ID_UPDATE, &windows::core::HSTRING::from(label));
        }
        let _ = AppendMenuW(m, MF_STRING, ID_SETTINGS, &windows::core::HSTRING::from(&*crate::i18n::t("Ayarlar…")));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_TOGGLE, &windows::core::HSTRING::from(&*crate::i18n::t("Oynat / Duraklat")));
        let _ = AppendMenuW(m, MF_STRING, ID_PREV, &windows::core::HSTRING::from(&*crate::i18n::t("Önceki parça")));
        let _ = AppendMenuW(m, MF_STRING, ID_NEXT, &windows::core::HSTRING::from(&*crate::i18n::t("Sonraki parça")));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 0), ID_MODE, &windows::core::HSTRING::from(&*crate::i18n::t("Yalnız görev çubuğu")));
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 1), ID_MODE + 1, &windows::core::HSTRING::from(&*crate::i18n::t("Yalnız üstte ada")));
        let _ = AppendMenuW(m, MF_STRING | check(set.mode == 2), ID_MODE + 2, &windows::core::HSTRING::from(&*crate::i18n::t("İkisi birden")));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, ID_REFRESH, &windows::core::HSTRING::from(&*crate::i18n::t("Pilleri şimdi yenile")));
        let _ = AppendMenuW(m, MF_STRING, ID_EXIT, &windows::core::HSTRING::from(&*crate::i18n::t("Çıkış")));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(h);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, h, None).0 as usize;
        let _ = DestroyMenu(m);

        match cmd {
            ID_SETTINGS => settings_win::open(),
            ID_UPDATE => crate::update::install(),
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

/// Called after settings change anywhere.
pub fn apply_settings() {
    let h = state::overlay();
    // while the settings preview holds the island open, show the change there
    let keep = pinned();
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.t = if keep { 1.0 } else { 0.0 };
        u.target = u.t;
        u.isl_hover = None;
        u.strip_hover = None;
    });
    unsafe {
        let _ = KillTimer(Some(h), T_ANIM);
        let _ = KillTimer(Some(h), T_PROGRESS);
        let _ = KillTimer(Some(h), T_MARQUEE);
    }
    check_game();
    render();
    settings_win::refresh();
}

// ---- window -----------------------------------------------------------------

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        state::WM_APP_UPDATE => {
            if wp.0 == 1 {
                // Claude Code's status line reported its limits
                crate::usage::refresh_limits();
            }
            let pv = PREVIEW_FB.lock().unwrap().take();
            if let Some(pg) = pv {
                let sub = UI.with(|u| u.borrow().fb_sub);
                fb_go(pg, sub);
            }
            let came = crate::shelf::take_arrived();
            if !came.is_empty() {
                let msg = if came.len() == 1 { raw(&format!("{} · {}", crate::i18n::t("Rafa geldi"), crate::shelf::name(&came[0]))) } else { format!("{} dosya rafa geldi", came.len()) };
                UI.with(|u| u.borrow_mut().notice = Some((msg, Instant::now())));
            }
            on_update(state::overlay());
            render();
            settings_win::refresh();
        }
        // Cam: a fresh copy of the screen under the island
        // a new copy of the screen; while the island moves its next frame
        // picks it up anyway
        state::WM_APP_PERMIT => {
            if crate::permit::first().is_some() && !state::paused() {
                // open and stay open while the prompt waits
                UI.with(|u| u.borrow_mut().pin_until = Some(Instant::now() + Duration::from_secs(crate::permit::WAIT_SECS)));
                open_island(Tab::Claude);
            } else {
                render();
            }
        }
        state::WM_APP_GLASS => {
            crate::glass::glass_handled();
            if !UI.with(|u| u.borrow().anim_last.is_some()) {
                render_island_frame();
            }
        }
        // the text box closed
        state::WM_APP_GEMINI => {
            maybe_collapse();
            render();
        }
        state::WM_APP_AUDIO => {
            if UI.with(|u| u.borrow().t > 0.0) {
                render_island_frame();
            }
        }
        state::WM_APP_SYS => {
            if UI.with(|u| u.borrow().tab == Tab::System) {
                render_island_frame();
            }
        }
        state::WM_APP_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => settings_win::open(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(h),
            _ => {}
        },
        state::WM_APP_OPEN => settings_win::open(),
        state::WM_APP_QUIT => {
            let _ = DestroyWindow(state::overlay());
        }
        WM_HOTKEY => {
            if let Some((_, _, act)) = HOTKEY_TOOLS.iter().find(|t| t.0 == wp.0 as i32) {
                tool(*act, true);
            }
        }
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
                check_game();
                crate::todo::check_due();
                if !state::paused() {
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
            }
            T_ANIM => anim_tick(h),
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
            T_GHOST => {
                render_island_frame();
                if ghost_opacity().1 {
                } else {
                    let _ = KillTimer(Some(h), T_GHOST);
                }
            }

            T_BLINK => {
                if UI.with(|u| u.borrow().isl_vis) {
                    // now and then a little gesture instead of a blink
                    // TEPE_GESTURE=0..10 repeats one of them (testing)
                    let forced = std::env::var("TEPE_GESTURE").ok().and_then(|v| v.parse::<usize>().ok());
                    let gesture = forced.is_some() || (state::settings().gestures && rand(100) < 30);
                    UI.with(|u| {
                        let mut u = u.borrow_mut();
                        if gesture && u.gesture.is_none() {
                            let pick = forced.unwrap_or_else(|| rand(GESTURES.len())).min(GESTURES.len() - 1);
                            u.gesture = Some((GESTURES[pick], Instant::now()));
                        } else {
                            u.blink_until = Some(Instant::now() + Duration::from_millis(140));
                        }
                    });
                    render_island_frame();
                }
            }
            T_POLL => poll_cursor(),
            T_TIMER => {
                if extras::timer_finished() {
                    let _ = KillTimer(Some(h), T_TIMER);
                    crate::modes::end();
                    tray::balloon(h, "Süre doldu", "Odak süren bitti, biraz mola ver.");
                    crate::notifs::push(crate::notifs::Icon::Timer, "Süre doldu", "Odak süren bitti, biraz mola ver.", None);
                } else if !extras::TIMER.lock().unwrap().running() && !tools::ticking() {
                    let _ = KillTimer(Some(h), T_TIMER);
                }
                render();
            }
            T_FLASH => {
                let _ = KillTimer(Some(h), T_FLASH);
                render_island_frame();
            }
            T_TABS => {
                let tab_done = UI.with(|u| u.borrow().tab_at.is_none_or(|t| t.elapsed().as_secs_f32() >= TAB_ANIM_SECS));
                if tab_done {
                    UI.with(|u| u.borrow_mut().tab_at = None);
                }
                render_island_frame();
                let all_done = UI.with(|u| {
                    let mut u = u.borrow_mut();
                    // a lens or knob that was not drawn lately (island closed, tab
                    // switched, slider gone) has stopped, whatever it was doing
                    let recent = |t: Option<Instant>| t.is_some_and(|t| t.elapsed().as_secs_f32() < 0.1);
                    if u.tab_lens_moving && !recent(u.tab_lens_t) {
                        u.tab_lens_moving = false;
                    }
                    if u.slider_moving && !recent(u.slider_t) {
                        u.slider_moving = false;
                        u.slider_press = Spring::default();
                        u.slider_t = None;
                    }
                    u.tab_at.is_none() && !u.tab_lens_moving && !u.slider_moving
                }) && !motion::live();
                if all_done {
                    let _ = KillTimer(Some(h), T_TABS);
                }
            }
            T_GOAL => {
                let done = crate::football::GOAL_FX.lock().unwrap().as_ref().is_none_or(|g| g.at.elapsed().as_secs_f32() >= crate::football::GOAL_FX_SECS);
                if done {
                    let _ = KillTimer(Some(h), T_GOAL);
                    *crate::football::GOAL_FX.lock().unwrap() = None;
                    render();
                } else {
                    render_island_frame();
                }
            }
            _ => {}
        },
        WM_MOUSEMOVE => {
            if pick_box_move(lp) {
            } else if shelf_drag(h, wp, lp) {
            } else if !drag_move(h, lp) {
                on_hover(h);
                if h == state::island() {
                    // buttons swell under the cursor: redraw when it moves onto another
                    let pt = lp_point(lp);
                    motion::set_mouse(Some(pt));
                    let under = UI.with(|u| u.borrow().hits.iter().rev().find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom).map(|f| f.0));
                    if motion::hover_changed(under) {
                        render_island_frame();
                    }
                }
            }
        }
        WM_LBUTTONDOWN => {
            if h == state::island() {
                motion::set_press(Some(lp_point(lp)));
                render_island_frame();
            }
            drag_start(h, lp)
        }
        WM_LBUTTONUP if pick_box_end(h, lp) => {}
        WM_LBUTTONUP if drag_end(h, lp) => {}
        // the island's leave comes from poll_cursor
        WM_MOUSELEAVE if h != state::island() => on_leave(h),
        WM_LBUTTONUP => {
            if UI.with(|u| u.borrow_mut().shelf_press.take()).is_some() {
                let _ = ReleaseCapture();
            }
            // the button-up that ends a drag out of the shelf is not a click
            if UI.with(|u| u.borrow_mut().dragged_out.take()).is_none_or(|t| t.elapsed() > Duration::from_millis(400)) {
                on_click(h, lp);
            }
        }
        WM_MBUTTONUP => state::media_cmd(Cmd::Next),
        WM_CLIPBOARDUPDATE => {
            extras::on_clipboard(h);
            if UI.with(|u| u.borrow().tab == Tab::Clipboard) {
                render_island_frame();
            }
        }
        WM_MOUSEWHEEL => on_wheel(h, wp),
        WM_RBUTTONUP => show_menu(h),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if h == state::overlay() {
                tray::refresh_icon(h);
                render();
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DROPFILES if h == state::island() => {
            let files = crate::shelf::dropped(HDROP(wp.0 as *mut _));
            shelve(files);
        }
        state::WM_APP_ANIM => {
            if ANIM_CHAIN.load(Ordering::Relaxed) {
                anim_step(h);
            }
        }
        state::WM_APP_DRAG => match wp.0 {
            // files came over the island: open on Raf and hold it open
            1 => {
                UI.with(|u| {
                    let mut u = u.borrow_mut();
                    u.drag_in = true;
                    u.drag_probe = false;
                    u.ghost = None;
                    u.tab = Tab::Tray;
                });
                set_clickthru(false);
                on_hover(state::island());
                render();
            }
            0 => UI.with(|u| u.borrow_mut().drag_in = false),
            _ => {
                let files = std::mem::take(&mut *crate::shelf::DROPPED.lock().unwrap());
                UI.with(|u| {
                    let mut u = u.borrow_mut();
                    u.drag_in = false;
                    // stays open a moment to show what landed
                    u.pin_until = Some(Instant::now() + Duration::from_secs(3));
                });
                shelve(files);
            }
        },
        WM_DESTROY => {
            if h == state::overlay() {
                crate::modes::end();
                tray::remove(h);
                crate::taskbar::restore_shell();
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
    check_game();
    // what is behind the glass just changed
    crate::glass::kick();
    // clicking the taskbar lifts it above us; lift ourselves back
    raise();
}

pub fn run() {
    unsafe {
        let class = w!("TepeWindow");
        // one instance only; starting it again opens the settings
        // run from Downloads or a USB stick: install, then hand over
        if crate::install::self_install() {
            return;
        }
        let _guard = CreateMutexW(None, true, w!("Local\\TepeSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(class, w!("Tepe")) {
                let _ = PostMessageW(Some(other), state::WM_APP_OPEN, WPARAM(0), LPARAM(0));
            }
            return;
        }
        // started from inside a packaged app (its registry and AppData are a
        // private copy): run the normal Tepe instead, through the logon task
        if (state::in_package() || state::redirected()) && std::env::var_os("TEPE_NO_INSTALL").is_none() && state::run_task() {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = EPOCH.set(Instant::now());
        crate::crash::install();
        state::migrate();
        state::import_pending();
        state::pull_package_copies();
        // only the installed copy points Claude's hooks at itself
        if std::env::current_exe().ok().zip(crate::install::install_dir()).is_some_and(|(exe, dir)| exe.starts_with(dir)) {
            claude::refresh_hook_path();
        }
        // the exe may have moved: keep the start-with-Windows entry pointing at it
        // (on a thread: schtasks takes a moment)
        // (only an installed copy: a build run from elsewhere must not take
        // the logon task over from it)
        let installed = std::env::current_exe().ok().zip(crate::install::install_dir()).is_some_and(|(exe, dir)| exe.starts_with(dir));
        if state::autostart_enabled() && installed {
            std::thread::spawn(|| state::set_autostart(true));
        }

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
        let Ok(h) = make(w!("Tepe")) else { return };
        let Ok(hi) = make(w!("Tepe Ada")) else { return };
        state::OVERLAY.store(h.0 as isize, Ordering::Relaxed);
        state::ISLAND.store(hi.0 as isize, Ordering::Relaxed);
        // files can be dropped on the island: they go on the shelf (Raf)
        crate::shelf::init(hi);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        tray::add(h);
        let _ = state::MEDIA_TX.set(media::spawn());
        let _ = state::BATT_TX.set(battery::spawn());
        sysmon::spawn();
        state::forget_gemini_key();
        extras::spawn_calendar();
        audio::spawn();
        crate::football::spawn();
        crate::taskbar::init();
        crate::usage::spawn();
        crate::http::when_online(lyrics::retry);
        crate::permit::serve(|| {
            let _ = PostMessageW(Some(state::overlay()), state::WM_APP_PERMIT, WPARAM(0), LPARAM(0));
        });
        extras::spawn_weather();
        crate::update::spawn();
        extras::watch_clipboard(h);
        for (id, key, _) in HOTKEY_TOOLS {
            let _ = RegisterHotKey(Some(h), id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key as u32);
        }

        // TEPE_PREVIEW=home|music|claude|gemini|system|devices starts with the
        // island open, for screenshots and testing without a mouse
        if let Ok(p) = std::env::var("TEPE_PREVIEW") {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.t = 1.0;
                u.target = 1.0;
                u.pin_until = Some(Instant::now() + Duration::from_secs(3600));
                u.tab = match p.as_str() {
                    "music" => Tab::Music,
                    "claude" => Tab::Claude,
                    "system" => Tab::System,
                    "timer" => Tab::Timer,
                    "calendar" => Tab::Calendar,
                    "clipboard" => Tab::Clipboard,
                    "notes" => Tab::Notes,
                    "tools" | "tools2" | "mixer" | "games" | "ai" => Tab::Tools,
                    "football" | "match" | "team" | "lineup" => Tab::Football,
                    "notifs" => Tab::Notifs,
                    "weather" | "weather2" => Tab::Weather,
                    "todo" => Tab::Todo,
                    "tray" => Tab::Tray,
                    "modes" => Tab::Modes,
                    "devices" => Tab::Devices,
                    _ => Tab::Home,
                };
                u.list_scroll = (p == "tools2") as usize;
                u.tool_view = match p.as_str() {
                    "mixer" => 1,
                    "games" => 2,
                    "ai" => 3,
                    _ => 0,
                };
                u.fb_sub = (p == "lineup") as u8;
                u.wx_sub = (p == "weather2") as u8;
            });
            match p.as_str() {
                "mixer" => audio::WANT_MIX.store(true, Ordering::Relaxed),
                "games" => crate::games::scan(),
                // the first finished (else first) match of the list, and its home side
                "match" | "team" | "lineup" => {
                    let team = p == "team";
                    let page = move |m: &crate::football::Match| if team { FbPage::Team(m.home_id.clone(), m.home.clone()) } else { FbPage::Match(m.id.clone()) };
                    std::thread::spawn(move || {
                        use crate::football::*;
                        let m = loop {
                            if let Some(ms) = MATCHES.lock().unwrap().as_ref() {
                                break ms.iter().find(|m| m.phase == Phase::Done).or(ms.first()).cloned();
                            }
                            std::thread::sleep(Duration::from_millis(300));
                        };
                        if let Some(m) = m {
                            *PREVIEW_FB.lock().unwrap() = Some(page(&m));
                            state::post(state::WM_APP_UPDATE);
                        }
                    });
                }
                _ => {}
            }
        }
        // TEPE_GOAL=1 plays the goal animation (testing)
        // (TEPE_GOAL=<home id>,<away id> also shows those crests)
        if let Ok(ids) = std::env::var("TEPE_GOAL") {
            let (hid, aid) = ids.split_once(',').unwrap_or(("", ""));
            crate::football::logo(hid);
            crate::football::logo(aid);
            *crate::football::GOAL_FX.lock().unwrap() = Some(crate::football::GoalFx {
                home: "AEK".into(),
                away: "GS".into(),
                home_id: hid.into(),
                away_id: aid.into(),
                hs: 0,
                aws: 1,
                home_scored: false,
                at: Instant::now() + Duration::from_secs(3),
            });
        }
        SetTimer(Some(h), T_LAYOUT, 2000, None);
        SetTimer(Some(h), T_BLINK, 3700, None);
        SetTimer(Some(h), T_POLL, 30, None);
        let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        check_game();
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
