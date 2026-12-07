//! Tepe's own taskbar, in place of Windows' one (Ayarlar › Görünüm).
//!
//! Three floating pills along the bottom: the strip's music and batteries on
//! the left (drawn by the strip window that sits on top), Start, search and
//! the apps in the middle, and the quick settings and clock on the right.
//! Windows' taskbar is only hidden, never changed, and comes back when this
//! is turned off, when Tepe quits and if it crashes.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, MIB_IF_ROW2};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Controls::IImageList;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::{Align, Canvas, Font};
use crate::state::{self, Cover};

/// Width of the strip drawn over the left pill (0: none). Set by the strip.
pub static STRIP_W: AtomicI32 = AtomicI32::new(0);
/// Windows' taskbar we hid, so it can come back from anywhere (even a crash).
static HIDDEN_TRAY: AtomicIsize = AtomicIsize::new(0);

const ORANGE: u32 = 0xFF9A3C;
const WHITE: u32 = 0xFFFFFF;
const T_TICK: usize = 1;
const T_SOON: usize = 2;
/// steps of opening Windows' hidden icons: Win+B, then Enter
const T_PEEK_B: usize = 3;
const T_PEEK_ENTER: usize = 4;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy, PartialEq, Hash)]
enum BHit {
    Start,
    Search,
    App(usize),
    Peek,
    Quick,
    Clock,
    Desktop,
}

struct App {
    /// lowercase exe path (or the shortcut's path when it has no exe)
    key: String,
    /// what to start: the exe or the pinned shortcut
    launch: String,
    pinned: bool,
    /// its windows, most recently used first
    wins: Vec<isize>,
    icon: Option<Arc<Cover>>,
}

struct Bar {
    hwnd: HWND,
    on: bool,
    apps: Vec<App>,
    pins: Vec<(String, String)>,
    pins_at: Option<Instant>,
    /// running apps that are not pinned, in the order they first showed up
    order: Vec<String>,
    icons: HashMap<String, Option<Arc<Cover>>>,
    hits: Vec<(RECT, BHit)>,
    hover: Option<BHit>,
    active: Option<String>,
    peek_until: Option<Instant>,
    sig: u64,
    net: (bool, bool),
    net_at: Option<Instant>,
    fonts: Option<(u32, Fonts)>,
}

struct Fonts {
    icon: Font,
    clock: Font,
    small: Font,
}

thread_local! {
    static BAR: RefCell<Bar> = RefCell::new(Bar {
        hwnd: HWND::default(),
        on: false,
        apps: Vec::new(),
        pins: Vec::new(),
        pins_at: None,
        order: Vec::new(),
        icons: HashMap::new(),
        hits: Vec::new(),
        hover: None,
        active: None,
        peek_until: None,
        sig: 0,
        net: (true, true),
        net_at: None,
        fonts: None,
    });
}

// ---- lifecycle --------------------------------------------------------------------

pub fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("TepeTaskbar");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(h) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("Tepe Görev Çubuğu"),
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
        BAR.with(|b| b.borrow_mut().hwnd = h);
        SetTimer(Some(h), T_TICK, 1000, None);
        // follow the active window and windows coming and going right away
        for (a, z) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE)] {
            SetWinEventHook(a, z, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
    }
    tick();
}

/// Brings Windows' taskbar back. Safe from any thread.
pub fn restore_shell() {
    let h = HIDDEN_TRAY.swap(0, Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = ShowWindow(HWND(h as *mut _), SW_SHOWNA);
        }
    }
}

