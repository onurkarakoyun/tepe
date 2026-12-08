//! The island's new look ("Yeni" in Ayarlar › Görünüm): pure black, a quiet
//! status line on top (date, Nova's eyes, the time), round dials on Genel, the
//! album art bleeding in from the edge on Müzik, a big counter on Yapılacaklar,
//! a ruler on the focus timer and a day line on the calendar.
//!
//! A child of `overlay`, so it draws with the same canvas, fonts and hit list.

use super::*;

/// Warm light used behind the dials.
const EMBER: u32 = 0xE8743B;
const SOFT: u32 = 0xF7B08C;

/// The content box of a tab, in island pixels.
#[derive(Clone, Copy)]
pub(super) struct Area {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Area {
    fn w(&self) -> i32 {
        self.r - self.l
    }
    fn h(&self) -> i32 {
        self.b - self.t
    }
}

fn hit(hits: &mut Vec<(RECT, Hit)>, x: i32, y: i32, w: i32, h: i32, k: Hit) {
    hits.push((RECT { left: x, top: y, right: x + w, bottom: y + h }, k));
}

/// A rounded button; `primary` is the white one.
#[allow(clippy::too_many_arguments)]
fn button(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, x: i32, y: i32, w: i32, h: i32, label: &str, primary: bool, k: Hit, ae: f32) {
    if primary {
        c.fill_rrect(x as f32, y as f32, w as f32, h as f32, h as f32 / 2.0, WHITE, ae);
        c.text(x, y, w, h, label, &f.title, 0x101010, ae, Align::Center);
    } else {
        c.fill_rrect(x as f32, y as f32, w as f32, h as f32, h as f32 / 2.0, WHITE, 0.11 * ae);
        c.text(x, y, w, h, label, &f.title, WHITE, ae * 0.92, Align::Center);
    }
    hit(hits, x, y, w, h, k);
}

/// A round play / pause button centered on (cx, cy).
#[allow(clippy::too_many_arguments)]
fn round_button(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, cx: i32, cy: i32, d: i32, glyph: &str, primary: bool, k: Hit, ae: f32) {
    let (x, y) = (cx - d / 2, cy - d / 2);
    let (bg, ba, fg) = if primary { (WHITE, 1.0, 0x101010) } else { (WHITE, 0.14, WHITE) };
    c.fill_rrect(x as f32, y as f32, d as f32, d as f32, d as f32 / 2.0, bg, ba * ae);
    c.text(x, y, d, d, glyph, &f.small_icon, fg, ae, Align::Center);
    hit(hits, x, y, d, d, k);
}

/// The status line across the top: date, Nova's eyes, volume and the time.
#[allow(clippy::too_many_arguments)]
pub(super) fn header(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, ex: i32, ew: i32, ae: f32, tab: Tab, md: Mood) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let lt = unsafe { GetLocalTime() };
    let pad = si(22);
    let (hy, hh) = (si(9), si(18));
    let mut date = upper(&format!("{} {:02} {}", crate::i18n::day(lt.wDayOfWeek as usize % 7), lt.wDay, crate::i18n::month((lt.wMonth as usize + 11) % 12)));
    if let Some(w) = extras::weather_text() {
        // the temperature only: the sky is on the Hava tab
        if let Some(t) = w.split_whitespace().next() {
            date = format!("{date} / {t}");
        }
    }
    c.text(ex + pad, hy, si(220), hh, &date, &f.caps, WHITE, ae * 0.6, Align::Left);

    // Nova, small, where a camera would be
    let cx = ex + ew / 2;
    draw_face(c, cx as f32, (hy + hh / 2) as f32, sf(1.05), md, ae, f);
    hit(hits, cx - si(18), 0, si(36), hy + hh + si(2), Hit::Face);

