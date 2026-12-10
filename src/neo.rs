//! The island's new look ("Yeni" in Ayarlar › Görünüm): pure black, a quiet
//! status line on top (date, Nova's eyes, the time), round dials on Genel, the
//! album art bleeding in from the edge on Müzik, a big counter on Yapılacaklar,
//! a ruler on the focus timer and a day line on the calendar.
//!
//! A child of `overlay`, so it draws with the same canvas, fonts and hit list.

use super::*;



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
    let p = super::motion::swell(super::motion::key(label, ((x as u64) << 20) ^ y as u64), x as f32, y as f32, w as f32, h as f32);
    let (bx, by, bw, bh) = super::motion::swollen(x as f32, y as f32, w as f32, h as f32, p);
    let (ix, iy, iw, ih) = (bx.round() as i32, by.round() as i32, bw.round() as i32, bh.round() as i32);
    if primary {
        c.solid(bx, by, bw, bh, bh / 2.0, WHITE, ae);
        c.text(ix, iy, iw, ih, label, &f.title, 0x101010, ae, Align::Center);
    } else {
        c.surface(bx, by, bw, bh, bh / 2.0, WHITE, 0.11 * ae);
        c.text(ix, iy, iw, ih, label, &f.title, WHITE, ae * 0.92, Align::Center);
    }
    hit(hits, x, y, w, h, k);
}

/// A segment of a small switch: solid white when on, glass (or faint) off.
fn pill(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, on: bool, ae: f32) {
    if on {
        c.solid(x as f32, y as f32, w as f32, h as f32, h as f32 / 2.0, WHITE, 0.92 * ae);
    } else {
        c.surface(x as f32, y as f32, w as f32, h as f32, h as f32 / 2.0, WHITE, 0.1 * ae);
    }
}

/// A round play / pause button centered on (cx, cy).
#[allow(clippy::too_many_arguments)]
fn round_button(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, cx: i32, cy: i32, d: i32, glyph: &str, primary: bool, k: Hit, ae: f32) {
    let (x, y) = (cx - d / 2, cy - d / 2);
    let p = super::motion::swell(super::motion::key(glyph, ((cx as u64) << 20) ^ cy as u64), x as f32, y as f32, d as f32, d as f32);
    let (bx, by, bw, bh) = super::motion::swollen(x as f32, y as f32, d as f32, d as f32, p);
    let (bg, ba, fg) = if primary { (WHITE, 1.0, 0x101010) } else { (WHITE, 0.14, WHITE) };
    if primary {
        c.solid(bx, by, bw, bh, bh / 2.0, bg, ba * ae);
    } else {
        c.surface(bx, by, bw, bh, bh / 2.0, bg, ba * ae);
    }
    c.text(bx.round() as i32, by.round() as i32, bw.round() as i32, bh.round() as i32, glyph, &f.small_icon, fg, ae, Align::Center);
    hit(hits, x, y, d, d, k);
}

/// The status line across the top: date, Nova's eyes, volume and the time.
#[allow(clippy::too_many_arguments)]
pub(super) fn header(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, ex: i32, ew: i32, ae: f32, tab: Tab, md: Mood, _eh: i32) {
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
    // the time opens Genel's big clock (and back to the cards)
    let big = tab == Tab::Home && home_clock();
    hit(hits, tx - si(4), 0, cw + si(8), hy + hh + si(4), Hit::HomeClock(!big));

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

    // a new Tepe is out: a green Güncelle button, left of the volume
    let mut left = vx;
    {
        use crate::update::Status;
        let (label, ready) = match crate::update::status() {
            Status::Available(_) => ("Güncelle", true),
            Status::Downloading(_) => ("İndiriliyor…", false),
            _ => ("", false),
        };
        if !label.is_empty() {
            let label = crate::i18n::t(label);
            let ph = si(20);
            let pw = c.measure(&label, &f.label) + si(32);
            let px = vx - si(14) - pw;
            let py = hy - si(1);
            let p = if ready { super::motion::swell(super::motion::key("update-btn", 0), px as f32, py as f32, pw as f32, ph as f32) } else { 0.0 };
            let (bx, by, bw, bh) = super::motion::swollen(px as f32, py as f32, pw as f32, ph as f32, p);
            if ready {
                c.solid(bx, by, bw, bh, bh / 2.0, 0x5BD68A, ae);
            } else {
                c.surface(bx, by, bw, bh, bh / 2.0, WHITE, 0.14 * ae);
            }
            let fg = if ready { 0x0B2A17 } else { WHITE };
            let (ix, iy, iw, ih) = (bx.round() as i32, by.round() as i32, bw.round() as i32, bh.round() as i32);
            c.text(ix + si(9), iy, si(14), ih, "\u{E896}", &f.small_icon, fg, ae, Align::Left);
            c.text(ix + si(24), iy, iw - si(28), ih, &label, &f.label, fg, ae, Align::Left);
            if ready {
                hit(hits, px, py - si(3), pw, ph + si(6), Hit::Update);
            }
            left = px;
        }
    }

    // the calendar picks its view up here (month view only; the day view has them itself)
    if tab == Tab::Calendar && extras::has_calendar() && UI.with(|u| u.borrow().cal_month) {
        let month = UI.with(|u| u.borrow().cal_month);
        let sh = si(20);
        let mut x = left - si(14);
        // + : a new event in Google Calendar
        x -= sh;
        c.fill_rrect(x as f32, (hy - si(1)) as f32, sh as f32, sh as f32, sh as f32 / 2.0, WHITE, ae);
        c.text(x, hy - si(1), sh, sh, "\u{E710}", &f.small_icon, 0x101010, ae, Align::Center);
        hit(hits, x, hy - si(1), sh, sh, Hit::CalAdd);
        x -= si(6);
        let opts = [("Ay", month, Hit::CalView(true)), ("Gün", !month, Hit::CalView(false))];
        let mut items = Vec::with_capacity(2);
        let mut rects = Vec::with_capacity(2);
        let mut sel_ix = None;
        for (idx, (lbl, on, k)) in opts.into_iter().enumerate() {
            let w = c.measure(lbl, &f.label) + si(18);
            x -= w;
            if on {
                sel_ix = Some(idx);
            }
            rects.push((x as f32, (hy - si(1)) as f32, w as f32, sh as f32));
            items.push((lbl, on, k, x, w));
            x -= si(4);
        }
        let sel = super::motion::select("cal-view", &rects, sel_ix, None);
        if let Some(s) = &sel {
            super::motion::sel_under(c, s, true, WHITE, 0.92, ae);
        }
        for (idx, (lbl, on, k, ix, w)) in items.into_iter().enumerate() {
            let (rx, ry, rw, rh) = rects[idx];
            if sel.is_none() || !on {
                pill(c, ix, hy - si(1), w, sh, sel.is_none() && on, ae);
            }
            let fg = match &sel {
                Some(s) => lerp_color(WHITE, 0x101010, s.cover(rx, ry, rw, rh)),
                None => if on { 0x101010 } else { WHITE },
            };
            c.text(ix, hy - si(1), w, sh, lbl, &f.label, fg, ae, Align::Center);
            hit(hits, ix, hy - si(1), w, sh, k);
        }
        if let Some(s) = &sel {
            super::motion::sel_over(c, s, sf(1.0), ae);
        }
    }
}

/// Genel's big-clock settings, kept in the registry.
pub(super) fn home_clock() -> bool {
    state::reg_dword(state::KEY, w!("HomeClock")).unwrap_or(0) != 0
}

fn clock_font_ix() -> usize {
    state::reg_dword(state::KEY, w!("ClockFont")).unwrap_or(0).min(4) as usize
}

fn clock_color_ix() -> usize {
    state::reg_dword(state::KEY, w!("ClockColor")).unwrap_or(0).min(9) as usize
}

/// 0..1 of the size slider.
fn clock_size() -> f32 {
    state::reg_dword(state::KEY, w!("ClockSize")).unwrap_or(70).min(100) as f32 / 100.0
}