/// Keeps the bar right under the strip, so the strip draws on its left pill.
pub fn restack() {
    let (h, on) = BAR.with(|b| (b.borrow().hwnd, b.borrow().on));
    if !on {
        return;
    }
    unsafe {
        let strip = state::overlay();
        let after = if IsWindowVisible(strip).as_bool() { strip } else { HWND_TOPMOST };
        let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if (ev == EVENT_OBJECT_DESTROY || ev == EVENT_OBJECT_SHOW || ev == EVENT_OBJECT_HIDE) && (obj != OBJID_WINDOW.0 || child != 0 || h.is_invalid()) {
        return;
    }
    let bar = BAR.with(|b| if b.borrow().on { Some(b.borrow().hwnd) } else { None });
    if let Some(bh) = bar {
        SetTimer(Some(bh), T_SOON, 120, None);
    }
}

/// The Windows taskbar on the screen the bar uses.
fn shell_tray(mon: &RECT) -> Option<HWND> {
    unsafe {
        let main = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        let mut r = RECT::default();
        if GetWindowRect(main, &mut r).is_ok() && r.left >= mon.left && r.right <= mon.right && r.top >= mon.top && r.bottom <= mon.bottom {
            return Some(main);
        }
        let mut prev: Option<HWND> = None;
        while let Ok(w2) = FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
            if GetWindowRect(w2, &mut r).is_ok() && r.left >= mon.left && r.right <= mon.right && r.top >= mon.top && r.bottom <= mon.bottom {
                return Some(w2);
            }
            prev = Some(w2);
        }
        Some(main)
    }
}

fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]).to_lowercase())
    }
}

fn exe_of(h: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    exe_of_pid(pid)
}

fn stem(path: &str) -> &str {
    let f = path.rsplit('\\').next().unwrap_or(path);
    f.strip_suffix(".exe").unwrap_or(f)
}

/// The Start menu, search or another piece of the shell is up.
fn shell_popup() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    exe_of(fg).is_some_and(|e| {
        let s = stem(&e);
        matches!(s, "startmenuexperiencehost" | "searchhost" | "shellexperiencehost" | "shellhost" | "searchapp")
    })
}

/// Windows' hidden icons panel is showing.
fn overflow_open() -> bool {
    unsafe {
        [w!("TopLevelWindowForOverflowXamlIsland"), w!("NotifyIconOverflowWindow")]
            .into_iter()
            .any(|c| FindWindowW(c, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool()))
    }
}

/// A full-screen window (game, video) covers the screen.
fn fullscreen(mon: &RECT) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let c = String::from_utf16_lossy(&cls[..n]);
        if c == "Progman" || c == "WorkerW" {
            return false;
        }
        let mut r = RECT::default();
        GetWindowRect(fg, &mut r).is_ok() && r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom
    }
}

pub fn tick() {
    let set = state::settings();
    let want = set.custom_bar && !state::paused();
    let (h, on) = BAR.with(|b| (b.borrow().hwnd, b.borrow().on));
    if h.is_invalid() {
        return;
    }
    if !want {
        if on {
            crate::audio::WANT_BAR.store(false, Ordering::Relaxed);
            BAR.with(|b| b.borrow_mut().on = false);
            restore_shell();
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            state::post(state::WM_APP_UPDATE);
        }
        return;
    }
    let Some((tb, mon, dpi)) = crate::overlay::bar_env() else { return };
    crate::audio::WANT_BAR.store(true, Ordering::Relaxed);
    if !on {
        BAR.with(|b| b.borrow_mut().on = true);
        state::post(state::WM_APP_UPDATE);
    }
    // the hidden icons are open on Windows' taskbar: keep it up until they close
    let peek = BAR.with(|b| {
        let mut b = b.borrow_mut();
        let Some(until) = b.peek_until else { return false };
        let started = until - Duration::from_secs(60);
        let done = Instant::now() >= until || (started.elapsed() > Duration::from_secs(2) && !overflow_open());
        if done {
            b.peek_until = None;
        }
        !done
    });
    if let Some(tray) = shell_tray(&mon) {
        unsafe {
            if peek {
                let _ = ShowWindow(tray, SW_SHOWNA);
            } else if IsWindowVisible(tray).as_bool() && !shell_popup() {
                let _ = ShowWindow(tray, SW_HIDE);
                HIDDEN_TRAY.store(tray.0 as isize, Ordering::Relaxed);
            }
        }
    }
    if peek || fullscreen(&mon) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        BAR.with(|b| b.borrow_mut().sig = 0);
        return;
    }
    scan();
    render(&tb, dpi, false);
}