    // right: ••• (settings), the time, the PC's volume
    let dots_w = si(22);
    let dx = ex + ew - pad - dots_w;
    c.text(dx, hy - si(1), dots_w, hh, "•••", &f.caps_bold, WHITE, ae * 0.55, Align::Center);
    hit(hits, dx, 0, dots_w + si(6), hy + hh + si(4), Hit::Settings);
    let clock = format!("{:02}:{:02}", lt.wHour, lt.wMinute);
    let cw = c.measure(&clock, &f.caps_bold);
    let tx = dx - si(10) - cw;
    c.text(tx, hy, cw + 2, hh, &clock, &f.caps_bold, WHITE, ae * 0.85, Align::Left);

    let lv = *audio::LEVELS.lock().unwrap();
    let vw = si(78);
    let ic = si(16);
    let vx = tx - si(16) - vw - ic - si(4);
    let icon = if lv.muted { ICON_MUTE } else { ICON_VOL };
    c.text(vx, hy, ic, hh, icon, &f.small_icon, WHITE, ae * 0.55, Align::Center);
    hit(hits, vx, hy - si(3), ic, hh + si(6), Hit::Mute);
    let v = dragged(Hit::Vol(false)).unwrap_or(if lv.muted { 0.0 } else { lv.master });
    let x1 = vx + ic + si(4);
    slider(c, x1, hy, vw, hh, v, WHITE, ae * 0.75, sf(0.7));
    hit(hits, x1 - si(4), hy - si(3), vw + si(8), hh + si(6), Hit::Vol(false));

    // the calendar picks its view up here: a day line or the month
    if tab == Tab::Calendar && extras::has_calendar() {
        let month = UI.with(|u| u.borrow().cal_month);
        let sh = si(20);
        let mut x = vx - si(14);
        for (lbl, on, k) in [("Ay", month, Hit::CalView(true)), ("Gün", !month, Hit::CalView(false))] {
            let w = c.measure(lbl, &f.label) + si(18);
            x -= w;
            c.fill_rrect(x as f32, (hy - si(1)) as f32, w as f32, sh as f32, sh as f32 / 2.0, WHITE, if on { 0.9 } else { 0.1 } * ae);
            c.text(x, hy - si(1), w, sh, lbl, &f.label, if on { 0x101010 } else { WHITE }, ae, Align::Center);
            hit(hits, x, hy - si(1), w, sh, k);
            x -= si(4);
        }
    }
}

/// A dial: warm light inside, a faint ring and the part done in color.
fn dial(c: &mut Canvas, cx: f32, cy: f32, r: f32, unit: f32, frac: Option<f32>, col: u32, glow: u32, ae: f32) {
    c.radial(cx, cy + r * 0.25, r * 1.05, glow, 0.38 * ae);
    c.arc(cx, cy, r, 2.0 * unit, 0.0, 1.0, WHITE, 0.10 * ae);
    if let Some(fr) = frac {
        c.arc(cx, cy, r, 2.4 * unit, 0.0, fr.clamp(0.0, 1.0), col, 0.95 * ae);
    }
}