pub(super) fn set_clock_size(v: f32) {
    state::set_reg_dword(state::KEY, w!("ClockSize"), (v.clamp(0.0, 1.0) * 100.0).round() as u32);
}

/// bold sans, narrow sans, serif, mono, handwriting
const CLOCK_FACES: [(&str, i32); 5] = [
    ("Segoe UI Variable Display", 700),
    ("Bahnschrift Condensed", 600),
    ("Georgia", 700),
    ("Consolas", 700),
    ("Segoe Script", 700),
];
/// nine colors and the album art's (the "wheel")
const CLOCK_COLORS: [u32; 9] = [WHITE, 0xF48FB1, 0xFF7A6B, 0xF7B08C, 0xF5D76E, 0x81C995, 0x5ED4C8, 0x8AB4F8, 0xB69CFF];

thread_local! {
    static CLOCK_FONTS: RefCell<Vec<((usize, i32), std::rc::Rc<Font>)>> = const { RefCell::new(Vec::new()) };
}

fn clock_font(face: usize, px: i32) -> std::rc::Rc<Font> {
    CLOCK_FONTS.with(|v| {
        let mut v = v.borrow_mut();
        if let Some((_, f)) = v.iter().find(|(k, _)| *k == (face, px)) {
            return f.clone();
        }
        let (name, weight) = CLOCK_FACES[face];
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let f = std::rc::Rc::new(Font::new(px, weight, PCWSTR(wide.as_ptr())));
        if v.len() > 12 {
            v.remove(0);
        }
        v.push(((face, px), f.clone()));
        f
    })
}

/// Genel: Claude, the song, open to-dos (when any) and the next calendar event
/// side by side, each a colored card; or, picked from the header's clock, one
/// big clock you can restyle.
#[allow(clippy::too_many_arguments)]
pub(super) fn home(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32, media: &Option<Media>, cover: Option<&Cover>, accent: u32) {
    if home_clock() {
        return big_clock(c, f, hits, dpi, a, ae, accent);
    }
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let gap = si(8);
    let ts = crate::todo::all();
    let open: Vec<_> = ts.iter().filter(|t| !t.done).collect();
    let has_todo = !open.is_empty();
    let n = if has_todo { 4 } else { 3 };
    let avail = a.w() - gap * (n - 1);
    let total = 1.0 + 1.3 + if has_todo { 1.25 } else { 0.0 } + 1.25;
    let cw_claude = (avail as f32 * 1.0 / total) as i32;
    let cw_music = (avail as f32 * 1.3 / total) as i32;
    let cw_todo = if has_todo { (avail as f32 * 1.25 / total) as i32 } else { 0 };
    let h = a.h();
    let r = sf(18.0);
    let pad = si(12);

    // on glass the cards are tinted glass: their glows are fainter too
    let glass = c.glass.is_some();
    let gk = if glass { 0.45 } else { 1.0 };
    let mut x = a.l;

    // ---- Claude: burnt orange
    c.surface_grad(x as f32, a.t as f32, cw_claude as f32, h as f32, r, 0xD9772F, 0x5A250C, ae);
    c.radial((x + cw_claude / 3) as f32, (a.t + si(10)) as f32, cw_claude as f32 * 0.9, 0xFFC27A, 0.30 * gk * ae);
    c.text(x + pad, a.t + si(10), cw_claude - pad * 2, si(14), "CLAUDE", &f.caps_bold, WHITE, ae * 0.8, Align::Left);
    let jobs = claude::jobs_today();
    c.text(x + pad, a.t + h - si(62), cw_claude - pad * 2, si(40), &jobs.to_string(), &f.mid, WHITE, ae, Align::Left);
    c.text(x + pad, a.t + h - si(26), cw_claude - pad * 2, si(16), "bugünkü iş", &f.small, WHITE, ae * 0.75, Align::Left);
    hit(hits, x, a.t, cw_claude, h, Hit::Tab(Tab::Claude));
    x += cw_claude + gap;

    // ---- the song: its art fills the card
    match cover {
        Some(cv) if glass => {
            // a slab of glass with the art sunk into it, fading out at the rim
            c.surface(x as f32, a.t as f32, cw_music as f32, h as f32, r, WHITE, ae);
            c.image_cover_soft(cv, x as f32, a.t as f32, cw_music as f32, h as f32, r, 0.8 * ae, sf(26.0));
        }
        Some(cv) => c.image_cover(cv, x as f32, a.t as f32, cw_music as f32, h as f32, r, ae),
        None => c.surface_grad(x as f32, a.t as f32, cw_music as f32, h as f32, r, lerp_color(accent, WHITE, 0.1), lerp_color(accent, BLACK, 0.6), ae),
    }
    // darker toward the bottom so the title reads
    let shade = (h as f32 * 0.6) as i32;
    if cover.is_some() {
        c.fade_v((x + si(2)) as f32, (a.t + h - shade) as f32, (cw_music - si(4)) as f32, (shade - si(14)) as f32, BLACK, 0.0, if glass { 0.4 } else { 0.5 } * ae);
    }
    match media {
        Some(m) => {
            let bw = si(34);
            let tw = cw_music - pad * 3 - bw;
            scroll_text(c, x + pad, a.t + h - si(54), tw, si(30), &raw(&m.title), &f.hero, WHITE, ae, dpi);
            scroll_text(c, x + pad, a.t + h - si(26), tw, si(16), &raw(&m.artist), &f.small, WHITE, ae * 0.8, dpi);
            let g = if m.playing { ICON_PAUSE } else { ICON_PLAY };
            round_button(c, f, hits, x + cw_music - pad - bw / 2, a.t + h - pad - bw / 2, bw, g, true, Hit::Media(Cmd::Toggle), ae);
        }
        None => {
            c.text(x + pad, a.t + h - si(54), cw_music - pad * 2, si(30), "Sessiz", &f.hero, WHITE, ae * 0.9, Align::Left);
            c.text(x + pad, a.t + h - si(26), cw_music - pad * 2, si(16), "Şu an bir şey çalmıyor", &f.small, WHITE, ae * 0.7, Align::Left);
        }
    }
    hit(hits, x, a.t, cw_music, h, Hit::Tab(Tab::Music));
    x += cw_music + gap;

    let (today, now) = extras::today();

    // ---- to-do: emerald (only when there are open items)
    if has_todo {
        let w = cw_todo;
        c.surface_grad(x as f32, a.t as f32, w as f32, h as f32, r, 0x2FA88A, 0x0C3A2E, ae);
        c.radial((x + w / 3) as f32, (a.t + si(10)) as f32, w as f32 * 0.9, 0x7FF0C8, 0.25 * gk * ae);
        c.text(x + pad, a.t + si(10), w - pad * 2, si(14), &upper("Yapılacak"), &f.caps_bold, WHITE, ae * 0.8, Align::Left);
        c.text(x + pad, a.t + h - si(62), w - pad * 2, si(40), &open.len().to_string(), &f.mid, WHITE, ae, Align::Left);
        let ord = crate::todo::sorted(&ts);
        if let Some(t) = ord.iter().map(|&i| &ts[i]).find(|t| !t.done) {
            let (lbl, col) = todo_due(t, today, now);
            if !lbl.is_empty() {
                c.text(x + pad, a.t + si(10), w - pad * 2, si(14), &upper(&lbl), &f.caps, col, ae * 0.9, Align::Right);
            }
            scroll_text(c, x + pad, a.t + h - si(26), w - pad * 2, si(16), &raw(&t.text), &f.small, WHITE, ae * 0.8, dpi);
        }
        hit(hits, x, a.t, w, h, Hit::Tab(Tab::Todo));
        x += w + gap;
    }

    // ---- calendar: cobalt blue
    let w = a.r - x;
    c.surface_grad(x as f32, a.t as f32, w as f32, h as f32, r, 0x3A7BD5, 0x0E2246, ae);
    c.radial((x + w * 2 / 3) as f32, (a.t + si(10)) as f32, w as f32 * 0.9, 0x8AB4F8, 0.25 * gk * ae);
    c.text(x + pad, a.t + si(10), w - pad * 2, si(14), &upper("Takvim"), &f.caps_bold, WHITE, ae * 0.8, Align::Left);
    let ev = extras::next_event();
    match &ev {
        Some(e) => {
            let day_lbl = if e.day == today {
                "Bugün".to_string()
            } else if e.day == today + 1 {
                "Yarın".to_string()
            } else {
                format!("{} {}", crate::i18n::day_full(((extras::weekday(e.day) + 1) % 7) as usize), extras::civil_from_days(e.day).2)
            };
            c.text(x + pad, a.t + si(10), w - pad * 2, si(14), &upper(&day_lbl), &f.caps, WHITE, ae * 0.7, Align::Right);
            match e.min {
                Some(m) => c.text(x + pad, a.t + h - si(62), w - pad * 2, si(40), &format!("{:02}:{:02}", m / 60, m % 60), &f.mid, WHITE, ae, Align::Left),
                None => c.text(x + pad, a.t + h - si(54), w - pad * 2, si(30), "Tüm gün", &f.hero, WHITE, ae, Align::Left),
            }
            scroll_text(c, x + pad, a.t + h - si(26), w - pad * 2, si(16), &raw(&e.title), &f.small, WHITE, ae * 0.8, dpi);
        }
        None => {
            let (big, sub) = if extras::has_calendar() {
                ("Boş", "Yaklaşan etkinlik yok")
            } else {
                ("Bağlı değil", "Ayarlar › Takvim")
            };
            c.text(x + pad, a.t + h - si(54), w - pad * 2, si(30), big, &f.hero, WHITE, ae * 0.9, Align::Left);
            c.text(x + pad, a.t + h - si(26), w - pad * 2, si(16), sub, &f.small, WHITE, ae * 0.7, Align::Left);
        }
    }
    hit(hits, x, a.t, w, h, Hit::Tab(Tab::Calendar));
}