// ---- apps -----------------------------------------------------------------------------

fn pinned_dir() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar"),
    )
}

/// The pinned shortcuts: (exe or shortcut key, shortcut path), oldest pin first.
fn read_pins() -> Vec<(String, String)> {
    let Some(dir) = pinned_dir() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .map(|e| (e.metadata().and_then(|m| m.created()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|(_, p)| {
            let lnk = p.to_string_lossy().to_string();
            let target = link_target(&lnk).filter(|t| t.ends_with(".exe")).unwrap_or_else(|| lnk.to_lowercase());
            (target, lnk)
        })
        .collect()
}

fn link_target(lnk: &str) -> Option<String> {
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        let mut fd = WIN32_FIND_DATAW::default();
        sl.GetPath(&mut buf, &mut fd, 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n]).to_lowercase())
    }
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    (*(lp.0 as *mut Vec<HWND>)).push(h);
    true.into()
}

fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let app = ex & WS_EX_APPWINDOW.0 != 0;
        if !app && (ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0) {
            return false;
        }
        if !app && GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
            return false;
        }
        true
    }
}

/// Store apps live inside ApplicationFrameHost: the real app is a child window.
fn real_exe(h: HWND) -> Option<String> {
    let exe = exe_of(h)?;
    if stem(&exe) != "applicationframehost" {
        return Some(exe);
    }
    let mut kids: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(collect), LPARAM(&mut kids as *mut _ as isize));
    }
    kids.into_iter().filter_map(exe_of).find(|e| stem(e) != "applicationframehost").or(Some(exe))
}

fn scan() {
    let need_pins = BAR.with(|b| b.borrow().pins_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30)));
    if need_pins {
        let pins = read_pins();
        BAR.with(|b| {
            let mut b = b.borrow_mut();
            b.pins = pins;
            b.pins_at = Some(Instant::now());
        });
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
    }
    let me = unsafe { GetCurrentProcessId() };
    let mut running: Vec<(String, isize)> = Vec::new();
    for h in all {
        if !is_app_window(h) {
            continue;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
        if pid == me {
            continue;
        }
        let Some(exe) = real_exe(h) else { continue };
        if matches!(stem(&exe), "textinputhost" | "shellexperiencehost" | "startmenuexperiencehost" | "searchhost" | "lockapp") {
            continue;
        }
        running.push((exe, h.0 as isize));
    }
    let fg = unsafe { GetForegroundWindow() };
    let fg_root = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
    let active = running.iter().find(|(_, w)| *w == fg.0 as isize || *w == fg_root.0 as isize).map(|(e, _)| e.clone());

    BAR.with(|b| {
        let mut b = b.borrow_mut();
        let mut apps: Vec<App> = b
            .pins
            .iter()
            .map(|(k, l)| App { key: k.clone(), launch: l.clone(), pinned: true, wins: Vec::new(), icon: None })
            .collect();
        // keep the order apps showed up in; forget closed ones
        let keys: Vec<String> = running.iter().map(|(e, _)| e.clone()).collect();
        b.order.retain(|k| keys.contains(k));
        for k in &keys {
            if !b.order.contains(k) && !apps.iter().any(|a| same_app(a, k)) {
                b.order.push(k.clone());
            }
        }
        for k in b.order.clone() {
            apps.push(App { key: k.clone(), launch: k.clone(), pinned: false, wins: Vec::new(), icon: None });
        }
        for (e, w) in &running {
            if let Some(a) = apps.iter_mut().find(|a| same_app(a, e)) {
                a.wins.push(*w);
            }
        }
        for a in apps.iter_mut() {
            let src = if a.pinned { a.launch.clone() } else { a.key.clone() };
            let first = a.wins.first().copied();
            let icon = b.icons.entry(a.key.clone()).or_insert_with(|| load_icon(&src, first)).clone();
            a.icon = icon;
        }
        // a cached icon that came back empty: try again from a window later
        let empty: Vec<String> = b.icons.iter().filter(|(_, v)| v.is_none()).map(|(k, _)| k.clone()).collect();
        if b.icons.len() > 200 {
            for k in empty {
                b.icons.remove(&k);
            }
        }
        b.apps = apps;
        b.active = active;
    });
}

