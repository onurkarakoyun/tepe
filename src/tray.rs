//! Notification-area icon: tooltip with the current state, left click opens
//! the settings, right click the menu, and low-battery notifications.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::{Align, Canvas, Font};
use crate::state::WM_APP_TRAY;

static ICON: AtomicIsize = AtomicIsize::new(0);
static TIP: Mutex<String> = Mutex::new(String::new());

/// App icon: a violet-to-pink rounded square with a white note.
pub fn make_icon(px: i32) -> Option<HICON> {
    let mut c = Canvas::new(px, px)?;
    let p = px as f32;
    c.fill_rrect_grad(0.0, 0.0, p, p, p * 0.28, 0x8B5CF6, 0xEC4899, 1.0);
    let f = Font::new((p * 0.6) as i32, 400, w!("Segoe Fluent Icons"));
    c.text(0, 0, px, px, crate::overlay::ICON_MUSIC, &f, 0xFFFFFF, 1.0, Align::Center);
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
    copy(&mut n.szTip, if tip.is_empty() { "Seritbar" } else { &tip });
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
    let mut n = nid(h);
    n.uFlags = NIF_INFO;
    copy(&mut n.szInfoTitle, title);
    copy(&mut n.szInfo, text);
    n.dwInfoFlags = NIIF_WARNING;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

pub fn remove(h: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid(h));
    }
}
