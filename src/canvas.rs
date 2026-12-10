//! Tiny software renderer on a premultiplied BGRA DIB: anti-aliased rounded
//! rectangles, soft shadows, bilinear images, and GDI text via a coverage mask.

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, UpdateLayeredWindow, HICON, ICONINFO, ULW_ALPHA};

use crate::state::Cover;

pub struct Font(pub HFONT);

impl Font {
    pub fn new(px: i32, weight: i32, face: PCWSTR) -> Font {
        Font(unsafe {
            CreateFontW(
                -px.max(1),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                face,
            )
        })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    mdc: HDC,
    mbmp: HBITMAP,
    mold: HGDIOBJ,
    mbits: *mut u32,
    /// Cam: while set, `surface` draws cards and buttons as glass over it
    pub glass: Option<Glass>,
    /// how see-through the whole window is when shown, 0..1
    pub opacity: f32,
    /// the island is moving: glass may take shortcuts nobody would see
    pub fast: bool,
}

/// What glass surfaces show through: the blurred screen under the island
/// and where this canvas sits on the screen.
#[derive(Clone)]
pub struct Glass {
    pub bd: std::sync::Arc<crate::glass::Backdrop>,
    pub ox: i32,
    pub oy: i32,
    pub veil: f32,
    pub unit: f32,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            SelectObject(self.mdc, self.mold);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteObject(self.mbmp.into());
            let _ = DeleteDC(self.dc);
            let _ = DeleteDC(self.mdc);
        }
    }
}

/// Straight color `c` (0xRRGGBB) at alpha `a` over a premultiplied pixel.
#[inline]
fn over(d: &mut u32, c: u32, a: f32) {
    if a <= 0.002 {
        return;
    }
    let a8 = (a.min(1.0) * 255.0 + 0.5) as u32;
    let inv = 255 - a8;
    let dv = *d;
    let ch = |s: u32, sh: u32| (s * a8 + ((dv >> sh) & 255) * inv + 127) / 255;
    *d = (ch(255, 24) << 24) | (ch((c >> 16) & 255, 16) << 16) | (ch((c >> 8) & 255, 8) << 8) | ch(c & 255, 0);
}

/// Signed distance from a point to a rounded rectangle (negative inside).
#[inline]
fn rr_dist(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let qx = (px - (x + w / 2.0)).abs() - (w / 2.0 - r);
    let qy = (py - (y + h / 2.0)).abs() - (h / 2.0 - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// GDI's grayscale anti-aliasing looks thin and grey as light text on a
/// dark surface; lifting the coverage makes glyphs crisp and full.
fn gamma(c: u32) -> u32 {
    static T: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u8; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = ((i as f32 / 255.0).powf(0.72) * 255.0 + 0.5) as u8;
        }
        t
    })[c.min(255) as usize] as u32
}

/// One pixel of text from the coverage mask `m` (GDI's ClearType output:
/// one coverage per color channel). Over an opaque surface each channel is
/// blended on its own, which keeps the subpixel sharpness; over a see-through
/// one it falls back to plain grayscale coverage.
#[inline]
fn put_text(d: &mut u32, m: u32, c: u32, a: f32) {
    let (mr, mg, mb) = ((m >> 16) & 255, (m >> 8) & 255, m & 255);
    let mx = mr.max(mg).max(mb);
    if mx == 0 || a <= 0.002 {
        return;
    }
    let dv = *d;
    let da = dv >> 24;
    if da < 235 {
        over(d, c, a * gamma(mx) as f32 / 255.0);
        return;
    }
    let a = a.min(1.0);
    let ch = |s: u32, sh: u32, cov: u32| {
        let k = a * gamma(cov) as f32 / 255.0;
        // the color premultiplied by the surface's own alpha
        let s = (s * da / 255) as f32;
        let dd = ((dv >> sh) & 255) as f32;
        ((dd + (s - dd) * k + 0.5) as u32).min(255)
    };
    *d = (da << 24) | (ch((c >> 16) & 255, 16, mr) << 16) | (ch((c >> 8) & 255, 8, mg) << 8) | ch(c & 255, 0, mb);
}