/// A running exe belongs to this app: same exe, or a pin named after it
/// (Discord's shortcut starts Update.exe, the window is Discord.exe).
fn same_app(a: &App, exe: &str) -> bool {
    if a.key == exe {
        return true;
    }
    if !a.pinned {
        return false;
    }
    let lnk = a.launch.rsplit('\\').next().unwrap_or(&a.launch).to_lowercase();
    let lnk = lnk.strip_suffix(".lnk").unwrap_or(&lnk);
    let s = stem(exe);
    s.len() >= 3 && (lnk == s || lnk.replace(' ', "") == s)
}

// ---- icons ------------------------------------------------------------------------------

fn load_icon(path: &str, win: Option<isize>) -> Option<Arc<Cover>> {
    unsafe {
        let mut hicon: Option<HICON> = None;
        let mut fi = SHFILEINFOW::default();
        let idx = SHGetFileInfoW(
            &HSTRING::from(path),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut fi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        );
        if idx != 0 {
            if let Ok(il) = SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32) {
                hicon = il.GetIcon(fi.iIcon, 1).ok();
            }
        }
        if hicon.is_none() {
            if let Some(w) = win {
                let h = HWND(w as *mut _);
                let mut r = 0usize;
                let _ = SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut r));
                if r == 0 {
                    r = GetClassLongPtrW(h, GCLP_HICON);
                }
                if r != 0 {
                    // owned by the window: copy before using
                    hicon = CopyIcon(HICON(r as *mut _)).ok();
                }
            }
        }
        let h = hicon?;
        let c = icon_cover(h);
        let _ = DestroyIcon(h);
        c.map(Arc::new)
    }
}

/// An icon as premultiplied pixels the canvas can draw.
fn icon_cover(h: HICON) -> Option<Cover> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(h, &mut ii).ok()?;
        let free = |ii: &ICONINFO| {
            let _ = DeleteObject(ii.hbmColor.into());
            let _ = DeleteObject(ii.hbmMask.into());
        };
        if ii.hbmColor.is_invalid() {
            free(&ii);
            return None;
        }
        let mut bm = BITMAP::default();
        GetObjectW(ii.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, hgt) = (bm.bmWidth.max(1), bm.bmHeight.max(1));
        let read = |hb: HBITMAP| -> Vec<u32> {
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -hgt,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut px = vec![0u32; (w * hgt) as usize];
            let dc = GetDC(None);
            GetDIBits(dc, hb, 0, hgt as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            px
        };
        let mut px = read(ii.hbmColor);
        if px.iter().all(|p| p >> 24 == 0) {
            // an old icon without alpha: the mask says what is see-through
            let mask = read(ii.hbmMask);
            for (p, m) in px.iter_mut().zip(mask) {
                *p = if m & 0xFFFFFF == 0 { *p | 0xFF00_0000 } else { 0 };
            }
        }
        free(&ii);
        let n = w.max(hgt) as usize;
        let mut out = vec![0u32; n * n];
        for y in 0..hgt as usize {
            for x in 0..w as usize {
                let p = px[y * w as usize + x];
                let a = p >> 24;
                let pm = |sh: u32| (((p >> sh) & 255) * a / 255) << sh;
                out[y * n + x] = (a << 24) | pm(16) | pm(8) | pm(0);
            }
        }
        Some(Cover { n, px: out, accent: 0 })
    }
}

// ---- drawing ------------------------------------------------------------------------------

