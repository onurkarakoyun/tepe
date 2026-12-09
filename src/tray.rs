//! Notification-area icon: tooltip with the current state, left click opens
//! the settings, right click the menu, and low-battery notifications.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::*;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::Canvas;
use crate::state::WM_APP_TRAY;

static ICON: AtomicIsize = AtomicIsize::new(0);
static TIP: Mutex<String> = Mutex::new(String::new());

/// App icon: Nova's two eyes on a black rounded square (assets/tepe.ico,
/// built into the exe); drawn by hand if the resource is missing.
pub fn make_icon(px: i32) -> Option<HICON> {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
        if let Ok(h) = LoadImageW(Some(inst.into()), windows::core::PCWSTR(1 as *const u16), IMAGE_ICON, px, px, LR_DEFAULTCOLOR) {
            return Some(HICON(h.0));
        }
    }
    let mut c = Canvas::new(px, px)?;
    let p = px as f32;
    c.fill_rrect(0.0, 0.0, p, p, p * 0.26, 0x08080A, 1.0);
    let (ew, eh) = ((p * 0.15).max(2.0), p * 0.36);
    for k in [-1.0f32, 1.0] {
        c.fill_rrect(p * 0.5 + k * p * 0.155 - ew / 2.0, p * 0.5 - eh / 2.0, ew, eh, ew / 2.0, 0xEAF4FF, 1.0);
    }
    c.into_icon()
}

fn icon() -> HICON {
    let v = ICON.load(Ordering::Relaxed);
    if v != 0 {
        return HICON(v as _);
    }
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, windows::Win32::UI::HiDpi::GetDpiForSystem()) };
    let i = make_icon(size.max(16)).unwrap_or_default();
    ICON.store(i.0 as isize, Ordering::Relaxed);
    i
}

fn copy(dst: &mut [u16], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}

fn nid(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() }
}

pub fn add(h: HWND) {
    let mut n = nid(h);
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = WM_APP_TRAY;
    n.hIcon = icon();
    let tip = TIP.lock().unwrap().clone();
    copy(&mut n.szTip, if tip.is_empty() { "Tepe" } else { &tip });
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &n);
    }
}

pub fn refresh_icon(h: HWND) {
    let old = ICON.swap(0, Ordering::Relaxed);
    let mut n = nid(h);
    n.uFlags = NIF_ICON;
    n.hIcon = icon();
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
        if old != 0 {
            let _ = DestroyIcon(HICON(old as _));
        }
    }
}

pub fn set_tip(h: HWND, tip: &str) {
    let mut last = TIP.lock().unwrap();
    if *last == tip {
        return;
    }
    *last = tip.to_string();
    let mut n = nid(h);
    n.uFlags = NIF_TIP;
    copy(&mut n.szTip, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

pub fn balloon(h: HWND, title: &str, text: &str) {
    let (title, text) = (&*crate::i18n::mixed_plain(title), &*crate::i18n::mixed_plain(text));
    let mut n = nid(h);
    n.uFlags = NIF_INFO;
    copy(&mut n.szInfoTitle, title);
    copy(&mut n.szInfo, text);
    n.dwInfoFlags = NIIF_WARNING;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

/// A notification that also lands in the Bildirimler tab, with what a click opens.
pub fn notify_with(h: HWND, title: &str, text: &str, icon: crate::notifs::Icon, link: Option<String>) {
    crate::notifs::push(icon, title, text, link);
    notify(h, title, text);
}

/// A plain notification (no warning sign), e.g. a goal.
pub fn notify(h: HWND, title: &str, text: &str) {
    // a mode that lets only Claude through keeps these in the Bildirimler tab only
    if crate::modes::quiet() {
        return;
    }
    let (title, text) = (&*crate::i18n::mixed_plain(title), &*crate::i18n::mixed_plain(text));
    let mut n = nid(h);
    n.uFlags = NIF_INFO;
    copy(&mut n.szInfoTitle, title);
    copy(&mut n.szInfo, text);
    n.dwInfoFlags = NIIF_INFO;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

pub fn remove(h: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid(h));
    }
}