/// The big clock, and its editor: five typefaces, a size, ten colors.
fn big_clock(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32, accent: u32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let editing = UI.with(|u| u.borrow().clock_edit);
    let lt = unsafe { GetLocalTime() };
    let time = format!("{}:{:02}", lt.wHour, lt.wMinute);
    let ci = clock_color_ix();
    let col = if ci < CLOCK_COLORS.len() { CLOCK_COLORS[ci] } else { lerp_color(accent, WHITE, 0.2) };
    let size = dragged(Hit::ClockSize).unwrap_or_else(clock_size);
    let room = if editing { a.h() - si(64) } else { a.h() };
    let px = (lerp(0.45, 1.05, size) * room as f32) as i32;
    let font = clock_font(clock_font_ix(), px.max(si(20)));
    c.text(a.l, a.t, a.w(), room, &time, &font, col, ae, Align::Center);
    if !editing {
        // a pencil and a way back to the cards, quietly in the corner
        let d = si(26);
        let x = a.r - d;
        c.surface(x as f32, a.t as f32, d as f32, d as f32, d as f32 / 2.0, WHITE, 0.10 * ae);
        c.text(x, a.t, d, d, "\u{E70F}", &f.small_icon, WHITE, ae * 0.8, Align::Center);
        hit(hits, x, a.t, d, d, Hit::ClockEdit(true));
        let x = x - d - si(6);
        c.surface(x as f32, a.t as f32, d as f32, d as f32, d as f32 / 2.0, WHITE, 0.10 * ae);
        c.text(x, a.t, d, d, "\u{E80A}", &f.small_icon, WHITE, ae * 0.8, Align::Center);
        hit(hits, x, a.t, d, d, Hit::HomeClock(false));
        return;
    }
    // ---- row 1: the typefaces, then the size
    let y1 = a.b - si(58);
    let (cw, ch) = (si(40), si(26));
    let cur = clock_font_ix();
    let font_rects: Vec<(f32, f32, f32, f32)> = (0..CLOCK_FACES.len())
        .map(|k| ((a.l + k as i32 * (cw + si(6))) as f32, y1 as f32, cw as f32, ch as f32))
        .collect();
    let font_sel = super::motion::select("clock-font", &font_rects, Some(cur), Some(sf(8.0)));
    if let Some(s) = &font_sel {
        super::motion::sel_under(c, s, false, WHITE, 0.95, ae);
    }
    let mut x = a.l;
    for k in 0..CLOCK_FACES.len() {
        let on = k == cur;
        let (rx, ry, rw, rh) = font_rects[k];
        if font_sel.is_none() || !on {
            if font_sel.is_none() && on {
                c.fill_rrect(rx, ry, rw, rh, sf(8.0), WHITE, 0.95 * ae);
            } else {
                c.surface(rx, ry, rw, rh, sf(8.0), WHITE, 0.10 * ae);
            }
        }
        let fg = match &font_sel {
            Some(s) => lerp_color(WHITE, 0x101010, s.cover(rx, ry, rw, rh)),
            None => if on { 0x101010 } else { WHITE },
        };
        c.text(x, y1, cw, ch, "12", &clock_font(k, si(15)), fg, ae, Align::Center);
        hit(hits, x, y1, cw, ch, Hit::ClockFont(k as u8));
        x += cw + si(6);
    }
    if let Some(s) = &font_sel {
        super::motion::sel_over(c, s, sf(1.0), ae);
    }
    let sx = x + si(16);
    let sw = a.r - sx;
    slider(c, sx, y1, sw, ch, size, WHITE, ae, sf(1.0));
    hit(hits, sx - si(4), y1, sw + si(8), ch, Hit::ClockSize);
    // ---- row 2: the colors, then Uygulamalar / Bitti
    let y2 = a.b - si(24);
    let d = si(18);
    let mut x = a.l + si(4);
    let mut col_rects = Vec::with_capacity(CLOCK_COLORS.len() + 1);
    for k in 0..=CLOCK_COLORS.len() {
        let (cx, cy) = (x as f32 + d as f32 / 2.0, y2 as f32 + d as f32 / 2.0);
        if k < CLOCK_COLORS.len() {
            c.fill_rrect(x as f32, y2 as f32, d as f32, d as f32, d as f32 / 2.0, CLOCK_COLORS[k], ae);
        } else {
            // the wheel: the album art's color, drawn as a little rainbow
            let hues = [0xFF6B6B, 0xF5D76E, 0x81C995, 0x5ED4C8, 0x8AB4F8, 0xB69CFF];
            for (j, hcol) in hues.iter().enumerate() {
                c.arc(cx, cy, d as f32 * 0.32, d as f32 * 0.36, j as f32 / 6.0, (j + 1) as f32 / 6.0, *hcol, ae);
            }
        }
        col_rects.push((x as f32, y2 as f32, d as f32, d as f32));
        hit(hits, x - si(2), y2 - si(2), d + si(4), d + si(4), Hit::ClockColor(k as u8));
        x += d + si(9);
    }
    let col_sel = super::motion::select("clock-color", &col_rects, Some(ci), None);
    if let Some(s) = &col_sel {
        c.arc(s.x + s.w / 2.0, s.y + s.h / 2.0, d as f32 / 2.0 + sf(3.0), sf(1.5), 0.0, 1.0, WHITE, ae);
        if s.pc > 0.02 {
            super::motion::sel_over(c, s, sf(1.0), ae);
        }
    } else if let Some(&(rx, ry, rw, rh)) = col_rects.get(ci) {
        c.arc(rx + rw / 2.0, ry + rh / 2.0, d as f32 / 2.0 + sf(3.0), sf(1.5), 0.0, 1.0, WHITE, ae);
    }
    let mut bx = a.r;
    for (lbl, primary, k) in [("Bitti", true, Hit::ClockEdit(false)), ("Uygulamalar", false, Hit::HomeClock(false))] {
        let w = c.measure(lbl, &f.title) + si(26);
        bx -= w;
        button(c, f, hits, bx, y2 - si(5), w, si(28), lbl, primary, k, ae);
        bx -= si(8);
    }
}