fn net_state() -> (bool, bool) {
    unsafe {
        let mut idx = 0u32;
        if GetBestInterface(0x0808_0808, &mut idx) != 0 {
            return (false, false);
        }
        let mut row = MIB_IF_ROW2 { InterfaceIndex: idx, ..Default::default() };
        if GetIfEntry2(&mut row).is_err() {
            return (true, false);
        }
        (true, row.Type == 71)
    }
}

/// (percent, charging) when the PC has a battery.
fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

fn render(tb: &RECT, dpi: u32, force: bool) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let (w, h) = (tb.right - tb.left, tb.bottom - tb.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let need_net = BAR.with(|b| b.borrow().net_at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)));
    if need_net {
        let n = net_state();
        BAR.with(|b| {
            let mut b = b.borrow_mut();
            b.net = n;
            b.net_at = Some(Instant::now());
        });
    }
    let lv = *crate::audio::LEVELS.lock().unwrap();
    let batt = battery();
    let t = unsafe { GetLocalTime() };
    let strip_w = STRIP_W.load(Ordering::Relaxed);

    // nothing changed since the last frame: keep it
    let sig = BAR.with(|b| {
        let b = b.borrow();
        let mut hs = DefaultHasher::new();
        (w, h, dpi, strip_w, t.wMinute, t.wDay, b.net, lv.muted, (lv.master * 4.0) as i32, batt, &b.active).hash(&mut hs);
        for a in &b.apps {
            (&a.key, a.wins.len(), a.icon.is_some()).hash(&mut hs);
        }
        b.hover.hash(&mut hs);
        hs.finish()
    });
    if !force && BAR.with(|b| b.borrow().sig) == sig {
        return;
    }

    let fonts_ok = BAR.with(|b| b.borrow().fonts.as_ref().is_some_and(|(d, _)| *d == dpi));
    if !fonts_ok {
        let text = w!("Segoe UI Variable Text");
        let f = Fonts { icon: Font::new(si(16), 400, w!("Segoe Fluent Icons")), clock: Font::new(si(12), 400, text), small: Font::new(si(11), 400, text) };
        BAR.with(|b| b.borrow_mut().fonts = Some((dpi, f)));
    }
    let Some(mut c) = Canvas::new(w, h) else { return };
    let mut hits: Vec<(RECT, BHit)> = Vec::new();
    BAR.with(|b| {
        let b = b.borrow();
        let f = &b.fonts.as_ref().unwrap().1;
        let pad = si(5);
        let ph = h - pad * 2;
        let pr = sf(12.0);
        let pill = |c: &mut Canvas, x: i32, pw: i32| {
            c.shadow(x as f32, pad as f32 + sf(1.0), pw as f32, ph as f32, pr, sf(6.0), 0.35);
            c.fill_rrect(x as f32, pad as f32, pw as f32, ph as f32, pr, 0x1C1C1E, 0.94);
            c.stroke_rrect(x as f32, pad as f32, pw as f32, ph as f32, pr, sf(1.0), WHITE, 0.07);
        };
        let hov = |k: BHit| b.hover == Some(k);

        // a solid bar: nothing behind it shows through
        c.fill_rrect(0.0, 0.0, w as f32, h as f32, 0.0, 0x0E0E10, 1.0);
        c.fill_rrect(0.0, 0.0, w as f32, sf(1.0), 0.0, WHITE, 0.06);
        // left: the strip (music, batteries) draws itself on top of this
        if strip_w > 0 {
            pill(&mut c, si(6), strip_w + si(10));
        }

        // middle: Start, search and the apps
        let cell = ph - si(4);
        let n = 2 + b.apps.len() as i32;
        let cw = n * cell + si(8);
        let cx = (w - cw) / 2;
        pill(&mut c, cx, cw);
        let cy = pad + si(2);
        let isz = (cell as f32 * 0.6) as i32;
        for i in 0..n {
            let x = cx + si(4) + i * cell;
            let k = match i {
                0 => BHit::Start,
                1 => BHit::Search,
                _ => BHit::App(i as usize - 2),
            };
            let app = if let BHit::App(j) = k { b.apps.get(j) } else { None };
            let active = app.is_some_and(|a| b.active.as_ref() == Some(&a.key));
            if active {
                c.fill_rrect(x as f32 + sf(2.0), cy as f32, (cell - si(4)) as f32, cell as f32, sf(9.0), ORANGE, 0.16);
                c.stroke_rrect(x as f32 + sf(2.0), cy as f32, (cell - si(4)) as f32, cell as f32, sf(9.0), sf(1.6), ORANGE, 0.95);
            } else if hov(k) {
                c.fill_rrect(x as f32 + sf(2.0), cy as f32, (cell - si(4)) as f32, cell as f32, sf(9.0), WHITE, 0.09);
            }
            let ix = x + (cell - isz) / 2;
            let iy = cy + (cell - isz) / 2;
            match k {
                BHit::Start => {
                    // Windows' four panes
                    let q = isz as f32 * 0.46;
                    let gap = isz as f32 * 0.08;
                    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        c.fill_rrect(ix as f32 + dx * (q + gap), iy as f32 + dy * (q + gap), q, q, sf(1.5), 0x4CC2FF, 1.0);
                    }
                }
                BHit::Search => c.text(x, cy, cell, cell, "\u{E721}", &f.icon, WHITE, 0.9, Align::Center),
                _ => {
                    let a = app.unwrap();
                    match &a.icon {
                        Some(ic) => c.image(ic, ix as f32, iy as f32, isz as f32, 0.0, 1.0),
                        None => c.text(x, cy, cell, cell, "\u{E737}", &f.icon, WHITE, 0.8, Align::Center),
                    }
                    if !a.wins.is_empty() && !active {
                        let dw = if a.wins.len() > 1 { sf(10.0) } else { sf(5.0) };
                        c.fill_rrect(x as f32 + (cell as f32 - dw) / 2.0, (cy + cell) as f32 - sf(4.0), dw, sf(3.0), sf(1.5), WHITE, 0.55);
                    }
                }
            }
            hits.push((RECT { left: x, top: 0, right: x + cell, bottom: h }, k));
        }

        // right: hidden icons, network, sound, battery, clock
        let clock_w = si(78);
        let qw = si(30);
        let batt_w = if batt.is_some() { si(52) } else { 0 };
        let rw = si(6) + qw + qw + qw + batt_w + clock_w + si(4);
        let rx = w - si(12) - rw;
        pill(&mut c, rx, rw);
        let mut x = rx + si(6);
        let ry = pad;
        let chevron_hot = hov(BHit::Peek);
        if chevron_hot {
            c.fill_rrect(x as f32, ry as f32 + sf(4.0), qw as f32, (ph - si(8)) as f32, sf(7.0), WHITE, 0.09);
        }
        c.text(x, ry, qw, ph, "\u{E70E}", &f.icon, WHITE, 0.75, Align::Center);
        hits.push((RECT { left: x, top: 0, right: x + qw, bottom: h }, BHit::Peek));
        x += qw;
        let quick_x = x;
        let qtot = qw * 2 + batt_w;
        if hov(BHit::Quick) {
            c.fill_rrect(quick_x as f32, ry as f32 + sf(4.0), qtot as f32, (ph - si(8)) as f32, sf(7.0), WHITE, 0.09);
        }
        let (up, wifi) = b.net;
        c.text(x, ry, qw, ph, if wifi || !up { "\u{E701}" } else { "\u{E839}" }, &f.icon, WHITE, if up { 0.95 } else { 0.35 }, Align::Center);
        x += qw;
        let vol = if lv.muted || lv.master <= 0.001 {
            "\u{E74F}"
        } else {
            ["\u{E993}", "\u{E994}", "\u{E995}"][((lv.master * 3.0) as usize).min(2)]
        };
        c.text(x, ry, qw, ph, vol, &f.icon, WHITE, 0.95, Align::Center);
        x += qw;
        if let Some((p, ch)) = batt {
            let lvl = (p as u32 / 10).min(10);
            let g = match (ch, lvl) {
                (false, 10) => '\u{E83F}',
                (true, 10) => '\u{E83E}',
                (false, l) => char::from_u32(0xE850 + l).unwrap_or('\u{E83F}'),
                (true, l) => char::from_u32(0xE85A + l).unwrap_or('\u{E83E}'),
            };
            c.text(x + si(2), ry, si(20), ph, &g.to_string(), &f.icon, if p <= 15 && !ch { 0xFF6B6B } else { WHITE }, 0.95, Align::Center);
            c.text(x + si(22), ry, batt_w - si(22), ph, &format!("%{p}"), &f.small, WHITE, 0.8, Align::Left);
            x += batt_w;
        }
        hits.push((RECT { left: quick_x, top: 0, right: x, bottom: h }, BHit::Quick));
        if hov(BHit::Clock) {
            c.fill_rrect(x as f32, ry as f32 + sf(4.0), clock_w as f32, (ph - si(8)) as f32, sf(7.0), WHITE, 0.09);
        }
        let lh = si(16);
        let y0 = (h - lh * 2) / 2;
        c.text(x, y0, clock_w - si(8), lh, &format!("{:02}:{:02}", t.wHour, t.wMinute), &f.clock, WHITE, 0.95, Align::Right);
        c.text(x, y0 + lh, clock_w - si(8), lh, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), &f.clock, WHITE, 0.75, Align::Right);
        hits.push((RECT { left: x, top: 0, right: x + clock_w, bottom: h }, BHit::Clock));
        // the last few pixels on the right: show the desktop, as in Windows
        c.fill_rrect((w - si(5)) as f32, (h / 3) as f32, sf(2.0), (h / 3) as f32, sf(1.0), WHITE, if hov(BHit::Desktop) { 0.5 } else { 0.0 });
        hits.push((RECT { left: w - si(8), top: 0, right: w, bottom: h }, BHit::Desktop));
    });
    let hw = BAR.with(|b| {
        let mut b = b.borrow_mut();
        b.hits = hits;
        b.sig = sig;
        b.hwnd
    });
    c.present(hw, tb.left, tb.top);
    unsafe {
        if !IsWindowVisible(hw).as_bool() {
            let _ = ShowWindow(hw, SW_SHOWNOACTIVATE);
        }
    }
    restack();
}

