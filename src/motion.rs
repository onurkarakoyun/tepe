//! Motion for the island's controls, after liquid-glass UI: values that follow
//! their target on springs, a selection that travels between options as a lens
//! of glass, switches whose knob swells into a lens as it crosses, and buttons
//! that swell under the cursor and when pressed.
//!
//! Every animated value is keyed (`key`), so a control only has to say where it
//! wants to be each frame; the springs keep the island redrawing (T_TABS) while
//! anything still moves and let it rest when all is still.

use super::*;
use std::cell::Cell;
use std::collections::HashMap;

thread_local! {
    static SPRINGS: RefCell<HashMap<u64, (Spring, Instant)>> = RefCell::new(HashMap::new());
    static MOVED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// where the cursor is over the island (island pixels), and when a press began there
    static MOUSE: Cell<Option<POINT>> = const { Cell::new(None) };
    static PRESS: Cell<Option<(POINT, Instant)>> = const { Cell::new(None) };
    static HOVER: Cell<Option<(i32, i32, i32, i32)>> = const { Cell::new(None) };
}

/// Whether the cursor moved onto another control (or off one).
pub(super) fn hover_changed(r: Option<RECT>) -> bool {
    let r = r.map(|r| (r.left, r.top, r.right, r.bottom));
    HOVER.with(|c| c.replace(r)) != r
}

pub(super) const SLIDE: (f32, f32) = (14.0, 0.75);
pub(super) const PRESS_SPRING: (f32, f32) = (16.0, 0.6);

/// A stable key from a name and a number (an option's index, a row).
pub(super) fn key(tag: &str, n: u64) -> u64 {
    // FNV-1a
    let mut h: u64 = 0xcbf29ce484222325;
    for b in tag.bytes().chain(n.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// `target`, followed on a spring. A value not drawn for a while (a page
/// that was away, the island closed) starts where it should be: no motion.
pub(super) fn follow(key: u64, target: f32, (omega, zeta): (f32, f32)) -> f32 {
    let now = Instant::now();
    let (x, moving) = SPRINGS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 512 {
            m.retain(|_, (_, t)| now.duration_since(*t).as_secs_f32() < 5.0);
        }
        let e = m.entry(key).or_insert((Spring { x: target, v: 0.0 }, now));
        let dt = now.duration_since(e.1).as_secs_f32();
        e.1 = now;
        if dt > 0.25 {
            e.0 = Spring { x: target, v: 0.0 };
            return (target, false);
        }
        let moving = e.0.step(target, omega, zeta, dt.max(0.001));
        (e.0.x, moving)
    });
    if moving {
        MOVED_AT.with(|c| c.set(Some(now)));
        unsafe {
            let _ = SetTimer(Some(state::overlay()), T_TABS, 15, None);
        }
    }
    x
}

/// Whether some spring moved in the last frames (keeps T_TABS alive).
pub(super) fn live() -> bool {
    MOVED_AT.with(|c| c.get()).is_some_and(|t| t.elapsed().as_secs_f32() < 0.1)
}

pub(super) fn set_mouse(p: Option<POINT>) {
    MOUSE.with(|c| c.set(p));
}

pub(super) fn set_press(p: Option<POINT>) {
    PRESS.with(|c| c.set(p.map(|p| (p, Instant::now()))));
}

fn inside(p: POINT, x: f32, y: f32, w: f32, h: f32) -> bool {
    (p.x as f32) >= x && (p.x as f32) < x + w && (p.y as f32) >= y && (p.y as f32) < y + h
}

/// 0..1 (overshooting a little): how much a button at this rect swells, from
/// the cursor resting on it and, more, from a press (held at least a moment so
/// a quick click still shows).
pub(super) fn swell(key: u64, x: f32, y: f32, w: f32, h: f32) -> f32 {
    let hover = MOUSE.with(|c| c.get()).is_some_and(|p| inside(p, x, y, w, h));
    let press = PRESS.with(|c| c.get()).is_some_and(|(p, t)| inside(p, x, y, w, h) && t.elapsed().as_secs_f32() < 0.35);
    if press {
        // keep the frames coming while the press is held in
        MOVED_AT.with(|c| c.set(Some(Instant::now())));
        unsafe {
            let _ = SetTimer(Some(state::overlay()), T_TABS, 15, None);
        }
    }
    follow(key, if press { 1.0 } else if hover { 0.45 } else { 0.0 }, PRESS_SPRING)
}

/// A button's rect grown by its swell, about its center.
pub(super) fn swollen(x: f32, y: f32, w: f32, h: f32, p: f32) -> (f32, f32, f32, f32) {
    let p = p.clamp(-0.12, 1.15);
    let (w2, h2) = (w * (1.0 + 0.08 * p) + h * 0.12 * p, h * (1.0 + 0.16 * p));
    (x + (w - w2) / 2.0, y + (h - h2) / 2.0, w2, h2)
}

/// The travelling selection of a group of options.
#[derive(Clone, Copy)]
pub(super) struct Sel {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    /// 0 at rest (a flat highlight), 1 while it travels (a clear lens)
    pub pc: f32,
}