/// Müzik: the cover fills the left side and fades into the black.
#[allow(clippy::too_many_arguments)]
pub(super) fn music(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, ex: i32, a: Area, ae: f32, media: &Option<Media>, cover: Option<&Cover>, accent: u32, lyrics_on: bool) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    // the art: from the island's top-left corner down to the content's bottom
    let s = a.b as f32;
    if media.is_none() {
        c.text(a.l, a.t + si(20), a.w(), si(30), "Şu an bir şey çalmıyor", &f.hero, WHITE, ae * 0.85, Align::Left);
        c.text(a.l, a.t + si(54), a.w(), si(18), "Spotify ya da tarayıcıda bir şey aç; burada görünür.", &f.sub, WHITE, ae * 0.5, Align::Left);
        return;
    }
    match cover {
        // fades out at the top, the sides and the bottom, most to the right
        Some(cv) => c.image_fade(cv, ex as f32, 0.0, s, 0.0, ae, [0.18, 0.32, 0.65, 0.18]),
        None => {
            c.fill_rrect_grad(ex as f32, 0.0, s, s, 0.0, lerp_color(accent, WHITE, 0.15), lerp_color(accent, BLACK, 0.55), ae);
            c.text(ex, 0, s as i32, s as i32, ICON_MUSIC, &f.icon_big, WHITE, ae * 0.5, Align::Center);
        }
    }
    // the art fades out by itself to the right; a little shade under the status line
    // fades out both down and to the right, so it leaves no edge
    let sh = si(42);
    for row in 0..sh {
        let k = 1.0 - row as f32 / sh as f32;
        c.fade_h(ex as f32, row as f32, s * 0.6, 1.0, BLACK, 0.35 * ae * k * k, 0.0);
    }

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
    let (big, next) = (raw(&big), raw(&next));
    let lyric_mode = lyr.as_ref().is_some_and(|(cur, _)| !cur.trim().is_empty());
    let line1 = if lyric_mode { raw(&small) } else { upper(&raw(m.app.trim_end_matches(".exe"))) };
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
    c.surface((rx - si(10)) as f32, a.t as f32, 1.0, a.h() as f32, 0.0, WHITE, 0.08 * ae);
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
            let chk = super::motion::follow(super::motion::key("todo-chk", i as u64), if t.done { 1.0 } else { 0.0 }, super::motion::PRESS_SPRING);
            let chkc = chk.clamp(0.0, 1.0);
            if chkc < 1.0 {
                c.stroke_rrect(bx as f32, by as f32, d as f32, d as f32, d as f32 / 2.0, sf(1.5), WHITE, 0.6 * (1.0 - chkc) * ae);
            }
            if chkc > 0.01 {
                let s = 0.6 + 0.4 * chk;
                let sd = d as f32 * s;
                let sx = bx as f32 + (d as f32 - sd) / 2.0;
                let sy = by as f32 + (d as f32 - sd) / 2.0;
                c.fill_rrect(sx, sy, sd, sd, sd / 2.0, WHITE, 0.92 * chkc * ae);
                c.text(bx, by, d, d, ICON_CHECK, &f.small_icon, 0x101010, chkc * ae, Align::Center);
            }
            hit(hits, rx - si(4), y, d + si(10), h, Hit::TodoToggle(i));
            let (lbl, col) = todo_due(t, today, now);
            let lbw = if lbl.is_empty() { 0 } else { c.measure(&lbl, &f.caps) + si(10) };
            let xw = si(24);
            let tx = rx + d + si(12);
            let tw = rw - d - si(12) - lbw - xw - si(4);
            let tt = raw(&t.text);
            scroll_text(c, tx, y, tw, h, &tt, &f.body, WHITE, ae * if t.done { 0.4 } else { 0.95 }, dpi);
            if t.done {
                let sw2 = c.measure(&tt, &f.body).min(tw);
                c.fill_rrect(tx as f32, (y + h / 2) as f32, sw2 as f32, sf(1.2), 0.0, WHITE, 0.45 * ae);
            }
            if lbw > 0 {
                c.text(a.r - xw - lbw, y, lbw, h, &upper(&lbl), &f.caps, col, ae * 0.9, Align::Right);
            }
            c.text(a.r - xw, y, xw, h, ICON_CLEAR, &f.small_icon, WHITE, ae * 0.35, Align::Center);
            hit(hits, a.r - xw, y, xw, h, Hit::TodoDel(i));
        }
    }
    c.surface(rx as f32, ay as f32, rw as f32, ah as f32, ah as f32 / 2.0, WHITE, 0.08 * ae);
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
                if crate::i18n::en() {
                    format!("in {} h {} min", until / 60, until % 60)
                } else {
                    format!("{} sa {} dk sonra", until / 60, until % 60)
                }
            } else {
                format!("{} gün sonra", (until + 1439) / 1440)
            };
            let day = match n.day - today {
                0 => "Bugün".to_string(),
                1 => "Yarın".to_string(),
                _ => {
                    let (_, m, d) = extras::civil_from_days(n.day);
                    format!("{d} {}", crate::i18n::month_full((m - 1) as usize))
                }
            };
            c.text(a.l, a.t - si(2), a.w() - si(150), si(16), &upper(&format!("Sıradaki · {day} · {when}")), &f.caps, WHITE, ae * 0.55, Align::Left);
            scroll_text(c, a.l, a.t + si(16), a.w() - si(150), si(32), &raw(&n.title), &f.hero, WHITE, ae, dpi);
            let tm = n.min.map_or("Tüm gün".to_string(), |m| format!("{:02}:{:02}", m / 60, m % 60));
            c.text(a.r - si(200), a.t + si(22), si(200), si(44), &tm, &f.mid, WHITE, ae, Align::Right);
        }
        None => {
            let msg = if loading { "Takvim alınıyor…" } else { "Yaklaşan etkinlik yok" };
            c.text(a.l, a.t - si(2), a.w(), si(16), &upper("Sıradaki"), &f.caps, WHITE, ae * 0.55, Align::Left);
            c.text(a.l, a.t + si(16), a.w(), si(32), msg, &f.hero, WHITE, ae * 0.7, Align::Left);
        }
    }

    // Gün / Ay and +, top right
    {
        let sh = si(22);
        let mut x = a.r - sh;
        c.fill_rrect(x as f32, (a.t - si(6)) as f32, sh as f32, sh as f32, sh as f32 / 2.0, WHITE, ae);
        c.text(x, a.t - si(6), sh, sh, "\u{E710}", &f.small_icon, 0x101010, ae, Align::Center);
        hit(hits, x, a.t - si(6), sh, sh, Hit::CalAdd);
        x -= si(6);
        let opts = [("Ay", false, Hit::CalView(true)), ("Gün", true, Hit::CalView(false))];
        let mut items = Vec::with_capacity(2);
        let mut rects = Vec::with_capacity(2);
        let mut sel_ix = None;
        for (idx, (lbl, on, k)) in opts.into_iter().enumerate() {
            let w = c.measure(lbl, &f.label) + si(20);
            x -= w;
            if on {
                sel_ix = Some(idx);
            }
            rects.push((x as f32, (a.t - si(6)) as f32, w as f32, sh as f32));
            items.push((lbl, on, k, x, w));
            x -= si(4);
        }
        let sel = super::motion::select("cal-view", &rects, sel_ix, None);
        if let Some(s) = &sel {
            super::motion::sel_under(c, s, true, WHITE, 0.92, ae);
        }
        for (idx, (lbl, on, k, ix, w)) in items.into_iter().enumerate() {
            let (rx, ry, rw, rh) = rects[idx];
            if sel.is_none() || !on {
                pill(c, ix, a.t - si(6), w, sh, sel.is_none() && on, ae);
            }
            let fg = match &sel {
                Some(s) => lerp_color(WHITE, 0x101010, s.cover(rx, ry, rw, rh)),
                None => if on { 0x101010 } else { WHITE },
            };
            c.text(ix, a.t - si(6), w, sh, lbl, &f.label, fg, ae, Align::Center);
            hit(hits, ix, a.t - si(6), w, sh, k);
        }
        if let Some(s) = &sel {
            super::motion::sel_over(c, s, sf(1.0), ae);
        }
    }

    // ---- today's line: 08:00 to midnight (earlier if something starts before)
    let todays: Vec<&extras::Event> = evs.iter().filter(|e| e.day == today && e.min.is_some()).collect();
    let first = todays.iter().filter_map(|e| e.min).min().unwrap_or(8 * 60).min(now).min(8 * 60);
    let last = todays.iter().filter_map(|e| e.min).max().map_or(20 * 60, |m| m + 60).max(now + 30).max(20 * 60);
    let h0 = (first / 60).clamp(0, 20);
    let h1 = ((last + 59) / 60).clamp(h0 + 4, 24);
    let span = ((h1 - h0) * 60) as f32;
    let ly = a.b - si(32);
    let xm = |m: i32| a.l as f32 + (m - h0 * 60) as f32 / span * a.w() as f32;
    c.surface(a.l as f32, ly as f32, a.w() as f32, sf(1.0), 0.0, WHITE, 0.18 * ae);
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
}


