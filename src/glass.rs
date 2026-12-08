//! Cam: the island as frosted glass. Every second or so (and right away
//! when it opens or changes size) the screen under the island is copied,
//! made small, blurred and a little more colorful; the island draws it as
//! its body, bent at the edges like a lens, under a veil and a bright rim.
//!
//! While the copy is taken the island hides itself from screen captures for
//! a moment (a few ms), so it does not end up in its own background.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};

/// The blurred screen under the island: `px` is `w`×`h` at 1/`s` size,
/// covering the screen from (`x`, `y`).
pub struct Backdrop {
    pub x: i32,
    pub y: i32,
    pub s: i32,
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    /// how light it is on average, 0..1, so the veil can darken light walls more
    pub light: f32,
}

static SHOT: Mutex<Option<Arc<Backdrop>>> = Mutex::new(None);
static AREA: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
static HWND_ISL: AtomicIsize = AtomicIsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);
static KICK: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// open islands follow what is behind them more closely
static OPEN: AtomicBool = AtomicBool::new(false);

/// Whether the island is open (the copy is then refreshed more often).
pub fn set_open(open: bool) {
    if open && !OPEN.swap(true, Ordering::Relaxed) {
        KICK.store(true, Ordering::Relaxed);
    } else if !open {
        OPEN.store(false, Ordering::Relaxed);
    }
}
/// false once hiding from captures failed (old Windows): no glass then
static WORKS: AtomicBool = AtomicBool::new(true);

const SCALE: i32 = 2;

/// The latest blurred background, if there is one for this area.
pub fn current() -> Option<Arc<Backdrop>> {
    if !ON.load(Ordering::Relaxed) || !WORKS.load(Ordering::Relaxed) {
        return None;
    }
    SHOT.lock().unwrap().clone()
}

/// Called on each frame of the island: whether it is glass, and the screen
/// area its body can cover.
pub fn want(h: HWND, on: bool, area: RECT) {
    ON.store(on, Ordering::Relaxed);
    if !on {
        return;
    }
    HWND_ISL.store(h.0 as isize, Ordering::Relaxed);
    {
        let mut a = AREA.lock().unwrap();
        if *a != area {
            *a = area;
            KICK.store(true, Ordering::Relaxed);
        }
    }
    if !STARTED.swap(true, Ordering::Relaxed) {
        KICK.store(true, Ordering::Relaxed);
        std::thread::spawn(run);
    }
}

fn run() {
    let mut last = Instant::now() - Duration::from_secs(10);
    loop {
        std::thread::sleep(Duration::from_millis(40));
        if !ON.load(Ordering::Relaxed) || !WORKS.load(Ordering::Relaxed) {
            continue;
        }
        let kick = KICK.swap(false, Ordering::Relaxed);
        let every = if OPEN.load(Ordering::Relaxed) { 450 } else { 1500 };
        if !kick && last.elapsed() < Duration::from_millis(every) {
            continue;
        }
        last = Instant::now();
        let h = HWND(HWND_ISL.load(Ordering::Relaxed) as *mut _);
        let area = *AREA.lock().unwrap();
        if let Some(b) = capture(h, area) {
            *SHOT.lock().unwrap() = Some(Arc::new(b));
            crate::state::post(crate::state::WM_APP_GLASS);
        }
    }
}

fn capture(h: HWND, r: RECT) -> Option<Backdrop> {
    let (w, hh) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || hh <= 0 {
        return None;
    }
    let mut full = vec![0u32; (w * hh) as usize];
    unsafe {
        if SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE).is_err() {
            WORKS.store(false, Ordering::Relaxed);
            return None;
        }
        let _ = DwmFlush();
        let scr = GetDC(None);
        let mem = CreateCompatibleDC(Some(scr));
        let bmp = CreateCompatibleBitmap(scr, w, hh);
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, hh, Some(scr), r.left, r.top, SRCCOPY).is_ok();
        let _ = SetWindowDisplayAffinity(h, WDA_NONE);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        SelectObject(mem, old);
        let rows = GetDIBits(mem, bmp, 0, hh as u32, Some(full.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, scr);
        if !ok || rows == 0 {
            return None;
        }
    }
    // shrink: average each SCALE×SCALE block, a bit more saturated
    let (sw, sh) = ((w + SCALE - 1) / SCALE, (hh + SCALE - 1) / SCALE);
    let mut px = vec![[0f32; 3]; (sw * sh) as usize];
    for by in 0..sh {
        for bx in 0..sw {
            let mut acc = [0f32; 3];
            let mut n = 0.0;
            for y in by * SCALE..((by + 1) * SCALE).min(hh) {
                for x in bx * SCALE..((bx + 1) * SCALE).min(w) {
                    let p = full[(y * w + x) as usize];
                    acc[0] += ((p >> 16) & 255) as f32;
                    acc[1] += ((p >> 8) & 255) as f32;
                    acc[2] += (p & 255) as f32;
                    n += 1.0;
                }
            }
            px[(by * sw + bx) as usize] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
    // only lightly frosted: what is under the island stays recognizable,
    // bent at the rims
    box_blur(&mut px, sw, sh, 1);
    let mut light = 0.0;
    let out: Vec<u32> = px
        .iter()
        .map(|c| {
            let l = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            light += l;
            let sat = |v: f32| (l + (v - l) * 1.35).clamp(0.0, 255.0) as u32;
            0xFF00_0000 | (sat(c[0]) << 16) | (sat(c[1]) << 8) | sat(c[2])
        })
        .collect();
    Some(Backdrop { x: r.left, y: r.top, s: SCALE, w: sw, h: sh, px: out, light: light / (255.0 * (sw * sh) as f32) })
}

fn box_blur(px: &mut [[f32; 3]], w: i32, h: i32, r: i32) {
    let mut tmp = px.to_vec();
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 3];
            let mut n = 0.0;
            for k in -r..=r {
                let xx = (x + k).clamp(0, w - 1);
                let c = px[(y * w + xx) as usize];
                acc[0] += c[0];
                acc[1] += c[1];
                acc[2] += c[2];
                n += 1.0;
            }
            tmp[(y * w + x) as usize] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 3];
            let mut n = 0.0;
            for k in -r..=r {
                let yy = (y + k).clamp(0, h - 1);
                let c = tmp[(yy * w + x) as usize];
                acc[0] += c[0];
                acc[1] += c[1];
                acc[2] += c[2];
                n += 1.0;
            }
            px[(y * w + x) as usize] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
}