impl Sel {
    /// How much of the option at this rect the selection covers, 0..1: for
    /// the label's color (dark on the white highlight, light elsewhere).
    pub fn cover(&self, x: f32, _y: f32, w: f32, _h: f32) -> f32 {
        let l = self.x.max(x);
        let r = (self.x + self.w).min(x + w);
        // while it travels the highlight is clear glass: no dark label under it
        ((r - l) / w.min(self.w).max(1.0)).clamp(0.0, 1.0) * (1.0 - self.pc)
    }
}

/// Where the selection of the group `tag` is this frame, given every option's
/// rect and the selected one. `r` is its corner radius (`None`: a pill).
pub(super) fn select(tag: &str, rects: &[(f32, f32, f32, f32)], sel: Option<usize>, r: Option<f32>) -> Option<Sel> {
    let (tx, ty, tw, th) = *rects.get(sel?)?;
    let k = key(tag, 0);
    let x = follow(k ^ 1, tx, SLIDE);
    let y = follow(k ^ 2, ty, SLIDE);
    let w = follow(k ^ 3, tw, SLIDE);
    let h = follow(k ^ 4, th, SLIDE);
    let traveling = (x - tx).abs() > tw * 0.06 || (y - ty).abs() > th * 0.06;
    let p = follow(k ^ 5, if traveling { 1.0 } else { 0.0 }, PRESS_SPRING);
    let pc = p.clamp(0.0, 1.0);
    let p = p.clamp(-0.12, 1.15);
    // it swells as it goes: a little wider, more taller (TRAVEL_W / TRAVEL_H)
    let (w2, h2) = (w * (1.0 + 0.12 * p), h * (1.0 + 0.35 * p));
    let (x2, y2) = (x + (w - w2) / 2.0, y + (h - h2) / 2.0);
    let r = r.map_or(h2 / 2.0, |r| r * (1.0 + 0.35 * p)).min(h2 / 2.0).min(w2 / 2.0);
    Some(Sel { x: x2, y: y2, w: w2, h: h2, r, pc })
}

/// The highlight under the labels: as before at rest, fading out as it
/// becomes the lens. `solid`: the white highlight (dark text on it);
/// otherwise a tint of `color` at `alpha`.
pub(super) fn sel_under(c: &mut Canvas, s: &Sel, solid: bool, color: u32, alpha: f32, ae: f32) {
    let k = 1.0 - s.pc;
    if k <= 0.0 {
        return;
    }
    if solid {
        c.solid(s.x, s.y, s.w, s.h, s.r, color, alpha * ae * k);
    } else {
        c.fill_rrect(s.x, s.y, s.w, s.h, s.r, color, alpha * ae * k);
    }
}

/// The lens over the labels while the selection travels: it magnifies and
/// bends what it passes. `unit` is one 96-dpi px.
pub(super) fn sel_over(c: &mut Canvas, s: &Sel, unit: f32, ae: f32) {
    if s.pc < 0.02 {
        return;
    }
    c.lens(s.x, s.y, s.w, s.h, s.r, 0.12 * s.pc, lerp(1.5, 6.0, s.pc) * unit, ae);
}

/// An on/off switch whose knob glides over and swells into a clear lens as it
/// crosses the track, then settles. `key`: which switch.
#[allow(clippy::too_many_arguments)]
pub(super) fn switch(c: &mut Canvas, key: u64, x: f32, y: f32, w: f32, h: f32, on: bool, unit: f32, ae: f32) {
    let t = follow(key, if on { 1.0 } else { 0.0 }, SLIDE);
    let crossing = (t - if on { 1.0 } else { 0.0 }).abs() > 0.04;
    let p = follow(key ^ 0x5157, if crossing { 1.0 } else { 0.0 }, PRESS_SPRING);
    let (pc, p) = (p.clamp(0.0, 1.0), p.clamp(-0.12, 1.15));
    let tc = t.clamp(0.0, 1.0);
    // the track fills in as the knob comes over
    c.fill_rrect(x, y, w, h, h / 2.0, WHITE, lerp(0.16, 0.95, tc) * ae);
    let k = h - 4.0;
    let (kw, kh) = (k * (1.0 + 0.55 * p), k * (1.0 + 0.3 * p));
    let kx = lerp(x + 2.0, x + w - k - 2.0, t) + (k - kw) / 2.0;
    let ky = y + 2.0 + (k - kh) / 2.0;
    let knob = lerp_color(WHITE, 0x101010, tc);
    c.fill_rrect(kx, ky, kw, kh, kh / 2.0, knob, ae * (1.0 - pc));
    if pc >= 0.02 {
        c.lens(kx, ky, kw, kh, kh / 2.0, 0.08 * pc, lerp(1.0, 4.0, pc) * unit, ae);
    }
}

/// A view inside a tab (Gün/Ay, a page of the scores, the clock): returns
/// a number that changes when it does, so the content can slide in again.
pub(super) fn view_sig(u: &Ui) -> u64 {
    let mut s = key("view", u.cal_month as u64);
    s ^= key("draft", u.todo_draft.is_some() as u64);
    s ^= key("fb", u.fb_nav.len() as u64);
    s ^= key("fbsub", u.fb_sub as u64);
    s ^= key("tool", u.tool_view as u64);
    s ^= key("wx", u.wx_sub as u64);
    s ^= key("clock", (neo::home_clock() as u64) << 1 | u.clock_edit as u64);
    s
}