/// The two colors of the song: its right edge (where the art meets the
/// island), darkened, and a deeper one for the far side.
fn tint_of(cv: &Cover) -> (u32, u32) {
    let n = cv.n;
    let (mut r, mut g, mut b, mut k) = (0u32, 0u32, 0u32, 0u32);
    for y in (0..n).step_by((n / 32).max(1)) {
        let p = cv.px[y * n + n - 1 - n / 16];
        let a = (p >> 24) & 255;
        if a < 16 {
            continue;
        }
        // premultiplied: back to the plain color
        r += ((p >> 16) & 255) * 255 / a;
        g += ((p >> 8) & 255) * 255 / a;
        b += (p & 255) * 255 / a;
        k += 1;
    }
    if k == 0 {
        return (lerp_color(cv.accent, BLACK, 0.5), lerp_color(cv.accent, BLACK, 0.85));
    }
    let edge = ((r / k).min(255) << 16) | ((g / k).min(255) << 8) | (b / k).min(255);
    (lerp_color(edge, BLACK, 0.45), lerp_color(edge, BLACK, 0.82))
}

/// Behind everything: Müzik's island takes the song's colors, Odak glows
/// violet from below while it runs. `shape` is the island's rounded body.
pub(super) fn backdrop(c: &mut Canvas, dpi: u32, shape: (f32, f32, f32, f32, f32), music: f32, focus: f32, cover: Option<&Cover>) {
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let (x, y, w, h, r) = shape;
    if music > 0.0 {
        if let Some(cv) = cover {
            let (c1, c2) = tint_of(cv);
            c.fill_rrect_grad(x, y, w, h, r, c1, c2, music);
        }
    }
    if focus > 0.0 && extras::TIMER.lock().unwrap().running() {
        c.radial(x + w / 2.0, y + h + sf(30.0), w * 0.42, 0x5B45D6, 0.55 * focus);
    }
}