pub fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        ((x + (y - x) * t) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Option<Canvas> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mdc = CreateCompatibleDC(None);
            let mut bits: *mut c_void = std::ptr::null_mut();
            let mut mbits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let mbmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut mbits, None, 0).ok()?;
            let old = SelectObject(dc, bmp.into());
            let mold = SelectObject(mdc, mbmp.into());
            SetBkMode(mdc, TRANSPARENT);
            SetTextColor(mdc, COLORREF(0xFFFFFF));
            Some(Canvas { w, h, dc, bmp, old, bits: bits as _, mdc, mbmp, mold, mbits: mbits as _, glass: None, opacity: 1.0, fast: false })
        }
    }

    /// A copy of what is drawn so far (premultiplied BGRA, row by row).
    pub fn snapshot(&mut self) -> Vec<u32> {
        self.px().to_vec()
    }

    /// Replaces everything drawn with `layer` (a `snapshot` of a canvas this size).
    pub fn restore(&mut self, layer: &[u32]) {
        let px = self.px();
        if px.len() == layer.len() {
            px.copy_from_slice(layer);
        }
    }

    /// Lays `layer` (a `snapshot` of a canvas `lw` wide and as tall as this
    /// one, or taller) over this canvas at `a`, shifted `dx` px to the right.
    pub fn blend(&mut self, layer: &[u32], lw: i32, dx: i32, a: f32) {
        if a <= 0.002 {
            return;
        }
        let a8 = (a.min(1.0) * 255.0 + 0.5) as u32;
        let (w, h) = (self.w, self.h);
        let lh = layer.len() as i32 / lw.max(1);
        let px = self.px();
        for y in 0..h.min(lh) {
            for x in 0..w {
                let lx = x - dx;
                if lx < 0 || lx >= lw {
                    continue;
                }
                let s = layer[(y * lw + lx) as usize];
                let sa = s >> 24;
                if sa == 0 {
                    continue;
                }
                let d = &mut px[(y * w + x) as usize];
                let inv = 255 - (sa * a8 + 127) / 255;
                let dv = *d;
                let ch = |sh: u32| ((((s >> sh) & 255) * a8 + 127) / 255 + (((dv >> sh) & 255) * inv + 127) / 255).min(255);
                *d = (ch(24) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0);
            }
        }
    }

    fn px(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    fn mask(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.mbits, (self.w * self.h) as usize) }
    }

    pub fn clear(&mut self, v: u32) {
        self.px().fill(v);
    }

    fn bounds(&self, x: f32, y: f32, w: f32, h: f32, grow: f32) -> (i32, i32, i32, i32) {
        (
            ((x - grow).floor() as i32).max(0),
            ((y - grow).floor() as i32).max(0),
            ((x + w + grow).ceil() as i32 + 1).min(self.w),
            ((y + h + grow).ceil() as i32 + 1).min(self.h),
        )
    }

    /// Calls `f(pixel, distance)` for every pixel near the rounded rect.
    fn each(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, grow: f32, mut f: impl FnMut(&mut u32, f32, i32, i32)) {
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let (x0, y0, x1, y1) = self.bounds(x, y, w, h, grow);
        let cw = self.w;
        let px = self.px();
        for py in y0..y1 {
            for qx in x0..x1 {
                let d = rr_dist(qx as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r);
                f(&mut px[(py * cw + qx) as usize], d, qx, py);
            }
        }
    }

    pub fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.each(x, y, w, h, r, 1.0, |p, d, _, _| over(p, c, a * (0.5 - d).clamp(0.0, 1.0)));
    }

    /// Diagonal gradient from `c1` (top-left) to `c2` (bottom-right).
    pub fn fill_rrect_grad(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c1: u32, c2: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.each(x, y, w, h, r, 1.0, |p, d, qx, qy| {
            let t = (((qx as f32 - x) / w + (qy as f32 - y) / h) / 2.0).clamp(0.0, 1.0);
            over(p, lerp_color(c1, c2, t), a * (0.5 - d).clamp(0.0, 1.0));
        });
    }

    /// Top-to-bottom gradient, the same color across each row.
    pub fn fill_rrect_vgrad(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c1: u32, c2: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.each(x, y, w, h, r, 1.0, |p, d, _, qy| {
            let t = ((qy as f32 - y) / h).clamp(0.0, 1.0);
            over(p, lerp_color(c1, c2, t), a * (0.5 - d).clamp(0.0, 1.0));
        });
    }

    pub fn stroke_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, t: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.each(x, y, w, h, r, 1.0, |p, d, _, _| {
            let cov = (0.5 - d).clamp(0.0, 1.0) - (0.5 - (d + t)).clamp(0.0, 1.0);
            over(p, c, a * cov);
        });
    }

    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, blur: f32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.glow(x, y, w, h, r, blur, 0, a);
    }

    /// Soft halo of color `c` that fades out over `blur` pixels.
    pub fn glow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, blur: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.each(x, y, w, h, r, blur, |p, d, _, _| {
            let k = if d <= 0.0 { 1.0 } else { (1.0 - d / blur).max(0.0).powi(2) };
            over(p, c, a * k);
        });
    }

    /// Square image `img` scaled into an `s`×`s` rounded square at (x, y).
    pub fn image(&mut self, img: &Cover, x: f32, y: f32, s: f32, r: f32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.image_fade(img, x, y, s, r, a, [0.0; 4]);
    }

    /// Like `image`, but it fades out toward its edges, so whatever is
    /// behind shows through: `e` is how far in from the left, top, right and
    /// bottom edge the fade reaches, as a fraction of its size.
    #[allow(clippy::too_many_arguments)]
    pub fn image_fade(&mut self, img: &Cover, x: f32, y: f32, s: f32, r: f32, a: f32, e: [f32; 4]) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let n = img.n;
        let nf = n as f32;
        let scale = nf / s;
        // supersample when shrinking a lot, so the art stays smooth
        let ss: &[(f32, f32)] = if scale > 2.0 {
            &[(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)]
        } else {
            &[(0.0, 0.0)]
        };
        let sample = |u: f32, v: f32| -> [f32; 4] {
            let u = u.clamp(0.0, nf - 1.0);
            let v = v.clamp(0.0, nf - 1.0);
            let (iu, iv) = (u as usize, v as usize);
            let (iu1, iv1) = ((iu + 1).min(n - 1), (iv + 1).min(n - 1));
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let get = |i: usize, j: usize| img.px[j * n + i];
            let mut out = [0f32; 4];
            for (k, sh) in [24u32, 16, 8, 0].iter().enumerate() {
                let c = |p: u32| ((p >> sh) & 255) as f32;
                let top = c(get(iu, iv)) * (1.0 - fu) + c(get(iu1, iv)) * fu;
                let bot = c(get(iu, iv1)) * (1.0 - fu) + c(get(iu1, iv1)) * fu;
                out[k] = top * (1.0 - fv) + bot * fv;
            }
            out
        };
        self.each(x, y, s, s, r, 1.0, |p, d, qx, qy| {
            let (fx, fy) = (qx as f32 + 0.5, qy as f32 + 0.5);
            let ramp = edge_ramp(fx - x, s * e[0]) * edge_ramp(fy - y, s * e[1]) * edge_ramp(x + s - fx, s * e[2]) * edge_ramp(y + s - fy, s * e[3]);
            let cov = a * ramp * (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                return;
            }
            let mut acc = [0f32; 4];
            for (ox, oy) in ss {
                let u = (qx as f32 + 0.5 + ox - x) * scale - 0.5;
                let v = (qy as f32 + 0.5 + oy - y) * scale - 0.5;
                let s4 = sample(u, v);
                for k in 0..4 {
                    acc[k] += s4[k] / ss.len() as f32;
                }
            }
            let inv = 1.0 - acc[0] / 255.0 * cov;
            let dv = *p;
            let ch = |s: f32, sh: u32| ((s * cov + ((dv >> sh) & 255) as f32 * inv).round() as u32).min(255);
            *p = (ch(acc[0], 24) << 24) | (ch(acc[1], 16) << 16) | (ch(acc[2], 8) << 8) | ch(acc[3], 0);
        });
    }

    /// Cam, Liquid Glass: a slab of glass over `bd` (the light behind it;
    /// `ox, oy` is where this canvas sits on the screen). Its edge is a round
    /// bevel `bevel` px wide; light passing through it bends by Snell's law
    /// (`thick` is how far the glass sits above what it shows), a little
    /// differently for red, green and blue, so the rim shows colored fringes.
    /// Two lights, top-left and a weaker one bottom-right, leave specular
    /// streaks on the bevel. `veil` darkens the flat middle for the text.
    #[allow(clippy::too_many_arguments)]
    pub fn liquid_glass(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, bd: &crate::glass::Backdrop, ox: i32, oy: i32, bevel: f32, thick: f32, veil: f32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0 - r, h / 2.0 - r);
        let s = bd.s as f32;
        let (bw, bh) = (bd.w as f32, bd.h as f32);
        let chan = |sx: f32, sy: f32, sh: u32| -> f32 {
            let u = ((sx - bd.x as f32) / s - 0.5).clamp(0.0, bw - 1.0);
            let v = ((sy - bd.y as f32) / s - 0.5).clamp(0.0, bh - 1.0);
            let (iu, iv) = (u as i32, v as i32);
            let (iu1, iv1) = ((iu + 1).min(bd.w - 1), (iv + 1).min(bd.h - 1));
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let g = |i: i32, j: i32| ((bd.px[(j * bd.w + i) as usize] >> sh) & 255) as f32;
            let top = g(iu, iv) * (1.0 - fu) + g(iu1, iv) * fu;
            let bot = g(iu, iv1) * (1.0 - fu) + g(iu1, iv1) * fu;
            top * (1.0 - fv) + bot * fv
        };
        let norm = |v: [f32; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / l, v[1] / l, v[2] / l]
        };
        // half-vectors of the two lights with the eye (straight above)
        let l1 = norm([-0.45, -0.75, 0.55]);
        let h1 = norm([l1[0], l1[1], l1[2] + 1.0]);
        let l2 = norm([0.55, 0.65, 0.55]);
        let h2 = norm([l2[0], l2[1], l2[2] + 1.0]);
        // 1/n for red, green, blue: blue bends most
        const ETA: [f32; 3] = [1.0 / 1.44, 1.0 / 1.50, 1.0 / 1.57];
        let self_fast = self.fast;
        let flat = bd.veiled(veil);
        let fw = bd.w * bd.s;
        let fh = bd.h * bd.s;
        self.each(x, y, w, h, r, 1.0, |p, d, qx, qy| {
            let cov = a * (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                return;
            }
            let (fx, fy) = (qx as f32 + 0.5, qy as f32 + 0.5);
            // outward normal of the edge nearest this pixel
            let (dx, dy) = (fx - cx, fy - cy);
            let (qx2, qy2) = (dx.abs() - hx, dy.abs() - hy);
            let (nx, ny) = if qx2 > 0.0 && qy2 > 0.0 {
                let l = (qx2 * qx2 + qy2 * qy2).sqrt().max(1e-3);
                (qx2 / l * dx.signum(), qy2 / l * dy.signum())
            } else if qx2 > qy2 {
                (dx.signum(), 0.0)
            } else {
                (0.0, dy.signum())
            };
            // a quarter-round bevel: steep at the rim, flat inside
            let t = ((-d).max(0.0) / bevel.max(1.0)).clamp(0.0, 1.0);
            if t >= 1.0 {
                // the flat middle (most of it): straight through, veiled
                let xx = (qx + ox - bd.x).clamp(0, fw - 1);
                let yy = (qy + oy - bd.y).clamp(0, fh - 1);
                over(p, flat[(yy * fw + xx) as usize], cov);
                return;
            }
            let e = 1.0 - t;
            let z = (1.0 - e * e).max(0.0).sqrt();
            let slope = (e / z.max(0.16)).min(6.0);
            let n = norm([nx * slope, ny * slope, 1.0]);
            let mut col = [0f32; 3];
            if slope < 1e-3 {
                col = [chan(fx + ox as f32, fy + oy as f32, 16), chan(fx + ox as f32, fy + oy as f32, 8), chan(fx + ox as f32, fy + oy as f32, 0)];
            } else if self_fast {
                // while it moves: one ray for all three colors (no fringes),
                // a third of the work; nobody sees fringes on a moving rim
                let eta = ETA[1];
                let cosi = n[2];
                let kk = 1.0 - eta * eta * (1.0 - cosi * cosi);
                let m = eta * cosi - kk.max(0.0).sqrt();
                let tv = [m * n[0], m * n[1], -eta + m * n[2]];
                let off = thick / (-tv[2]).max(0.2);
                let (sx, sy) = (fx + tv[0] * off + ox as f32, fy + tv[1] * off + oy as f32);
                let u = ((sx - bd.x as f32) / s - 0.5).clamp(0.0, bw - 1.0);
                let v = ((sy - bd.y as f32) / s - 0.5).clamp(0.0, bh - 1.0);
                let (iu, iv) = (u as i32, v as i32);
                let (iu1, iv1) = ((iu + 1).min(bd.w - 1), (iv + 1).min(bd.h - 1));
                let (fu, fv) = (u - iu as f32, v - iv as f32);
                let g = |i: i32, j: i32| bd.px[(j * bd.w + i) as usize];
                let (a00, a10, a01, a11) = (g(iu, iv), g(iu1, iv), g(iu, iv1), g(iu1, iv1));
                for (k, sh) in [16u32, 8, 0].iter().enumerate() {
                    let c = |q: u32| ((q >> sh) & 255) as f32;
                    col[k] = (c(a00) * (1.0 - fu) + c(a10) * fu) * (1.0 - fv) + (c(a01) * (1.0 - fu) + c(a11) * fu) * fv;
                }
            } else {
                for (k, sh) in [16u32, 8, 0].iter().enumerate() {
                    // Snell: the eye's ray (0,0,-1) through a surface with normal n
                    let eta = ETA[k];
                    let cosi = n[2];
                    let kk = 1.0 - eta * eta * (1.0 - cosi * cosi);
                    let m = eta * cosi - kk.max(0.0).sqrt();
                    let tv = [m * n[0], m * n[1], -eta + m * n[2]];
                    let off = thick / (-tv[2]).max(0.2);
                    col[k] = chan(fx + tv[0] * off + ox as f32, fy + tv[1] * off + oy as f32, *sh);
                }
            }
            // the middle is veiled for the text; the bevel stays clear
            let v = veil * t * t.sqrt();
            let dot = |a: [f32; 3], b: [f32; 3]| (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).max(0.0);
            // whole powers and a square root: much cheaper than powf per pixel
            let spec = dot(n, h1).powi(60) * 1.2 + dot(n, h2).powi(50) * 0.6;
            let nz = (1.0 - n[2]).max(0.0);
            let fres = nz * nz.sqrt() * 0.5;
            let (right, left) = (nx.max(0.0), (-nx).max(0.0));
            let (down, up) = (ny.max(0.0), (-ny).max(0.0));
            let rim_w = 1.2f32;
            let rim_line = 1.0 - smoothstep(0.0, rim_w * 1.6, (d + rim_w * 1.8).abs());
            let studio = right * right * 0.9 + down * down * 0.2 + left * left * 0.55 + up * up * 0.9;
            let rim = rim_line * studio * 0.55;
            let k = smoothstep(0.72, 0.98, e) * down * 0.08;
            let lift = (spec + fres + rim) * 255.0;
            let px = |c: f32, ex: f32| ((c * (1.0 - v) + lift + ex).clamp(0.0, 255.0)) as u32;
            over(p, (px(col[0], 255.0 * k) << 16) | (px(col[1], 235.0 * k) << 8) | px(col[2], 219.0 * k), cov);
        });
    }

    /// Glass lens refracting the canvas's own pixels already drawn under it.
    #[allow(clippy::too_many_arguments)]
    pub fn lens(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, mag: f32, bend: f32, a: f32) {
        if a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let pad = (bend.abs() + 4.0).ceil();
        let (sx0, sy0, sx1, sy1) = self.bounds(x, y, w, h, pad);
        let (sw, sh_i) = (sx1 - sx0, sy1 - sy0);
        if sw <= 0 || sh_i <= 0 {
            return;
        }
        let mut src = Vec::with_capacity((sw * sh_i) as usize);
        {
            let cw = self.w;
            let px = self.px();
            for row in sy0..sy1 {
                let off = (row * cw + sx0) as usize;
                src.extend_from_slice(&px[off..off + sw as usize]);
            }
        }
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0 - r, h / 2.0 - r);
        let bevel = (w.min(h) * 0.42).max(1.0);
        let inv_mag = 1.0 / (1.0 + mag);
        let sample_ch = |sx: f32, sy: f32, sh: u32| -> f32 {
            let u = (sx - sx0 as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let v = (sy - sy0 as f32 - 0.5).clamp(0.0, (sh_i - 1) as f32);
            let (iu, iv) = (u as i32, v as i32);
            let (iu1, iv1) = ((iu + 1).min(sw - 1), (iv + 1).min(sh_i - 1));
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let g = |i: i32, j: i32| ((src[(j * sw + i) as usize] >> sh) & 255) as f32;
            let top = g(iu, iv) * (1.0 - fu) + g(iu1, iv) * fu;
            let bot = g(iu, iv1) * (1.0 - fu) + g(iu1, iv1) * fu;
            top * (1.0 - fv) + bot * fv
        };
        self.each(x, y, w, h, r, 1.0, |p, d, qx, qy| {
            let cov = a * (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                return;
            }
            let (fx, fy) = (qx as f32 + 0.5, qy as f32 + 0.5);
            let (dx, dy) = (fx - cx, fy - cy);
            let (qx2, qy2) = (dx.abs() - hx, dy.abs() - hy);
            let (nx, ny) = if qx2 > 0.0 && qy2 > 0.0 {
                let l = (qx2 * qx2 + qy2 * qy2).sqrt().max(1e-3);
                (qx2 / l * dx.signum(), qy2 / l * dy.signum())
            } else if qx2 > qy2 {
                (dx.signum(), 0.0)
            } else {
                (0.0, dy.signum())
            };
            let t = (-d / bevel).clamp(0.0, 1.0);
            let e = 1.0 - t;
            let bx = cx + dx * inv_mag;
            let by = cy + dy * inv_mag;
            let off = if t < 1.0 { e.powf(1.6) * bend } else { 0.0 };
            let gx = bx - nx * off;
            let gy = by - ny * off;
            let sr = sample_ch(bx - nx * off * 1.12, by - ny * off * 1.12, 16);
            let sg = sample_ch(gx, gy, 8);
            let sb = sample_ch(bx - nx * off * 0.88, by - ny * off * 0.88, 0);
            let sa = sample_ch(gx, gy, 24);

            let (right, left) = (nx.max(0.0), (-nx).max(0.0));
            let (down, up) = (ny.max(0.0), (-ny).max(0.0));
            let rim_w = 1.2f32;
            let rim_line = 1.0 - smoothstep(0.0, rim_w * 1.6, (d + rim_w * 1.8).abs());
            let studio = right * right * 0.9 + down * down * 0.2 + left * left * 0.55 + up * up * 0.9;
            let white = rim_line * studio * 0.55 + e.powi(6) * 0.35;
            let caustic = smoothstep(0.72, 0.98, e) * down * 0.08;
            let hxr = (d + bevel * 0.45) / (bevel * 0.26);
            let ring = (-hxr * hxr).exp();
            let ring_mul = 1.0 - ring * (right * 0.9 + up * 0.5 + left * 0.4 + down * 0.3) * 0.1 * 1.5;

            let rr = (sr * ring_mul + (white + caustic) * 255.0).clamp(0.0, 255.0);
            let gg = (sg * ring_mul + white * 255.0 + caustic * 235.0).clamp(0.0, 255.0);
            let bb = (sb * ring_mul + white * 255.0 + caustic * 219.0).clamp(0.0, 255.0);
            // premultiplied: no channel may exceed alpha
            let aa = sa.max(rr).max(gg).max(bb).clamp(0.0, 255.0);

            let inv = 1.0 - (aa / 255.0) * cov;
            let dv = *p;
            let ch = |s: f32, sh: u32| ((s * cov + ((dv >> sh) & 255) as f32 * inv).round() as u32).min(255);
            *p = (ch(aa, 24) << 24) | (ch(rr, 16) << 16) | (ch(gg, 8) << 8) | ch(bb, 0);
        });
        self.fill_rrect(x, y, w, h, r, 0xFFFFFF, 0.06 * a);
    }

    /// A card, button or chip. Normally a plain rounded fill (`c` at `a`);
    /// on glass it is a small slab of glass of its own, bending the screen
    /// under the island at its rim, tinted by `c` when that is a color.
    #[allow(clippy::too_many_arguments)]
    pub fn surface(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let Some(g) = self.glass.clone() else {
            self.fill_rrect(x, y, w, h, r, c, a);
            return;
        };
        if w < 6.0 || h < 6.0 || a <= 0.0 {
            self.fill_rrect(x, y, w, h, r, c, a);
            return;
        }
        // how much it shows: the same fade as the plain fill would have
        let k = (a * 6.0).min(1.0);
        let bevel = (w.min(h) * 0.24).clamp(2.0 * g.unit, 11.0 * g.unit);
        self.liquid_glass(x, y, w, h, r, &g.bd, g.ox, g.oy, bevel, bevel * 2.2, g.veil * 0.5, k);
        if c == 0xFFFFFF {
            self.fill_rrect(x, y, w, h, r, c, 0.05 * k);
        } else {
            // colored glass: a light tint, the screen still shows through
            self.fill_rrect(x, y, w, h, r, c, 0.22 * k);
        }
    }

    /// A solid button (the white play button, a colored one): on glass it is
    /// glass too, filled with its color most of the way, so it still reads.
    #[allow(clippy::too_many_arguments)]
    pub fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        if self.glass.is_none() || w < 6.0 || h < 6.0 {
            self.fill_rrect(x, y, w, h, r, c, a);
            return;
        }
        self.surface(x, y, w, h, r, c, a);
        self.fill_rrect(x, y, w, h, r, c, 0.62 * a);
    }

    /// A small piece of glass drawn without a backdrop (the taskbar has
    /// Windows' own bar behind it, nothing worth bending): a light tint,
    /// lighter at the top where it catches the light, a bright rim along the
    /// top edge and a faint one all round.
    #[allow(clippy::too_many_arguments)]
    pub fn glass_chip(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, tint: u32, a: f32) {
        if w <= 2.0 || h <= 2.0 || a <= 0.0 {
            return;
        }
        self.fill_rrect(x, y, w, h, r, tint, 0.10 * a);
        // the sheen: brighter at the top, gone by the middle
        let r2 = r.min(w / 2.0).min(h / 2.0);
        self.each(x, y, w, h, r2, 1.0, |p, d, _, qy| {
            let t = ((qy as f32 + 0.5 - y) / (h * 0.55)).clamp(0.0, 1.0);
            let k = (1.0 - t) * (1.0 - t);
            over(p, 0xFFFFFF, 0.16 * a * k * (0.5 - d).clamp(0.0, 1.0));
        });
        self.stroke_rrect(x, y, w, h, r2, 1.0, 0xFFFFFF, 0.13 * a);
        // the lit top edge, fading toward the corners
        let (lx, lw) = (x + r2 * 0.8, (w - r2 * 1.6).max(1.0));
        self.each(lx, y + 1.0, lw, 1.0, 0.0, 0.0, |p, _, qx, _| {
            let u = ((qx as f32 + 0.5 - lx) / lw).clamp(0.0, 1.0);
            let k = 1.0 - (2.0 * u - 1.0).powi(2);
            over(p, 0xFFFFFF, 0.45 * a * k);
        });
    }

    /// Like `surface` for the cards that fade from one color to another.
    #[allow(clippy::too_many_arguments)]
    pub fn surface_grad(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c1: u32, c2: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        if self.glass.is_none() {
            self.fill_rrect_grad(x, y, w, h, r, c1, c2, a);
            return;
        }
        self.surface(x, y, w, h, r, c1, a);
        self.fill_rrect_grad(x, y, w, h, r, c1, c2, 0.14 * a);
    }

    /// Thick line with round ends from (x1, y1) to (x2, y2).
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, w: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let r = w / 2.0;
        let (x0, y0, xe, ye) = self.bounds(x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs(), r + 1.0);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        let cw = self.w;
        let px = self.px();
        for py in y0..ye {
            for qx in x0..xe {
                let (fx, fy) = (qx as f32 + 0.5 - x1, py as f32 + 0.5 - y1);
                let t = ((fx * dx + fy * dy) / len2).clamp(0.0, 1.0);
                let (ex, ey) = (fx - dx * t, fy - dy * t);
                let d = (ex * ex + ey * ey).sqrt() - r;
                over(&mut px[(py * cw + qx) as usize], c, a * (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }


    /// A soft round light: color `c` at the center fading out to nothing at `r`.
    pub fn radial(&mut self, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(cx - r, cy - r, r * 2.0, r * 2.0, 0.0);
        let cw = self.w;
        let px = self.px();
        for py in y0..y1 {
            for qx in x0..x1 {
                let (dx, dy) = (qx as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let k = 1.0 - (dx * dx + dy * dy).sqrt() / r;
                if k > 0.0 {
                    over(&mut px[(py * cw + qx) as usize], c, a * k * k);
                }
            }
        }
    }

    /// A ring of width `w` around (cx, cy), from angle `from` to `to` in
    /// turns (0 at the top, clockwise; 0..1 is the whole circle).
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, w: f32, from: f32, to: f32, c: u32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        if to <= from {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(cx - r - w, cy - r - w, (r + w) * 2.0, (r + w) * 2.0, 1.0);
        let cw = self.w;
        let px = self.px();
        let whole = to - from >= 0.999;
        for py in y0..y1 {
            for qx in x0..x1 {
                let (dx, dy) = (qx as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let d = ((dx * dx + dy * dy).sqrt() - r).abs() - w / 2.0;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                if !whole {
                    let ang = (dx.atan2(-dy) / std::f32::consts::TAU).rem_euclid(1.0);
                    if ang < from || ang > to {
                        continue;
                    }
                }
                over(&mut px[(py * cw + qx) as usize], c, a * cov);
            }
        }
    }

    /// A plain rectangle of color `c` whose alpha goes from `a0` on the left
    /// to `a1` on the right: used to fade pictures into the background.
    #[allow(clippy::too_many_arguments)]
    pub fn fade_h(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, a0: f32, a1: f32) {
        if a0 <= 0.0 && a1 <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(x, y, w, h, 0.0);
        let cw = self.w;
        let px = self.px();
        for py in y0..y1.min((y + h).ceil() as i32) {
            for qx in x0..x1.min((x + w).ceil() as i32) {
                let t = ((qx as f32 + 0.5 - x) / w).clamp(0.0, 1.0);
                over(&mut px[(py * cw + qx) as usize], c, a0 + (a1 - a0) * t);
            }
        }
    }

    /// Like `fade_h`, top to bottom.
    #[allow(clippy::too_many_arguments)]
    pub fn fade_v(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, a0: f32, a1: f32) {
        if a0 <= 0.0 && a1 <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(x, y, w, h, 0.0);
        let cw = self.w;
        let px = self.px();
        for py in y0..y1.min((y + h).ceil() as i32) {
            let t = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
            for qx in x0..x1.min((x + w).ceil() as i32) {
                over(&mut px[(py * cw + qx) as usize], c, a0 + (a1 - a0) * t);
            }
        }
    }

    /// A square image filling a `w`×`h` rounded rectangle, cropped to fit
    /// (the middle of it is kept), with `a` alpha.
    #[allow(clippy::too_many_arguments)]
    pub fn image_cover(&mut self, img: &Cover, x: f32, y: f32, w: f32, h: f32, r: f32, a: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        self.image_cover_soft(img, x, y, w, h, r, a, 0.0);
    }

    /// Like `image_cover`, fading out over `soft` px at every edge.
    #[allow(clippy::too_many_arguments)]
    pub fn image_cover_soft(&mut self, img: &Cover, x: f32, y: f32, w: f32, h: f32, r: f32, a: f32, soft: f32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let n = img.n;
        let nf = n as f32;
        let s = w.max(h);
        let scale = nf / s;
        let (ox, oy) = ((s - w) / 2.0, (s - h) / 2.0);
        // smooth both ways: bilinear when stretched, four samples when shrunk a lot
        let ss: &[(f32, f32)] = if scale > 2.0 { &[(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] } else { &[(0.0, 0.0)] };
        let sample = |u: f32, v: f32| -> [f32; 4] {
            let u = u.clamp(0.0, nf - 1.0);
            let v = v.clamp(0.0, nf - 1.0);
            let (iu, iv) = (u as usize, v as usize);
            let (iu1, iv1) = ((iu + 1).min(n - 1), (iv + 1).min(n - 1));
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let get = |i: usize, j: usize| img.px[j * n + i];
            let mut out = [0f32; 4];
            for (k, sh) in [24u32, 16, 8, 0].iter().enumerate() {
                let c = |p: u32| ((p >> sh) & 255) as f32;
                let top = c(get(iu, iv)) * (1.0 - fu) + c(get(iu1, iv)) * fu;
                let bot = c(get(iu, iv1)) * (1.0 - fu) + c(get(iu1, iv1)) * fu;
                out[k] = top * (1.0 - fv) + bot * fv;
            }
            out
        };
        self.each(x, y, w, h, r, 1.0, |p, d, qx, qy| {
            let ramp = if soft > 0.0 { edge_ramp(-d, soft) } else { 1.0 };
            let cov = a * ramp * (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                return;
            }
            let mut acc = [0f32; 4];
            for (sx, sy) in ss {
                let u = (qx as f32 + 0.5 + sx - x + ox) * scale - 0.5;
                let v = (qy as f32 + 0.5 + sy - y + oy) * scale - 0.5;
                let s4 = sample(u, v);
                for k in 0..4 {
                    acc[k] += s4[k] / ss.len() as f32;
                }
            }
            let inv = 1.0 - acc[0] / 255.0 * cov;
            let dv = *p;
            let ch = |s: f32, sh: u32| ((s * cov + ((dv >> sh) & 255) as f32 * inv).round() as u32).min(255);
            *p = (ch(acc[0], 24) << 24) | (ch(acc[1], 16) << 16) | (ch(acc[2], 8) << 8) | ch(acc[3], 0);
        });
    }

    /// Height that word-wrapped text needs at width `w`.
    #[allow(dead_code)]
    pub fn measure_wrap(&self, s: &str, f: &Font, w: i32) -> i32 {
        if s.is_empty() {
            return 0;
        }
        let mut t = utf16_capped(s);
        let mut r = RECT { left: 0, top: 0, right: w, bottom: 0 };
        unsafe {
            SelectObject(self.mdc, f.0.into());
            DrawTextW(self.mdc, &mut t, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
        }
        r.bottom - r.top
    }

    /// Word-wrapped text shifted up by `scroll`, visible only inside the box,
    /// with soft top and bottom edges when there is more to see.
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub fn text_wrap(&mut self, x: i32, y: i32, w: i32, h: i32, scroll: i32, s: &str, f: &Font, c: u32, a: f32, fade: i32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x1 <= x0 || y1 <= y0 || a <= 0.0 || s.is_empty() {
            return;
        }
        let cw = self.w;
        {
            let m = self.mask();
            for row in y0..y1 {
                m[(row * cw + x0) as usize..(row * cw + x1) as usize].fill(0);
            }
        }
        let mut t = utf16_capped(s);
        let mut r = RECT { left: x, top: y - scroll, right: x + w, bottom: y - scroll + 100_000 };
        unsafe {
            SelectObject(self.mdc, f.0.into());
            let _ = GdiFlush();
            let rgn = CreateRectRgn(x0, y0, x1, y1);
            SelectClipRgn(self.mdc, Some(rgn));
            DrawTextW(self.mdc, &mut t, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
            SelectClipRgn(self.mdc, None);
            let _ = DeleteObject(rgn.into());
            let _ = GdiFlush();
        }
        let total = self.measure_wrap(s, f, w);
        let (mbits, bits) = (self.mbits, self.bits);
        let fade = fade.max(1) as f32;
        for row in y0..y1 {
            let top = if scroll > 0 { (row - y) as f32 / fade } else { 1.0 };
            let bot = if total - scroll > h { (y + h - 1 - row) as f32 / fade } else { 1.0 };
            let edge = top.min(bot).clamp(0.0, 1.0);
            if edge <= 0.0 {
                continue;
            }
            for col in x0..x1 {
                let i = (row * cw + col) as usize;
                let m = unsafe { *mbits.add(i) };
                put_text(unsafe { &mut *bits.add(i) }, m, c, a * edge);
            }
        }
    }

    pub fn measure(&self, s: &str, f: &Font) -> i32 {
        // DrawText crashes on an empty buffer
        if s.is_empty() {
            return 0;
        }
        let mut t = utf16_capped(s);
        let mut r = RECT::default();
        unsafe {
            SelectObject(self.mdc, f.0.into());
            DrawTextW(self.mdc, &mut t, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        }
        r.right - r.left
    }

    /// Single-line text, vertically centered in the box, ellipsized if too long.
    pub fn text(&mut self, x: i32, y: i32, w: i32, h: i32, s: &str, f: &Font, c: u32, a: f32, align: Align) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x1 <= x0 || y1 <= y0 || a <= 0.0 || s.is_empty() {
            return;
        }
        let cw = self.w;
        {
            let m = self.mask();
            for row in y0..y1 {
                m[(row * cw + x0) as usize..(row * cw + x1) as usize].fill(0);
            }
        }
        let flag = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        let mut t = utf16_capped(s);
        let mut r = RECT { left: x, top: y, right: x + w, bottom: y + h };
        unsafe {
            SelectObject(self.mdc, f.0.into());
            let _ = GdiFlush();
            DrawTextW(self.mdc, &mut t, &mut r, flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            let _ = GdiFlush();
        }
        let (mbits, bits) = (self.mbits, self.bits);
        for row in y0..y1 {
            for col in x0..x1 {
                let i = (row * cw + col) as usize;
                let m = unsafe { *mbits.add(i) };
                put_text(unsafe { &mut *bits.add(i) }, m, c, a);
            }
        }
    }

    /// Text placed at `tx` (may start left of the box), visible only inside the
    /// box, with soft `fade`-wide edges. Used for scrolling titles.
    pub fn text_clip(&mut self, x: i32, y: i32, w: i32, h: i32, tx: i32, tw: i32, s: &str, f: &Font, c: u32, a: f32, fade: i32) {
        // nothing to see: skip the pixels
        if a <= 0.0 {
            return;
        }
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x1 <= x0 || y1 <= y0 || a <= 0.0 || s.is_empty() {
            return;
        }
        let cw = self.w;
        // clear wherever DrawText may touch, so stale glyphs never leak in
        let (cx0, cx1) = (tx.max(0).min(x0), (tx + tw).min(self.w).max(x1));
        {
            let m = self.mask();
            for row in y0..y1 {
                m[(row * cw + cx0) as usize..(row * cw + cx1) as usize].fill(0);
            }
        }
        let mut t = utf16_capped(s);
        let mut r = RECT { left: tx, top: y, right: tx + tw, bottom: y + h };
        unsafe {
            SelectObject(self.mdc, f.0.into());
            let _ = GdiFlush();
            DrawTextW(self.mdc, &mut t, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            let _ = GdiFlush();
        }
        let (mbits, bits) = (self.mbits, self.bits);
        let fade = fade.max(1) as f32;
        for col in x0..x1 {
            let left = if tx < x { (col - x) as f32 / fade } else { 1.0 };
            let edge = left.min((x + w - 1 - col) as f32 / fade).clamp(0.0, 1.0);
            if edge <= 0.0 {
                continue;
            }
            for row in y0..y1 {
                let i = (row * cw + col) as usize;
                let m = unsafe { *mbits.add(i) };
                put_text(unsafe { &mut *bits.add(i) }, m, c, a * edge);
            }
        }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (self.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    /// Copies a `w`×`h` window of the canvas starting `off` rows down.
    pub fn blit_from(&self, hdc: HDC, off: i32, w: i32, h: i32) {
        unsafe {
            let _ = BitBlt(hdc, 0, 0, w, h, Some(self.dc), 0, off, SRCCOPY);
        }
    }

    pub fn into_icon(self) -> Option<HICON> {
        unsafe {
            SelectObject(self.dc, self.old);
            let mask = CreateBitmap(self.w, self.h, 1, 1, None);
            let ii = ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: self.bmp,
            };
            let icon = CreateIconIndirect(&ii).ok();
            let _ = DeleteObject(mask.into());
            icon
        }
    }
}

/// GDI's DrawText misbehaves on huge strings (a pasted log, a whole file from
/// the clipboard), so nothing longer than a screenful is ever handed to it.
fn utf16_capped(s: &str) -> Vec<u16> {
    let s = &*crate::i18n::t(s);
    const MAX: usize = 4000;
    let mut t: Vec<u16> = s.encode_utf16().take(MAX).collect();
    if t.len() == MAX {
        // never end on half of a surrogate pair
        if t.last().is_some_and(|c| (0xD800..0xDC00).contains(c)) {
            t.pop();
        }
        t.push('…' as u16);
    }
    t
}
/// Smooth Hermite interpolation between `edge0` and `edge1`.
#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 0 at an edge, rising smoothly to 1 at `w` px in (1 everywhere if `w` is 0).
fn edge_ramp(d: f32, w: f32) -> f32 {
    if w <= 0.0 {
        return 1.0;
    }
    let t = (d / w).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