/// Genel: three dials, music, Claude and the focus timer.
#[allow(clippy::too_many_arguments)]
pub(super) fn home(
    c: &mut Canvas,
    f: &Fonts,
    hits: &mut Vec<(RECT, Hit)>,
    dpi: u32,
    a: Area,
    ae: f32,
    media: &Option<Media>,
    cover: Option<&Cover>,
    sessions: &[Session],
    accent: u32,
) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let gap = si(10);
    let cw = (a.w() - gap * 2) / 3;
    let h = a.h();
    for i in 0..3 {
        let x = a.l + i * (cw + gap);
        c.fill_rrect(x as f32, a.t as f32, cw as f32, h as f32, sf(20.0), WHITE, 0.04 * ae);
        let (cx, cy) = (x + cw / 2, a.t + h / 2);
        let r = (cw.min(h) / 2 - si(8)) as f32;
        let ri = r as i32;
        let top = cy - ri;
        let lab_y = top + si(16);
        match i {
            0 => {
                let frac = media.as_ref().filter(|m| m.end > 0).map(|m| position(m) as f32 / m.end as f32);
                dial(c, cx as f32, cy as f32, r, sf(1.0), frac, lerp_color(accent, WHITE, 0.25), lerp_color(accent, EMBER, 0.5), ae);
                match media {
                    Some(m) => {
                        let cs = si(30);
                        draw_cover(c, cover, (cx - cs / 2) as f32, (lab_y - si(2)) as f32, cs as f32, sf(8.0), false, &f.icon, ae);
                        let tw = ri * 2 - si(34);
                        let ty = lab_y + cs + si(4);
                        if c.measure(&m.title, &f.title) <= tw {
                            c.text(cx - tw / 2, ty, tw, si(20), &m.title, &f.title, WHITE, ae, Align::Center);
                        } else {
                            scroll_text(c, cx - tw / 2, ty, tw, si(20), &m.title, &f.title, WHITE, ae, dpi);
                        }
                        c.text(cx - tw / 2, ty + si(18), tw, si(16), &m.artist, &f.small, WHITE, ae * 0.6, Align::Center);
                        let g = if m.playing { ICON_PAUSE } else { ICON_PLAY };
                        round_button(c, f, hits, cx, cy + ri - si(24), si(26), g, false, Hit::Media(Cmd::Toggle), ae);
                    }
                    None => {
                        c.text(x, lab_y, cw, si(14), &upper("Müzik"), &f.caps, WHITE, ae * 0.55, Align::Center);
                        c.text(x, cy - si(16), cw, si(32), ICON_MUSIC, &f.icon_big, WHITE, ae * 0.5, Align::Center);
                        c.text(x, cy + si(16), cw, si(16), "Çalmıyor", &f.small, WHITE, ae * 0.5, Align::Center);
                    }
                }
                hit(hits, x, a.t, cw, h, Hit::Tab(Tab::Music));
            }
            1 => {
                let st = headline(sessions).or(sessions.first()).map(|s| s.state);
                let col = match st {
                    Some(CState::Working) => 0xE8916A,
                    Some(CState::Permission) => 0xF29D2E,
                    Some(CState::Done) => 0x6CCB5F,
                    _ => SOFT,
                };
                let us = crate::usage::USAGE.lock().unwrap().clone();
                let frac = us.ready.then_some(us.window_pct);
                dial(c, cx as f32, cy as f32, r, sf(1.0), frac, col, EMBER, ae);
                c.text(x, lab_y, cw, si(14), "CLAUDE", &f.caps, WHITE, ae * 0.55, Align::Center);
                let big = if us.ready { format!("%{:.0}", us.window_pct * 100.0) } else { sessions.len().to_string() };
                c.text(x, cy - si(30), cw, si(46), &big, &f.mid, WHITE, ae, Align::Center);
                let sub = if us.ready { "5 saatlik limit" } else { "oturum" };
                c.text(x, cy + si(10), cw, si(16), sub, &f.small, WHITE, ae * 0.55, Align::Center);
                let line = match headline(sessions).or(sessions.first()) {
                    Some(s) => match s.state {
                        CState::Working => "Çalışıyor",
                        CState::Permission => "İzin bekliyor",
                        CState::Done => "Bitti",
                        CState::Idle => "Boşta",
                    },
                    None if claude::hooks_installed() => "Boşta",
                    None => "Bağlı değil",
                };
                let lw = c.measure(line, &f.label) + si(18);
                let (lx, ly) = (cx - lw / 2, cy + ri - si(34));
                c.fill_rrect(lx as f32, ly as f32, lw as f32, si(20) as f32, sf(10.0), col, 0.16 * ae);
                c.text(lx, ly, lw, si(20), line, &f.label, col, ae, Align::Center);
                hit(hits, x, a.t, cw, h, Hit::Tab(Tab::Claude));
            }
            _ => {
                let tm = extras::TIMER.lock().unwrap();
                let (active, running, rem, total) = (tm.active(), tm.running(), tm.remaining(), tm.total);
                drop(tm);
                let fm = UI.with(|u| u.borrow().focus_min);
                let frac = (active && !total.is_zero()).then(|| 1.0 - rem.as_secs_f32() / total.as_secs_f32());
                dial(c, cx as f32, cy as f32, r, sf(1.0), frac, SOFT, EMBER, ae);
                c.text(x, lab_y, cw, si(14), &upper("Odak"), &f.caps, WHITE, ae * 0.55, Align::Center);
                let big = if active { fmt_dur(rem + Duration::from_millis(999)) } else { format!("{fm}:00") };
                c.text(x, cy - si(30), cw, si(46), &big, &f.mid, WHITE, ae, Align::Center);
                let sub = if running {
                    "Odaktasın"
                } else if active {
                    "Duraklatıldı"
                } else {
                    "Başlamaya hazır"
                };
                c.text(x, cy + si(10), cw, si(16), sub, &f.small, WHITE, ae * 0.55, Align::Center);
                let (g, k) = if active { (if running { ICON_PAUSE } else { ICON_PLAY }, Hit::TimerToggle) } else { (ICON_PLAY, Hit::TimerStart(fm)) };
                round_button(c, f, hits, cx, cy + ri - si(24), si(26), g, false, k, ae);
                hit(hits, x, a.t, cw, h, Hit::Tab(Tab::Timer));
            }
        }
    }
}