pub(super) fn open_url(url: &str) {
    let u = windows::core::HSTRING::from(url);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &u, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// m:ss, or h:mm:ss past the hour.
fn clock_of(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Claude: Nova and the time on the left, the request and its latest edit
/// (red and green lines) on the right, the four steps below.
#[allow(clippy::too_many_arguments)]
pub(super) fn claude(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32, sessions: &[Session], md: Mood) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let Some(s) = headline(sessions).or(sessions.first()) else { return };
    let (label, col) = match s.state {
        CState::Permission => ("İzin bekliyor", 0xF29D2E),
        CState::Done => ("Bitti", 0x6CCB5F),
        CState::Idle => ("Boşta", 0x9A9A9A),
        CState::Working => (["Okuyor", "Düzenliyor", "Test ediyor", "Bitiriyor"][s.phase.min(3) as usize], 0x6CCB5F),
    };
    // ---- left: Nova with a warm light, the time spent, the step
    let lw = si(120);
    let cx = a.l + lw / 2;
    if s.state == CState::Working || s.state == CState::Permission {
        c.radial(cx as f32, (a.t + si(34)) as f32, sf(64.0), 0xE8743B, 0.45 * ae);
    }
    draw_face(c, cx as f32, (a.t + si(32)) as f32, sf(3.4), md, ae, f);
    hit(hits, cx - si(40), a.t, si(80), si(64), Hit::Face);
    let spent = match s.state {
        CState::Working | CState::Permission => s.prompt_at.elapsed(),
        _ => s.since.saturating_duration_since(s.prompt_at),
    };
    c.text(a.l, a.t + si(64), lw, si(36), &clock_of(spent), &f.mid, WHITE, ae, Align::Center);
    let lab = upper(label);
    let tw = c.measure(&lab, &f.caps_bold);
    let lx = cx - (tw + si(12)) / 2;
    c.fill_rrect(lx as f32, (a.t + si(108)) as f32, sf(6.0), sf(6.0), sf(3.0), col, ae);
    c.text(lx + si(12), a.t + si(102), tw + 2, si(18), &lab, &f.caps_bold, WHITE, ae * 0.85, Align::Left);

    // ---- right: the request, then the diff
    let rx = a.l + lw + si(16);
    let rw = a.r - rx;
    let title = raw(if s.prompt.is_empty() { &s.project } else { &s.prompt });
    // the plan's limits stay in sight while it works
    let mw = si(210);
    scroll_text(c, rx, a.t - si(4), rw - mw - si(12), si(24), &title, &f.title_big, WHITE, ae, dpi);
    super::draw_limits(c, a.r - mw, a.t - si(4), mw, f, ae, dpi);
    let py = a.t + si(30);
    let ph = a.b - si(30) - py;
    c.surface(rx as f32, py as f32, rw as f32, ph as f32, sf(10.0), WHITE, 0.05 * ae);
    let ip = si(10);
    match &s.diff {
        Some(d) => {
            c.text(rx + ip, py + si(5), rw / 2, si(16), &upper(&raw(&d.file)), &f.caps, WHITE, ae * 0.6, Align::Left);
            let plus = format!("+{}", d.plus);
            let minus = format!("-{}", d.minus);
            let mw = c.measure(&minus, &f.caps_bold);
            c.text(rx + rw - ip - mw, py + si(5), mw + 2, si(16), &minus, &f.caps_bold, 0xFF7B72, ae, Align::Left);
            let pw = c.measure(&plus, &f.caps_bold);
            c.text(rx + rw - ip - mw - si(8) - pw, py + si(5), pw + 2, si(16), &plus, &f.caps_bold, 0x56D364, ae, Align::Left);
            let lh = si(18);
            let rows = ((ph - si(26)) / lh).max(1) as usize;
            for (k, (add, line)) in d.lines.iter().take(rows).enumerate() {
                let y = py + si(24) + k as i32 * lh;
                let (bg, fg) = if *add { (0x2EA043, 0x9BE9A8) } else { (0xDA3633, 0xFFA198) };
                c.fill_rrect((rx + si(4)) as f32, y as f32, (rw - si(8)) as f32, (lh - si(2)) as f32, sf(4.0), bg, 0.16 * ae);
                c.text(rx + ip, y, si(12), lh - si(2), if *add { "+" } else { "-" }, &f.mono, fg, ae, Align::Left);
                c.text(rx + ip + si(14), y, rw - ip * 2 - si(14), lh - si(2), &raw(line.trim_start()), &f.mono, fg, ae, Align::Left);
            }
        }
        None => {
            c.text(rx + ip, py + si(5), rw - ip * 2, si(16), &upper(&raw(&s.project)), &f.caps, WHITE, ae * 0.6, Align::Left);
            let lh = si(19);
            let lines: Vec<&String> = s.recent.iter().rev().take(((ph - si(26)) / lh).max(1) as usize).collect();
            for (k, l) in lines.iter().rev().enumerate() {
                let newest = k + 1 == lines.len();
                let y = py + si(24) + k as i32 * lh;
                c.text(rx + ip, y, si(14), lh, "›", &f.mono, if newest { SOFT } else { WHITE }, ae * 0.8, Align::Left);
                scroll_text(c, rx + ip + si(14), y, rw - ip * 2 - si(14), lh, &crate::i18n::mixed(l), &f.mono, WHITE, ae * if newest { 0.95 } else { 0.55 }, dpi);
            }
            if lines.is_empty() {
                c.text(rx + ip, py + si(26), rw - ip * 2, lh, &crate::i18n::mixed(&s.detail), &f.mono, WHITE, ae * 0.7, Align::Left);
            }
        }
    }
    // ---- the four steps
    let sy = a.b - si(22);
    let steps = ["Oku", "Düzenle", "Test", "Bitti"];
    let gap = si(8);
    let sw = (rw - gap * 3) / 4;
    for (k, name) in steps.iter().enumerate() {
        let x = rx + k as i32 * (sw + gap);
        let reached = s.state == CState::Done || ((k as u8) <= s.phase && s.state != CState::Idle);
        let current = k as u8 == s.phase && s.state == CState::Working;
        c.fill_rrect(x as f32, sy as f32, sw as f32, sf(3.0), sf(1.5), if reached { WHITE } else { WHITE }, if reached { 0.9 } else { 0.15 } * ae);
        c.text(x, sy + si(5), sw, si(16), &upper(name), &f.caps, WHITE, ae * if current { 1.0 } else if reached { 0.7 } else { 0.35 }, Align::Left);
    }
}

/// How long ago, short: "ŞİMDİ", "2 DK", "3 SA".
fn ago(d: Duration) -> String {
    let m = d.as_secs() / 60;
    if m < 1 {
        "Şimdi".into()
    } else if m < 60 {
        format!("{m} dk")
    } else if m < 1440 {
        format!("{} sa", m / 60)
    } else {
        format!("{} gün", m / 1440)
    }
}

/// Pano: what was copied, labeled by kind (color, text, code, link, picture).
pub(super) fn clips(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let clips = extras::CLIPS.lock().unwrap().clone();
    if clips.is_empty() {
        c.text(a.l, a.t + si(20), a.w(), si(28), "Henüz bir şey kopyalanmadı", &f.hero, WHITE, ae * 0.85, Align::Left);
        c.text(a.l, a.t + si(54), a.w(), si(18), "Kopyaladığın yazılar ve resimler burada birikir; tıklayınca yeniden kopyalanır.", &f.sub, WHITE, ae * 0.5, Align::Left);
        c.text(a.l, a.t + si(72), a.w(), si(18), "Yalnız bellekte tutulur, şifre yöneticilerininkiler alınmaz.", &f.sub, WHITE, ae * 0.5, Align::Left);
        return;
    }
    let rh = si(32);
    let per = (a.h() / rh).max(1) as usize;
    let start = UI.with(|u| u.borrow().list_scroll).min(clips.len().saturating_sub(per));
    let flash = UI.with(|u| u.borrow().copied_at.filter(|c| c.1.elapsed() < Duration::from_millis(1500)).map(|c| c.0));
    UI.with(|u| u.borrow_mut().list_len = clips.len().saturating_sub(per));
    let kw = si(92);
    let right = si(96);
    for (i, clip) in clips.iter().enumerate().skip(start).take(per) {
        let y = a.t + (i - start) as i32 * rh;
        let h = rh - si(4);
        if i > start {
            c.surface(a.l as f32, (y - si(2)) as f32, a.w() as f32, 1.0, 0.0, WHITE, 0.06 * ae);
        }
        let tx = a.l + kw;
        let tw = a.w() - kw - right;
        let kind = match clip {
            extras::Clip::Text(t) => {
                let one: String = t.chars().take(300).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
                match extras::clip_kind(t) {
                    1 => {
                        let hex = t.trim().trim_start_matches('#');
                        let full: String = if hex.len() == 3 { hex.chars().flat_map(|ch| [ch, ch]).collect() } else { hex.to_string() };
                        let col = u32::from_str_radix(&full, 16).unwrap_or(0);
                        let d = si(14);
                        c.fill_rrect(tx as f32, (y + (h - d) / 2) as f32, d as f32, d as f32, sf(4.0), col, ae);
                        c.text(tx + d + si(10), y, tw - d - si(10), h, &upper(&raw(t.trim())), &f.mono, WHITE, ae, Align::Left);
                        "Renk"
                    }
                    2 => {
                        c.text(tx, y, tw, h, &raw(&one), &f.body, 0x8AB4F8, ae, Align::Left);
                        "Bağlantı"
                    }
                    3 => {
                        c.text(tx, y, tw, h, &raw(&one), &f.mono, WHITE, ae * 0.92, Align::Left);
                        "Kod"
                    }
                    _ => {
                        c.text(tx, y, tw, h, &raw(&one), &f.body, WHITE, ae * 0.92, Align::Left);
                        "Metin"
                    }
                }
            }
            extras::Clip::Image(img) => {
                let ts = h - si(4);
                c.image(&img.thumb, tx as f32, (y + si(2)) as f32, ts as f32, sf(4.0), ae);
                c.text(tx + ts + si(10), y, tw - ts - si(10), h, &format!("{}×{}", img.w, img.h), &f.body, WHITE, ae * 0.9, Align::Left);
                "Resim"
            }
        };
        c.text(a.l, y, kw - si(8), h, &upper(kind), &f.caps, WHITE, ae * 0.5, Align::Left);
        // right: copied just now, or how long ago
        let (lbl, col, al) = if flash == Some(i) || (i == 0 && flash.is_some()) {
            ("Kopyalandı".to_string(), 0x56D364, 1.0)
        } else {
            (extras::clip_age(clip).map_or(String::new(), ago), WHITE, 0.45)
        };
        let xw = si(24);
        c.text(a.r - right, y, right - xw - si(6), h, &upper(&lbl), &f.caps, col, ae * al, Align::Right);
        c.text(a.r - xw, y, xw, h, ICON_CLEAR, &f.small_icon, WHITE, ae * 0.35, Align::Center);
        hit(hits, a.r - xw, y, xw, h, Hit::ClipDel(i));
        hit(hits, a.l, y, a.w() - xw, h, Hit::Copy(i));
    }
}

/// Raf: files dropped on the island, as tiles. Click opens, × forgets.
pub(super) fn shelf(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    const PICK: u32 = 0x4C9DFF;
    // files are being dragged over: the whole shelf is where they land
    if UI.with(|u| u.borrow().drag_in) {
        let (x, y, w, h) = ((a.l - si(4)) as f32, (a.t - si(4)) as f32, (a.w() + si(8)) as f32, (a.h() + si(8)) as f32);
        c.fill_rrect(x, y, w, h, sf(14.0), PICK, 0.10 * ae);
        c.stroke_rrect(x, y, w, h, sf(14.0), sf(2.0), PICK, 0.85 * ae);
        c.text(a.l, a.b - si(26), a.w(), si(20), "Bırak, rafta dursun", &f.title, WHITE, ae * 0.9, Align::Center);
    }
    let files = crate::shelf::all();
    let sel = crate::shelf::selected();
    // a small pill button in the header; returns where the next one ends
    let chip = |c: &mut Canvas, hits: &mut Vec<(RECT, Hit)>, right: i32, glyph: &str, label: &str, on: Option<bool>, primary: bool, k: Hit| -> i32 {
        let h = si(22);
        let y = a.t - si(6);
        let gw = if glyph.is_empty() { 0 } else { si(18) };
        let lw = if label.is_empty() { 0 } else { c.measure(label, &f.label) };
        let sw = if on.is_some() { si(30) } else { 0 };
        let w = if lw == 0 { h } else { si(10) + gw + lw + sw + si(10) };
        let x = right - w;
        let key_tag = if label.is_empty() { glyph } else { label };
        let p = super::motion::swell(super::motion::key(key_tag, ((x as u64) << 20) ^ y as u64), x as f32, y as f32, w as f32, h as f32);
        let (bx, by, bw, bh) = super::motion::swollen(x as f32, y as f32, w as f32, h as f32, p);
        let (ix, iy, iw, ih) = (bx.round() as i32, by.round() as i32, bw.round() as i32, bh.round() as i32);
        let (bg, ba, fg) = if primary { (PICK, 1.0, WHITE) } else { (WHITE, 0.10, WHITE) };
        if primary {
            c.fill_rrect(bx, by, bw, bh, bh / 2.0, bg, ba * ae);
        } else {
            c.surface(bx, by, bw, bh, bh / 2.0, bg, ba * ae);
        }
        if lw == 0 {
            c.text(ix, iy, iw, ih, glyph, &f.small_icon, fg, ae * 0.85, Align::Center);
        } else {
            let mut tx = ix + si(10);
            if gw > 0 {
                c.text(tx, iy, gw, ih, glyph, &f.small_icon, fg, ae * 0.85, Align::Left);
                tx += gw;
            }
            c.text(tx, iy, iw, ih, label, &f.label, fg, ae * 0.9, Align::Left);
        }
        if let Some(on) = on {
            switch(c, super::motion::key("shelf-auto", 0), x + w - si(8) - si(22), y + si(5), si(22), si(12), on, sf(1.0), ae);
        }
        if !primary && p > 0.6 {
            c.lens(bx, by, bw, bh, bh / 2.0, 0.0, 2.0 * sf(1.0) * (p - 0.6).min(0.5) * 2.0, ae * 0.6);
        }
        hit(hits, x, y, w, h, k);
        x - si(6)
    };
    let auto = crate::shelf::auto();
    let mut right = a.r;
    if !sel.is_empty() {
        // something is picked: what can be done with it
        right = chip(c, hits, right, ICON_CLEAR, "", None, false, Hit::ShelfSelNone);
        right = chip(c, hits, right, "\u{E738}", "Raftan kaldır", None, false, Hit::ShelfRemoveSel);
        right = chip(c, hits, right, "\u{E72D}", "Gönder", None, false, Hit::ShelfShareAll);
        right = chip(c, hits, right, "\u{E8C8}", "Kopyala", None, false, Hit::ShelfCopy);
        chip(c, hits, right, "\u{E8DE}", "Taşı", None, true, Hit::ShelfMove);
    } else {
        if !files.is_empty() {
            right = chip(c, hits, right, "", "Temizle", None, false, Hit::ShelfClear);
            right = chip(c, hits, right, "\u{E72D}", "Telefona gönder", None, false, Hit::ShelfShareAll);
        }
        chip(c, hits, right, "\u{E896}", "İndirilenler", Some(auto), false, Hit::ShelfAuto);
    }

    if files.is_empty() {
        let d = si(54);
        let x = a.l + si(6);
        let y = a.t + (a.h() - d) / 2 + si(6);
        c.stroke_rrect(x as f32, y as f32, d as f32, d as f32, sf(14.0), sf(1.5), WHITE, 0.3 * ae);
        c.text(x, y, d, d, "\u{E7B8}", &f.icon_big, WHITE, ae * 0.7, Align::Center);
        let tx = x + d + si(18);
        c.text(tx, y - si(4), a.r - tx, si(30), "Dosyaları adaya sürükle", &f.hero, WHITE, ae, Align::Left);
        let sub = if auto { "Buradan istediğin yere sürükle. İndirilenler ve telefondan gelenler de buraya düşer." } else { "Rafta dururlar; buradan istediğin yere sürükleyip bırakabilirsin." };
        c.text(tx, y + si(28), a.r - tx, si(18), sub, &f.sub, WHITE, ae * 0.55, Align::Left);
        return;
    }
    // the header label: grab it to drag every file (or the picked ones) at once
    let all_on = sel.len() == files.len();
    let label = if sel.is_empty() { upper(&format!("Raf · {} dosya", files.len())) } else { upper(&format!("{} seçili", sel.len())) };
    let lw = c.measure(&label, &f.caps) + si(8);
    c.text(a.l, a.t - si(6), si(18), si(22), "\u{E76F}", &f.small_icon, WHITE, ae * 0.45, Align::Left);
    c.text(a.l + si(18), a.t - si(6), lw, si(22), &label, &f.caps, if sel.is_empty() { WHITE } else { PICK }, ae * if sel.is_empty() { 0.6 } else { 1.0 }, Align::Left);
    hit(hits, a.l, a.t - si(6), lw + si(18), si(22), Hit::ShelfDragAll);
    // "Tümü": pick everything (or let it all go)
    let tx = a.l + si(18) + lw + si(4);
    let tl = if all_on { "Hiçbiri" } else { "Tümünü seç" };
    let tw0 = c.measure(tl, &f.label) + si(16);
    let ty0 = a.t - si(6);
    let tp = super::motion::swell(super::motion::key(tl, ((tx as u64) << 20) ^ ty0 as u64), tx as f32, ty0 as f32, tw0 as f32, si(22) as f32);
    let (bx, by, bw, bh) = super::motion::swollen(tx as f32, ty0 as f32, tw0 as f32, si(22) as f32, tp);
    c.surface(bx, by, bw, bh, bh / 2.0, WHITE, 0.06 * ae);
    c.text(bx.round() as i32, by.round() as i32, bw.round() as i32, bh.round() as i32, tl, &f.label, WHITE, ae * 0.7, Align::Center);
    hit(hits, tx, ty0, tw0, si(22), Hit::ShelfSelAll);

    // one row of cards, like a shelf; the wheel slides it
    let top = a.t + si(24);
    let gap = si(8);
    let cols = 6;
    let tw = (a.w() - gap * (cols - 1)) / cols;
    let th = a.b - top;
    let start = UI.with(|u| u.borrow().list_scroll).min(files.len().saturating_sub(cols as usize));
    UI.with(|u| u.borrow_mut().list_len = files.len().saturating_sub(cols as usize));
    let d = (th - si(44)).min(tw - si(40)).min(si(84)).max(si(24));
    for (i, p) in files.iter().enumerate().skip(start).take(cols as usize) {
        let k = (i - start) as i32;
        let (x, y) = (a.l + k * (tw + gap), top);
        let gone = !p.exists();
        let on = sel.contains(p);
        let dim = if gone { 0.4 } else { 1.0 };
        if on {
            c.surface(x as f32, y as f32, tw as f32, th as f32, sf(14.0), PICK, 0.22 * ae);
            c.stroke_rrect(x as f32 + 0.5, y as f32 + 0.5, tw as f32 - 1.0, th as f32 - 1.0, sf(14.0), sf(1.5), PICK, 0.9 * ae);
        } else {
            c.surface(x as f32, y as f32, tw as f32, th as f32, sf(14.0), WHITE, 0.06 * ae);
        }
        let (ix, iy) = (x + (tw - d) / 2, y + si(10));
        match crate::shelf::thumb(p) {
            Some(cv) => c.image(&cv, ix as f32, iy as f32, d as f32, sf(10.0), ae * dim),
            None => {
                c.surface(ix as f32, iy as f32, d as f32, d as f32, sf(10.0), WHITE, 0.08 * ae);
                c.text(ix, iy, d, d, crate::shelf::glyph(p), &f.icon_big, WHITE, ae * 0.8 * dim, Align::Center);
            }
        }
        let name = raw(&crate::shelf::name(p));
        let (nx, nw, ny) = (x + si(6), tw - si(12), iy + d + si(5));
        if c.measure(&name, &f.label) > nw {
            scroll_text(c, nx, ny, nw, si(18), &name, &f.label, WHITE, ae * dim, dpi);
        } else {
            c.text(nx, ny, nw, si(18), &name, &f.label, WHITE, ae * dim, Align::Center);
        }
        c.text(nx, ny + si(17), nw, si(14), &upper(&crate::shelf::size(p)), &f.caps, if gone { 0xFF8A80 } else { WHITE }, ae * 0.5, Align::Center);
        // top-left: the pick circle; top-right: take it off the shelf
        let b = si(16);
        let (cx, cy) = ((x + si(6) + b / 2) as f32, (y + si(6) + b / 2) as f32);
        if on {
            c.fill_rrect(cx - b as f32 / 2.0, cy - b as f32 / 2.0, b as f32, b as f32, b as f32 / 2.0, PICK, ae);
            c.text(x + si(6), y + si(6), b, b, "\u{E73E}", &f.small_icon, WHITE, ae, Align::Center);
        } else {
            c.stroke_rrect(cx - b as f32 / 2.0, cy - b as f32 / 2.0, b as f32, b as f32, b as f32 / 2.0, sf(1.5), WHITE, 0.45 * ae);
        }
        hit(hits, x, y, b + si(12), b + si(12), Hit::ShelfSel(i));
        c.text(x + tw - b - si(6), y + si(6), b, b, ICON_CLEAR, &f.small_icon, WHITE, ae * 0.45, Align::Center);
        hit(hits, x + tw - b - si(10), y, b + si(10), b + si(12), Hit::ShelfDel(i));
        if sel.len() == 1 && on && !gone {
            // just one picked: a way to find it in its folder
            c.text(x + si(6), y + si(8) + b, b, b, "\u{E838}", &f.small_icon, WHITE, ae * 0.6, Align::Center);
            hit(hits, x, y + b + si(8), b + si(12), b + si(6), Hit::ShelfReveal(i));
        }
        hit(hits, x, y, tw, th, Hit::ShelfOpen(i));
    }
    // more than fit: how many are further along
    let more = files.len().saturating_sub(start + cols as usize);
    if more > 0 {
        c.text(a.r - si(60), a.b - si(16), si(56), si(14), &format!("+{more}"), &f.caps, WHITE, ae * 0.55, Align::Right);
    }
    // the box being drawn to pick files
    if let Some((p, q)) = UI.with(|u| u.borrow().pick_box) {
        let (x, y) = (p.x.min(q.x) as f32, p.y.min(q.y) as f32);
        let (w, h) = ((p.x - q.x).abs() as f32, (p.y - q.y).abs() as f32);
        c.fill_rrect(x, y, w, h, sf(4.0), PICK, 0.16 * ae);
        c.stroke_rrect(x, y, w, h, sf(4.0), sf(1.0), PICK, 0.8 * ae);
    }
    // the empty space between and around the files: press to draw a box
    hit(hits, a.l, top, a.w(), a.b - top, Hit::ShelfArea);
}

/// An on/off switch, iOS style, at (x, y).
#[allow(clippy::too_many_arguments)]
fn switch(c: &mut Canvas, key: u64, x: i32, y: i32, w: i32, h: i32, on: bool, unit: f32, ae: f32) {
    super::motion::switch(c, key, x as f32, y as f32, w as f32, h as f32, on, unit, ae);
}

/// Modlar: the profiles on the left, the picked one's length and switches on the right.
pub(super) fn modes(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32) {
    use crate::modes as md;
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let sel = md::selected();
    let running = md::active();
    // ---- the list
    let lw = si(140);
    let rh = a.h() / 4;
    let rects: Vec<(f32, f32, f32, f32)> = (0..4)
        .map(|i| (a.l as f32, (a.t + i as i32 * rh) as f32, lw as f32, (rh - si(4)) as f32))
        .collect();
    let m_sel = super::motion::select("modes-list", &rects, Some(sel), Some(sf(10.0)));
    if let Some(s) = &m_sel {
        super::motion::sel_under(c, s, false, WHITE, 0.10, ae);
    }
    for i in 0..4 {
        let y = a.t + i as i32 * rh;
        let (rx, ry, rw, rbh) = rects[i];
        if m_sel.is_none() && i == sel {
            c.surface(rx, ry, rw, rbh, sf(10.0), WHITE, 0.10 * ae);
        }
        let k = m_sel.as_ref().map_or(if i == sel { 1.0 } else { 0.0 }, |s| s.cover(rx, ry, rw, rbh));
        c.text(a.l + si(8), y, si(22), rh - si(4), md::GLYPHS[i], &f.small_icon, WHITE, ae * lerp(0.6, 1.0, k), Align::Center);
        c.text(a.l + si(36), y, lw - si(60), rh - si(4), md::NAMES[i], &f.title, WHITE, ae * lerp(0.7, 1.0, k), Align::Left);
        if running == Some(i) {
            c.fill_rrect((a.l + lw - si(16)) as f32, (y + (rh - si(4)) / 2 - si(3)) as f32, sf(6.0), sf(6.0), sf(3.0), 0x56D364, ae);
        }
        hit(hits, a.l, y, lw, rh - si(4), Hit::ModeSel(i));
    }
    if let Some(s) = &m_sel {
        super::motion::sel_over(c, s, sf(1.0), ae);
    }
    // ---- the picked profile
    let rx = a.l + lw + si(22);
    let rw = a.r - rx;
    let tm = extras::TIMER.lock().unwrap();
    let (active, rem) = (tm.active(), tm.remaining());
    drop(tm);
    let big = match (running == Some(sel), md::MINUTES[sel]) {
        (true, m) if m > 0 && active => fmt_dur(rem + Duration::from_millis(999)),
        (_, 0) => "Süresiz".to_string(),
        (_, m) => format!("{m}:00"),
    };
    c.text(rx, a.t - si(6), rw - si(120), si(44), &big, &f.mid, WHITE, ae, Align::Left);
    let (lbl, k) = if running == Some(sel) { ("Bitir", Hit::ModeEnd) } else { ("Başlat", Hit::ModeStart) };
    let bw = c.measure(lbl, &f.title) + si(34);
    button(c, f, hits, a.r - bw, a.t, bw, si(30), lbl, true, k, ae);
    let flags = md::flags(sel);
    let sy0 = a.t + si(46);
    let srh = (a.b - sy0) / 3;
    for (j, (bit, glyph, name)) in md::SWITCHES.iter().enumerate() {
        let y = sy0 + j as i32 * srh;
        let font = if *glyph == "\u{2733}" { &f.sym } else { &f.small_icon };
        c.text(rx, y, si(18), srh, glyph, font, WHITE, ae * 0.7, Align::Center);
        c.text(rx + si(28), y, rw - si(80), srh, name, &f.body, WHITE, ae * 0.92, Align::Left);
        let (sw, sh) = (si(38), si(22));
        switch(c, super::motion::key("mode-sw", j as u64), a.r - sw, y + (srh - sh) / 2, sw, sh, flags & bit != 0, sf(1.0), ae);
        hit(hits, rx, y, rw, srh, Hit::ModeSwitch(*bit));
    }
}

/// Claude is waiting for a permission: what it wants to do, and the answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn permit(c: &mut Canvas, f: &Fonts, hits: &mut Vec<(RECT, Hit)>, dpi: u32, a: Area, ae: f32, project: &str, tool: &str, text: &str) {
    let si = |v: i32| v * dpi as i32 / 96;
    let sf = |v: f32| v * dpi as f32 / 96.0;
    let pad = si(14);
    // a burnt-orange card, like Claude's on Genel
    c.surface_grad(a.l as f32, a.t as f32, a.w() as f32, a.h() as f32, sf(18.0), 0xD9772F, 0x5A250C, ae);
    let head = if project.is_empty() { "Claude izin istiyor".to_string() } else { raw(&format!("{} · {project}", crate::i18n::t("Claude izin istiyor"))) };
    c.text(a.l + pad, a.t + si(10), a.w() - pad * 2, si(16), &upper(&head), &f.caps_bold, WHITE, ae * 0.85, Align::Left);
    c.text(a.l + pad, a.t + si(30), a.w() - pad * 2, si(30), &raw(tool), &f.hero, WHITE, ae, Align::Left);
    let bh = si(32);
    let by = a.b - pad - bh;
    let tw = a.w() - pad * 2;
    c.text_wrap(a.l + pad, a.t + si(64), tw, (by - si(8) - (a.t + si(64))).max(si(18)), 0, &raw(text), &f.sub, WHITE, ae * 0.85, si(4));
    // İzin ver on the right, Reddet beside it
    let mut x = a.r - pad;
    for (lbl, primary, allow) in [("İzin ver", true, true), ("Reddet", false, false)] {
        let w = c.measure(lbl, &f.title) + si(34);
        x -= w;
        button(c, f, hits, x, by, w, bh, lbl, primary, Hit::Permit(allow), ae);
        x -= si(8);
    }
    c.text(a.l + pad, by, si(260), bh, "Cevap vermezsen Claude kendisi sorar", &f.small, WHITE, ae * 0.6, Align::Left);
}