fn rerender() {
    if let Some((tb, _, dpi)) = crate::overlay::bar_env() {
        render(&tb, dpi, true);
    }
}

// ---- input ---------------------------------------------------------------------------------

pub fn keys(vks: &[VIRTUAL_KEY]) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    let mut seq: Vec<INPUT> = vks.iter().map(|&v| key(v, false)).collect();
    seq.extend(vks.iter().rev().map(|&v| key(v, true)));
    unsafe {
        SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
    }
}

fn hit_at(x: i32, y: i32) -> Option<BHit> {
    BAR.with(|b| b.borrow().hits.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(_, k)| *k))
}

fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        // a tap of Alt lets this process hand the focus over
        keys(&[VK_MENU]);
        let _ = SetForegroundWindow(h);
    }
}

fn launch(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn click(k: BHit) {
    match k {
        BHit::Start => keys(&[VK_LWIN]),
        BHit::Search => keys(&[VK_LWIN, VK_S]),
        BHit::Quick => keys(&[VK_LWIN, VK_A]),
        BHit::Clock => keys(&[VK_LWIN, VK_N]),
        BHit::Desktop => keys(&[VK_LWIN, VK_D]),
        BHit::Peek => {
            // show Windows' taskbar, then open its hidden icons (Win+B, Enter)
            let h = BAR.with(|b| {
                let mut b = b.borrow_mut();
                b.peek_until = Some(Instant::now() + Duration::from_secs(60));
                b.hwnd
            });
            tick();
            unsafe {
                SetTimer(Some(h), T_PEEK_B, 250, None);
            }
        }
        BHit::App(i) => {
            let (wins, launch_path, is_active) = BAR.with(|b| {
                let b = b.borrow();
                match b.apps.get(i) {
                    Some(a) => (a.wins.clone(), a.launch.clone(), b.active.as_ref() == Some(&a.key)),
                    None => (Vec::new(), String::new(), false),
                }
            });
            if wins.is_empty() {
                if !launch_path.is_empty() {
                    launch(&launch_path);
                }
                return;
            }
            let fg = unsafe { GetForegroundWindow() }.0 as isize;
            if is_active && wins.len() == 1 {
                unsafe {
                    let _ = ShowWindow(HWND(wins[0] as *mut _), SW_MINIMIZE);
                }
            } else if is_active {
                // several windows: the next one
                let pos = wins.iter().position(|w| *w == fg).unwrap_or(0);
                activate(HWND(wins[(pos + 1) % wins.len()] as *mut _));
            } else {
                activate(HWND(wins[0] as *mut _));
            }
        }
    }
}

fn app_menu(h: HWND, i: usize) {
    let Some((wins, launch_path, pinned)) = BAR.with(|b| b.borrow().apps.get(i).map(|a| (a.wins.clone(), a.launch.clone(), a.pinned))) else { return };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (j, w) in wins.iter().enumerate().take(12) {
            let mut buf = [0u16; 120];
            let n = GetWindowTextW(HWND(*w as *mut _), &mut buf) as usize;
            let mut title = String::from_utf16_lossy(&buf[..n]);
            if title.chars().count() > 48 {
                title = title.chars().take(47).collect::<String>() + "…";
            }
            let _ = AppendMenuW(m, MF_STRING, 100 + j, &HSTRING::from(title));
        }
        if !wins.is_empty() {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let _ = AppendMenuW(m, MF_STRING, 1, w!("Yeni pencere"));
        if !wins.is_empty() {
            let _ = AppendMenuW(m, MF_STRING, 2, if wins.len() > 1 { w!("Tüm pencereleri kapat") } else { w!("Pencereyi kapat") });
        }
        if !pinned {
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, w!("Sabitlemek için: Başlat'ta sağ tık › Görev çubuğuna sabitle"));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(h);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN, pt.x, pt.y, Some(0), h, None).0 as usize;
        let _ = DestroyMenu(m);
        match cmd {
            1 => launch(&launch_path),
            2 => {
                for w in wins {
                    let _ = PostMessageW(Some(HWND(w as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            c if c >= 100 => {
                if let Some(w) = wins.get(c - 100) {
                    activate(HWND(*w as *mut _));
                }
            }
            _ => {}
        }
    }
}

fn set_hover(k: Option<BHit>) {
    let changed = BAR.with(|b| {
        let mut b = b.borrow_mut();
        let c = b.hover != k;
        b.hover = k;
        c
    });
    if changed {
        rerender();
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_TIMER if wp.0 == T_PEEK_B => {
            let _ = KillTimer(Some(h), T_PEEK_B);
            keys(&[VK_LWIN, VK_B]);
            SetTimer(Some(h), T_PEEK_ENTER, 200, None);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == T_PEEK_ENTER => {
            let _ = KillTimer(Some(h), T_PEEK_ENTER);
            keys(&[VK_RETURN]);
            LRESULT(0)
        }
        WM_TIMER => {
            if wp.0 == T_SOON {
                let _ = KillTimer(Some(h), T_SOON);
            }
            tick();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
            set_hover(hit_at(x, y));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            set_hover(None);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(k) = hit_at(x, y) {
                click(k);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(BHit::App(i)) = hit_at(x, y) {
                app_menu(h, i);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // over the sound icon: volume
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if hit_at(pt.x - r.left, pt.y - r.top) == Some(BHit::Quick) {
                let d = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
                crate::audio::nudge(false, if d < 0 { -0.02 } else { 0.02 });
                SetTimer(Some(h), T_SOON, 150, None);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            BAR.with(|b| b.borrow_mut().sig = 0);
            SetTimer(Some(h), T_SOON, 300, None);
            LRESULT(0)
        }
        WM_DESTROY => {
            restore_shell();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}