/// Müzik: the cover fills the left side and fades into the black.
#[allow(clippy::too_many_arguments)]
pub(super) fn music(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, ex: i32, a: Area, ae: f32, media: &Option<Media>, cover: Option<&Cover>, accent: u32, lyrics_on: bool) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    // the art: from the island's top-left corner down to the content's bottom
    let s = a.b as f32;
    match cover {
        Some(cv) => c.image(cv, ex as f32, 0.0, s, 0.0, ae),
        None => {
            c.fill_rrect_grad(ex as f32, 0.0, s, s, 0.0, lerp_color(accent, WHITE, 0.15), lerp_color(accent, BLACK, 0.55), ae);
            c.text(ex, 0, s as i32, s as i32, ICON_MUSIC, &f.sym_big, WHITE, ae * 0.5, Align::Center);
        }
    }
    // fade it out to the right and a little under the status line
    c.fade_h(ex as f32 + s * 0.42, 0.0, s * 0.58 + 1.0, s, BLACK, 0.0, ae);
    c.fade_h(ex as f32, 0.0, s * 0.42 + 1.0, si(28) as f32, BLACK, 0.35 * ae, 0.35 * ae);

    let rx = ex + (s * 0.86) as i32;
    let rw = a.r - rx;
    let Some(m) = media else {
        c.text(rx, a.t + si(20), rw, si(28), "Şu an bir şey çalmıyor", &f.hero, WHITE, ae * 0.8, Align::Left);
        c.text(rx, a.t + si(52), rw, si(18), "Spotify ya da tarayıcıda bir şey aç; burada görünür.", &f.sub, WHITE, ae * 0.5, Align::Left);
        return;
    };
    let pos = position(m);
    let lyr = if lyrics_on { lyrics::at(pos) } else { None };
    let small = if m.artist.trim().is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
    let (big, next) = match &lyr {
        Some((cur, next)) if !cur.trim().is_empty() => (cur.clone(), next.clone()),
        _ => (m.title.clone(), m.artist.clone()),
    };
    let lyric_mode = lyr.as_ref().is_some_and(|(cur, _)| !cur.trim().is_empty());
    let line1 = if lyric_mode { small } else { upper(&m.app.trim_end_matches(".exe").to_string()) };
    scroll_text(c, rx, a.t - si(2), rw, si(18), &line1, &f.label, WHITE, ae * 0.7, dpi);
    let bh = si(58);
    c.text_wrap(rx, a.t + si(18), rw, bh, 0, &big, &f.hero, WHITE, ae, si(6));
    let used = c.measure_wrap(&big, &f.hero, rw).min(bh);
    scroll_text(c, rx, a.t + si(20) + used, rw, si(18), &next, &f.sub, WHITE, ae * 0.5, dpi);

    // timeline
    let ty = a.b - si(52);
    if m.end > 0 {
        let drag = dragged(Hit::Seek);
        let frac = drag.unwrap_or(pos as f32 / m.end as f32);
        let shown = drag.map_or(pos, |v| (m.end as f64 * v as f64) as i64);
        let tw0 = si(38);
        c.text(rx, ty, tw0, si(18), &fmt_time(shown), &f.caps, WHITE, ae * 0.6, Align::Left);
        c.text(a.r - tw0, ty, tw0, si(18), &format!("-{}", fmt_time((m.end - shown).max(0))), &f.caps, WHITE, ae * 0.6, Align::Right);
        let (x0, w0) = (rx + tw0 + si(4), rw - tw0 * 2 - si(8));
        slider(c, x0, ty - si(1), w0, si(20), frac, WHITE, ae, sf(0.85));
        hit(hits, x0, ty - si(4), w0, si(26), Hit::Seek);
    }
    // controls in the middle, the song's own volume on the right
    let cy = a.b - si(16);
    let mid = rx + rw / 2 - si(30);
    let play = if m.playing { ICON_PAUSE } else { ICON_PLAY };
    for (dx, g, cmd, d, primary) in [(-si(44), ICON_PREV, Cmd::Prev, si(28), false), (0, play, Cmd::Toggle, si(32), true), (si(44), ICON_NEXT, Cmd::Next, si(28), false)] {
        if primary {
            round_button(c, f, hits, mid + dx, cy, d, g, true, Hit::Media(cmd), ae);
        } else {
            c.text(mid + dx - d / 2, cy - d / 2, d, d, g, &f.icon, WHITE, ae * 0.85, Align::Center);
            hit(hits, mid + dx - d / 2, cy - d / 2, d, d, Hit::Media(cmd));
        }
    }
    let lv = *audio::LEVELS.lock().unwrap();
    if let Some(v) = dragged(Hit::Vol(true)).or(lv.app) {
        let vw = si(64);
        let vx = a.r - vw;
        c.text(vx - si(20), cy - si(10), si(18), si(20), ICON_VOL, &f.small_icon, WHITE, ae * 0.55, Align::Center);
        slider(c, vx, cy - si(10), vw, si(20), v, WHITE, ae * 0.85, sf(0.8));
        hit(hits, vx - si(4), cy - si(12), vw + si(8), si(24), Hit::Vol(true));
    }
}

