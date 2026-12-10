//! Cam: the island as frosted glass. Every 1.5 s while small, four times a
//! second while open, and right away when it opens, changes size or another
//! window comes to the front, the screen under the island is copied,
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
    /// full-size, veiled copies (see `veiled`), by veil
    cache: Mutex<Vec<(u32, Arc<Vec<u32>>)>>,
}

impl Backdrop {
    /// The backdrop at screen size, darkened by `veil`: what the flat middle
    /// of the glass shows, worked out once so a frame only has to copy it.
    /// Its pixel (X, Y) is the screen's (x + X, y + Y).
    pub fn veiled(&self, veil: f32) -> Arc<Vec<u32>> {
        let key = (veil * 1000.0).round() as u32;
        let mut cache = self.cache.lock().unwrap();
        if let Some((_, v)) = cache.iter().find(|e| e.0 == key) {
            return v.clone();
        }
        let (fw, fh) = (self.w * self.s, self.h * self.s);
        let s = self.s as f32;
        let (bw, bh) = (self.w as f32, self.h as f32);
        let k = 1.0 - veil;
        let mut out = vec![0u32; (fw * fh) as usize];
        for yy in 0..fh {
            let v = ((yy as f32 + 0.5) / s - 0.5).clamp(0.0, bh - 1.0);
            let iv = v as i32;
            let iv1 = (iv + 1).min(self.h - 1);
            let fv = v - iv as f32;
            for xx in 0..fw {
                let u = ((xx as f32 + 0.5) / s - 0.5).clamp(0.0, bw - 1.0);
                let iu = u as i32;
                let iu1 = (iu + 1).min(self.w - 1);
                let fu = u - iu as f32;
                let g = |i: i32, j: i32| self.px[(j * self.w + i) as usize];
                let (a00, a10, a01, a11) = (g(iu, iv), g(iu1, iv), g(iu, iv1), g(iu1, iv1));
                let ch = |sh: u32| {
                    let c = |q: u32| ((q >> sh) & 255) as f32;
                    let t = (c(a00) * (1.0 - fu) + c(a10) * fu) * (1.0 - fv) + (c(a01) * (1.0 - fu) + c(a11) * fu) * fv;
                    ((t * k) as u32).min(255)
                };
                out[(yy * fw + xx) as usize] = (ch(16) << 16) | (ch(8) << 8) | ch(0);
            }
        }
        let out = Arc::new(out);
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push((key, out.clone()));
        out
    }
}

static SHOT: Mutex<Option<Arc<Backdrop>>> = Mutex::new(None);
/// last accepted (x, y, w, h, px), to skip frames that barely changed
static PREV: Mutex<Option<(i32, i32, i32, i32, Vec<u32>)>> = Mutex::new(None);
static AREA: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
static HWND_ISL: AtomicIsize = AtomicIsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);
static KICK: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// true while a WM_APP_GLASS post is still waiting on the UI queue
pub static GLASS_PENDING: AtomicBool = AtomicBool::new(false);

pub fn glass_handled() {
    GLASS_PENDING.store(false, Ordering::Relaxed);
}

/// Takes a fresh copy now (another window came to the front).
pub fn kick() {
    KICK.store(true, Ordering::Relaxed);
}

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
/// the island is opening or closing: no copies are taken meanwhile
static MOVING: AtomicBool = AtomicBool::new(false);

pub fn set_moving(on: bool) {
    MOVING.store(on, Ordering::Relaxed);
}

/// false once hiding from captures failed (old Windows): no glass then
static WORKS: AtomicBool = AtomicBool::new(true);

const SCALE: i32 = 2;

/// How much the island's glass darkens what is behind it, for white text:
/// more over a light wall. Cards inside use half of it.
pub fn body_veil(light: f32) -> f32 {
    (0.30 + 0.45 * light).min(0.85)
}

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
        std::thread::sleep(Duration::from_millis(8));
        if !ON.load(Ordering::Relaxed) || !WORKS.load(Ordering::Relaxed) || MOVING.load(Ordering::Relaxed) {
            continue;
        }
        let kick = KICK.swap(false, Ordering::Relaxed);
        // each copy makes Windows' compositor wait a frame and read the screen
        // back from the graphics card: on a slower PC 15-30 a second made the
        // whole desktop stutter. What is under the island rarely changes
        // faster than this, and window switches kick a copy right away.
        let every = if OPEN.load(Ordering::Relaxed) { 250 } else { 1500 };
        if !kick && last.elapsed() < Duration::from_millis(every) {
            continue;
        }
        last = Instant::now();
        let h = HWND(HWND_ISL.load(Ordering::Relaxed) as *mut _);
        let area = *AREA.lock().unwrap();
        if let Some(b) = crate::state::perf::time(crate::state::perf::GLASS, || capture(h, area)) {
            // skip veiled work and reposting when what is behind barely changed
            {
                let mut prev = PREV.lock().unwrap();
                if !kick {
                    if let Some((px, py, pw, ph, old)) = prev.as_ref() {
                        if (*px, *py, *pw, *ph) == (b.x, b.y, b.w, b.h) && old.len() == b.px.len() {
                            let (mut diff, mut n) = (0u64, 0u64);
                            for (&a, &c) in old.iter().zip(&b.px).step_by(4) {
                                diff += ((a >> 16) & 255).abs_diff((c >> 16) & 255) as u64
                                    + ((a >> 8) & 255).abs_diff((c >> 8) & 255) as u64
                                    + (a & 255).abs_diff(c & 255) as u64;
                                n += 3;
                            }
                            if n > 0 && (diff as f32 / n as f32) < 0.6 {
                                continue;
                            }
                        }
                    }
                }
                *prev = Some((b.x, b.y, b.w, b.h, b.px.clone()));
            }
            // the island's frames only copy these: made here, not on its thread
            let veil = body_veil(b.light);
            b.veiled(veil);
            b.veiled(veil * 0.5);
            *SHOT.lock().unwrap() = Some(Arc::new(b));
            if !GLASS_PENDING.swap(true, Ordering::Relaxed) {
                crate::state::post(crate::state::WM_APP_GLASS);
            }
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
    Some(Backdrop { x: r.left, y: r.top, s: SCALE, w: sw, h: sh, px: out, light: light / (255.0 * (sw * sh) as f32), cache: Mutex::new(Vec::new()) })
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