/// Yapılacaklar: a big "done/all" on the left, the list on the right.
pub(super) fn todo(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let ts = crate::todo::all();
    let ord = crate::todo::sorted(&ts);
    let (today, now) = extras::today();
    let done = ts.iter().filter(|t| t.done).count();
    let late = ts.iter().filter(|t| !t.done && todo_due(t, today, now).1 == 0xFF6B6B).count();

    // ---- the counter
    let lw = si(150);
    c.text(a.l, a.t - si(2), lw, si(16), &upper("Yapılacak"), &f.caps, WHITE, ae * 0.55, Align::Left);
    let big = format!("{done}/{}", ts.len());
    c.text(a.l - si(3), a.t + si(10), lw + si(10), si(70), &big, &f.huge, WHITE, ae, Align::Left);
    let n = ts.len().clamp(1, 8);
    let filled = if ts.is_empty() { 0 } else { ((done as f32 / ts.len() as f32) * n as f32).round() as usize };
    let sg = si(5);
    let sw = (si(120) - sg * (n as i32 - 1)) / n as i32;
    for k in 0..n {
        let x = a.l + k as i32 * (sw + sg);
        c.fill_rrect(x as f32, (a.t + si(86)) as f32, sw as f32, sf(3.0), sf(1.5), WHITE, if k < filled { 0.95 } else { 0.18 } * ae);
    }
    let sub = if late > 0 { format!("{late} gecikmiş") } else if ts.len() > done { format!("{} kaldı", ts.len() - done) } else { "Hepsi tamam".into() };
    c.text(a.l, a.t + si(96), lw, si(18), &sub, &f.sub, if late > 0 { 0xFF8A80 } else { WHITE }, ae * if late > 0 { 1.0 } else { 0.55 }, Align::Left);

    // ---- the list
    let rx = a.l + lw + si(18);
    let rw = a.r - rx;
    c.fill_rrect((rx - si(10)) as f32, a.t as f32, 1.0, a.h() as f32, 0.0, WHITE, 0.08 * ae);
    let ah = si(30);
    let ay = a.b - ah;
    if ts.is_empty() {
        c.text(rx, a.t + si(8), rw, si(22), "Yapılacak yok", &f.title, WHITE, ae * 0.9, Align::Left);
        c.text(rx, a.t + si(30), rw, si(18), "Yazınca tarih ve saat seçersin; zamanı gelince hatırlatırım", &f.sub, WHITE, ae * 0.5, Align::Left);
    } else {
        let rh = si(30);
        let per = ((ay - si(6) - a.t) / rh).max(1) as usize;
        let start = UI.with(|u| u.borrow().list_scroll).min(ord.len().saturating_sub(per));
        UI.with(|u| u.borrow_mut().list_len = ord.len().saturating_sub(per));
        for (k, &i) in ord.iter().enumerate().skip(start).take(per) {
            let t = &ts[i];
            let y = a.t + (k - start) as i32 * rh;
            let h = rh - si(4);
            let d = si(18);
            let (bx, by) = (rx, y + (h - d) / 2);
            if t.done {
                c.fill_rrect(bx as f32, by as f32, d as f32, d as f32, d as f32 / 2.0, WHITE, 0.92 * ae);
                c.text(bx, by, d, d, ICON_CHECK, &f.small_icon, 0x101010, ae, Align::Center);
            } else {
                c.stroke_rrect(bx as f32, by as f32, d as f32, d as f32, d as f32 / 2.0, sf(1.5), WHITE, 0.6 * ae);
            }
            hit(hits, rx - si(4), y, d + si(10), h, Hit::TodoToggle(i));
            let (lbl, col) = todo_due(t, today, now);
            let lbw = if lbl.is_empty() { 0 } else { c.measure(&lbl, &f.caps) + si(10) };
            let xw = si(24);
            let tx = rx + d + si(12);
            let tw = rw - d - si(12) - lbw - xw - si(4);
            scroll_text(c, tx, y, tw, h, &t.text, &f.body, WHITE, ae * if t.done { 0.4 } else { 0.95 }, dpi);
            if t.done {
                let sw2 = c.measure(&t.text, &f.body).min(tw);
                c.fill_rrect(tx as f32, (y + h / 2) as f32, sw2 as f32, sf(1.2), 0.0, WHITE, 0.45 * ae);
            }
            if lbw > 0 {
                c.text(a.r - xw - lbw, y, lbw, h, &upper(&lbl), &f.caps, col, ae * 0.9, Align::Right);
            }
            c.text(a.r - xw, y, xw, h, ICON_CLEAR, &f.small_icon, WHITE, ae * 0.35, Align::Center);
            hit(hits, a.r - xw, y, xw, h, Hit::TodoDel(i));
        }
    }
    c.fill_rrect(rx as f32, ay as f32, rw as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.08 * ae);
    c.text(rx + si(12), ay, si(20), ah, "\u{E710}", &f.small_icon, WHITE, ae * 0.8, Align::Left);
    c.text(rx + si(34), ay, rw - si(44), ah, "Yapılacak ekle…", &f.sub, WHITE, ae * 0.5, Align::Left);
    let r = RECT { left: rx, top: ay, right: a.r, bottom: ay + ah };
    hits.push((r, Hit::TodoAdd));
    UI.with(|u| u.borrow_mut().ask_rect = r);
}

/// Odak: the time, big, buttons beside it and a ruler to pick the length.
pub(super) fn focus(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let tm = extras::TIMER.lock().unwrap();
    let (active, running, rem, total) = (tm.active(), tm.running(), tm.remaining(), tm.total);
    drop(tm);
    let fm = UI.with(|u| u.borrow().focus_min);
    // the ruler maps 0..60 minutes; dragging it shows the pick right away
    let pick = dragged(Hit::FocusDial).map(|v| ((v * 60.0).round() as u64).max(1));
    let big = match pick {
        Some(m) => format!("{m}:00"),
        None if active => fmt_dur(rem + Duration::from_millis(999)),
        None => format!("{fm}:00"),
    };
    c.text(a.l - si(3), a.t - si(8), si(300), si(72), &big, &f.huge, WHITE, ae, Align::Left);
    let lt = unsafe { GetLocalTime() };
    let sub = if running {
        let end = lt.wHour as u64 * 60 + lt.wMinute as u64 + (rem.as_secs() + 59) / 60;
        format!("Bitiş {:02}:{:02}", end / 60 % 24, end % 60)
    } else if active {
        "Duraklatıldı".to_string()
    } else {
        "Süreyi cetvelden seç".to_string()
    };
    c.text(a.l, a.t + si(60), si(300), si(18), &sub, &f.sub, WHITE, ae * 0.55, Align::Left);

    // buttons, right-aligned
    let (bh, gap) = (si(34), si(8));
    let by = a.t + si(10);
    let mut x = a.r;
    let mut put = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>, label: &str, primary: bool, k: Hit| {
        let w = c.measure(label, &f.title) + si(34);
        x -= w;
        button(c, f, hits, x, by, w, bh, label, primary, k, ae);
        x -= gap;
    };
    if active {
        put(c, hits, if running { "Duraklat" } else { "Devam et" }, true, Hit::TimerToggle);
        put(c, hits, "Durdur", false, Hit::TimerReset);
        put(c, hits, "+5 dk", false, Hit::TimerAdd(5));
    } else {
        put(c, hits, "Başlat", true, Hit::TimerStart(fm));
    }

    // the ruler
    let (hl, hw) = (a.l, a.w());
    let ry = a.b - si(34);
    let xm = |m: f32| hl as f32 + (0.02 + 0.96 * m / 60.0) * hw as f32;
    let cur = match pick {
        Some(m) => m as f32,
        None if active => rem.as_secs_f32() / 60.0,
        None => fm as f32,
    };
    for m in 0..=60 {
        let (th, ta) = if m % 10 == 0 {
            (si(12), 0.55)
        } else if m % 5 == 0 {
            (si(8), 0.32)
        } else {
            (si(5), 0.18)
        };
        let on = (m as f32) <= cur;
        let x = xm(m as f32);
        c.fill_rrect(x - sf(0.6), (ry + si(12) - th) as f32, sf(1.2), th as f32, 0.0, if on { SOFT } else { WHITE }, if on { 0.85 } else { ta } * ae);
        if m % 10 == 0 {
            c.text(x as i32 - si(14), ry + si(15), si(28), si(14), &m.to_string(), &f.caps, WHITE, ae * 0.5, Align::Center);
        }
    }
    let mx = xm(cur.min(60.0));
    c.fill_rrect(mx - sf(1.2), (ry - si(6)) as f32, sf(2.4), si(20) as f32, sf(1.2), WHITE, ae);
    let _ = total;
    hit(hits, hl, ry - si(10), hw, si(40), Hit::FocusDial);
}

/// Takvim, day view: the next thing on top, today's events on a time line.
pub(super) fn agenda(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let (today, now) = extras::today();
    let evs = extras::EVENTS.lock().unwrap().clone();
    let loading = evs.is_none();
    let evs = evs.unwrap_or_default();
    let next = extras::next_event();

    // ---- the next event
    match &next {
        Some(n) => {
            let until = match n.min {
                Some(m) => (n.day - today) * 1440 + m as i64 - now as i64,
                None => (n.day - today) * 1440 - now as i64,
            };
            let when = if until <= 0 {
                "Şimdi".to_string()
            } else if until < 60 {
                format!("{until} dk sonra")
            } else if until < 1440 {
                format!("{} sa {} dk sonra", until / 60, until % 60)
            } else {
                format!("{} gün sonra", (until + 1439) / 1440)
            };
            c.text(a.l, a.t - si(2), a.w() / 2, si(16), &upper(&format!("Sıradaki · {when}")), &f.caps, WHITE, ae * 0.55, Align::Left);
            scroll_text(c, a.l, a.t + si(16), a.w() - si(150), si(32), &n.title, &f.hero, WHITE, ae, dpi);
            let day = match n.day - today {
                0 => "Bugün".to_string(),
                1 => "Yarın".to_string(),
                _ => {
                    let (_, m, d) = extras::civil_from_days(n.day);
                    format!("{d} {}", crate::i18n::month_full((m - 1) as usize))
                }
            };
            let tm = n.min.map_or("Tüm gün".to_string(), |m| format!("{:02}:{:02}", m / 60, m % 60));
            c.text(a.r - si(160), a.t - si(2), si(160), si(16), &upper(&day), &f.caps, WHITE, ae * 0.55, Align::Right);
            c.text(a.r - si(200), a.t + si(12), si(200), si(44), &tm, &f.mid, WHITE, ae, Align::Right);
        }
        None => {
            let msg = if loading { "Takvim alınıyor…" } else { "Yaklaşan etkinlik yok" };
            c.text(a.l, a.t - si(2), a.w(), si(16), &upper("Sıradaki"), &f.caps, WHITE, ae * 0.55, Align::Left);
            c.text(a.l, a.t + si(16), a.w(), si(32), msg, &f.hero, WHITE, ae * 0.7, Align::Left);
        }
    }

    // ---- today's line: 08:00 to midnight (earlier if something starts before)
    let todays: Vec<&extras::Event> = evs.iter().filter(|e| e.day == today && e.min.is_some()).collect();
    let first = todays.iter().filter_map(|e| e.min).min().unwrap_or(8 * 60).min(now).min(8 * 60);
    let h0 = (first / 60).clamp(0, 20);
    let h1 = 24;
    let span = ((h1 - h0) * 60) as f32;
    let ly = a.b - si(32);
    let xm = |m: i32| a.l as f32 + (m - h0 * 60) as f32 / span * a.w() as f32;
    c.fill_rrect(a.l as f32, ly as f32, a.w() as f32, sf(1.0), 0.0, WHITE, 0.18 * ae);
    let step = if h1 - h0 > 12 { 4 } else { 2 };
    let mut hh = h0;
    while hh <= h1 {
        let x = xm(hh * 60) as i32;
        c.fill_rrect(x as f32, (ly - si(3)) as f32, sf(1.0), si(7) as f32, 0.0, WHITE, 0.3 * ae);
        let al = if hh == h0 { Align::Left } else if hh == h1 { Align::Right } else { Align::Center };
        let lx = match al {
            Align::Left => x,
            Align::Right => x - si(44),
            Align::Center => x - si(22),
        };
        c.text(lx, ly + si(8), si(44), si(14), &format!("{:02}:00", hh % 24), &f.caps, WHITE, ae * 0.45, al);
        hh += step;
    }
    let next_key = next.as_ref().map(|n| (n.day, n.min, n.title.clone()));
    for e in &todays {
        let m = e.min.unwrap_or(0);
        let (x0, x1) = (xm(m), xm((m + 60).min(h1 * 60)));
        let is_next = next_key.as_ref().is_some_and(|k| k.0 == e.day && k.1 == e.min && k.2 == e.title);
        let past = m + 60 < now;
        let col = extras::CAL_COLORS[e.cal % extras::CAL_COLORS.len()];
        let (bc, ba) = if is_next { (WHITE, 0.95) } else if past { (WHITE, 0.16) } else { (col, 0.55) };
        c.fill_rrect(x0, (ly - si(10)) as f32, (x1 - x0).max(sf(6.0)), si(20) as f32, sf(6.0), bc, ba * ae);
    }
    // now
    if now >= h0 * 60 {
        let x = xm(now);
        c.fill_rrect(x - sf(0.8), (ly - si(16)) as f32, sf(1.6), si(32) as f32, sf(0.8), SOFT, ae);
    }
    let _ = hits;
}
