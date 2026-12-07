//! Settings window: a landscape Windows 11 style dialog with a sidebar of
//! pages on the left and the page's cards on the right.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::battery::Battery;
use crate::canvas::{Align, Canvas, Font};
use crate::overlay::{self, kind_icon};
use crate::state;

#[derive(Clone, Copy)]
enum Act {
    Page(usize),
    Mode(u32),
    Accent(u32),
    Size(u32),
    Lang(u32),
    Gestures,
    ClipMem(u32),
    Monitor(u32),
    League(u32),
    AllGoals,
    Tool(u32),
    ToolCols(u32),
    GoalTest,
    TabShow(u32),
    HomeSize(u32, u32),
    /// move a Genel card / a tool one place up (true) or down
    HomeMove(u32, bool),
    ToolMove(u32, bool),
    Teams,
    Lyrics,
    GeminiKey,
    GeminiGet,
    GeminiRemove,
    Calendar,
    CalendarDel(usize),
    Holidays,
    CalendarHelp,
    Wake,
    Speak,
    GameHide,
    Side(bool),
    Expand,
    Cover,
    Batteries,
    Alert,
    Autostart,
    Update,
    ClaudeHooks,
    ClaudeAlert,
    Close,
    Quit,
}

thread_local! {
    static WIN: RefCell<Option<(HWND, Vec<(RECT, Act)>)>> = const { RefCell::new(None) };
    static PAGE: Cell<usize> = const { Cell::new(0) };
    /// how far the page is scrolled down, and how far it can go (px)
    static SCROLL: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

const BG: u32 = 0x202020;
const SIDE: u32 = 0x1A1A1A;
const CARD: u32 = 0x2B2B2B;
const LINE: u32 = 0x1D1D1D;
const WHITE: u32 = 0xFFFFFF;
const WIDTH: i32 = 800;
const HEIGHT: i32 = 620;
const SIDE_W: i32 = 220;

/// (icon, title, subtitle)
const PAGES: [(&str, &str, &str); 10] = [
    ("\u{E790}", "Görünüm", "Tepe nerede ve nasıl görünsün"),
    ("\u{E8D6}", "İçerik", "Kapak, sözler ve pil bilgileri"),
    ("\u{E99A}", "Asistan", "Nova: Gemini ile çalışan sesli asistan"),
    ("\u{E787}", "Takvim", "Telefonundaki takvimi adada gör"),
    ("\u{E943}", "Claude Code", "Claude'un ne yaptığını adada gör"),
    ("\u{E772}", "Cihazlar", "Bağlı kablosuz cihazların pilleri"),
    ("\u{E909}", "Futbol", "Takip ettiğin lig ve takımların canlı skorları"),
    ("\u{E90F}", "Araçlar", "Sırala ya da kapat; kısayolları yine çalışır"),
    ("\u{E8A9}", "Düzen", "Sekmeler, Genel kartlarının sırası ve boyutu; adada hemen görünür"),
    ("\u{E713}", "Genel\u{200B}", "Başlangıç ve oyun modu"),
];

pub fn refresh() {
    WIN.with(|w| {
        if let Some((h, _)) = &*w.borrow() {
            unsafe {
                let _ = InvalidateRect(Some(*h), None, false);
            }
        }
    });
}

enum Ctrl {
    Seg(Vec<&'static str>, usize, Vec<Act>),
    Button(&'static str, Act),
    Toggle(bool, Act),
    Info(String, u32),
    /// several on/off pills that wrap: (name, on, action)
    Chips(Vec<(&'static str, bool, Act)>),
}

struct Row {
    icon: Option<&'static str>,
    label: String,
    sub: Option<&'static str>,
    ctrl: Ctrl,
    enabled: bool,
    /// fixed height at 96 dpi (0: from the subtitle)
    h: i32,
    /// ▲/▼ before the control: (up, down), each None at its end
    mv: Option<(Option<Act>, Option<Act>)>,
}

/// width of a segmented control, at 96 dpi
fn seg_w(n: usize) -> i32 {
    match n {
        0..=2 => 220,
        3 => 290,
        _ => 390,
    }
}

fn row(label: &str, sub: Option<&'static str>, ctrl: Ctrl) -> Row {
    Row { icon: None, label: label.to_string(), sub, ctrl, enabled: true, h: 0, mv: None }
}

struct Painter<'a> {
    c: &'a mut Canvas,
    dpi: u32,
    hits: Vec<(RECT, Act)>,
    accent: u32,
    /// content column
    x0: i32,
    w: i32,
    f_h1: Font,
    f_h2: Font,
    f_label: Font,
    f_sub: Font,
    f_nav: Font,
    f_icon: Font,
}

impl Painter<'_> {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }
    fn sf(&self, v: f32) -> f32 {
        v * self.dpi as f32 / 96.0
    }

    fn card(&mut self, y: &mut i32, rows: Vec<Row>) {
        let (x, w) = (self.x0, self.w);
        let heights: Vec<i32> = rows.iter().map(|r| self.s(if r.h > 0 { r.h } else if r.sub.is_some() { 64 } else { 52 })).collect();
        let total: i32 = heights.iter().sum::<i32>() + (rows.len() as i32 - 1);
        self.c.fill_rrect(x as f32, *y as f32, w as f32, total as f32, self.sf(8.0), CARD, 1.0);
        self.c.stroke_rrect(x as f32, *y as f32, w as f32, total as f32, self.sf(8.0), 1.0, 0x000000, 0.25);
        let mut ry = *y;
        for (i, (r, rh)) in rows.into_iter().zip(heights).enumerate() {
            if i > 0 {
                self.c.fill_rrect(x as f32, ry as f32, w as f32, 1.0, 0.0, LINE, 1.0);
                ry += 1;
            }
            self.row(x, ry, w, rh, r);
            ry += rh;
        }
        *y += total + self.s(16);
    }

    fn row(&mut self, x: i32, y: i32, w: i32, h: i32, r: Row) {
        let a = if r.enabled { 1.0 } else { 0.4 };
        let mut lx = x + self.s(18);
        if let Some(ic) = r.icon {
            self.c.text(lx, y, self.s(20), h, ic, &self.f_icon, WHITE, a, Align::Left);
            lx += self.s(32);
        }
        let right = x + w - self.s(18);
        let ctrl_w = match r.ctrl {
            Ctrl::Seg(ref l, ..) => self.s(seg_w(l.len()) + 10),
            Ctrl::Button(..) => self.s(150),
            Ctrl::Toggle(..) => self.s(124),
            Ctrl::Chips(..) => self.s(410),
            Ctrl::Info(ref t, _) if t.is_empty() => 0,
            Ctrl::Info(ref t, _) => self.c.measure(t, &self.f_label) + self.s(16),
        };
        let mv_w = if r.mv.is_some() { self.s(68) } else { 0 };
        let label_w = right - lx - ctrl_w - mv_w;
        if let Some((up, down)) = r.mv {
            let bs = self.s(28);
            let by = y + (h - bs) / 2;
            for (k, (g, act)) in [("\u{E70E}", up), ("\u{E70D}", down)].into_iter().enumerate() {
                let bx = right - ctrl_w - mv_w + k as i32 * (bs + self.s(4));
                let on = act.is_some() && r.enabled;
                self.c.fill_rrect(bx as f32, by as f32, bs as f32, bs as f32, self.sf(5.0), 0x373737, if on { 1.0 } else { 0.35 });
                self.c.text(bx, by, bs, bs, g, &self.f_icon, WHITE, if on { 0.9 } else { 0.25 }, Align::Center);
                if let (true, Some(act)) = (on, act) {
                    self.hits.push((RECT { left: bx, top: by, right: bx + bs, bottom: by + bs }, act));
                }
            }
        }
        match r.sub {
            Some(sub) => {
                let top = y + (h - self.s(40)) / 2;
                self.c.text(lx, top, label_w, self.s(20), &r.label, &self.f_label, WHITE, a, Align::Left);
                self.c.text(lx, top + self.s(21), label_w, self.s(18), sub, &self.f_sub, WHITE, a * 0.6, Align::Left);
            }
            None => self.c.text(lx, y, label_w, h, &r.label, &self.f_label, WHITE, a, Align::Left),
        }
        let cy = y + h / 2;
        match r.ctrl {
            Ctrl::Button(text, act) => {
                let (bw, bh) = (self.s(136), self.s(32));
                let (bx, by) = (right - bw, cy - bh / 2);
                let (xf, yf, rad) = (bx as f32, by as f32, self.sf(5.0));
                self.c.fill_rrect(xf, yf, bw as f32, bh as f32, rad, 0x373737, a);
                self.c.stroke_rrect(xf, yf, bw as f32, bh as f32, rad, 1.0, 0x4A4A4A, a);
                self.c.text(bx, by, bw, bh, text, &self.f_sub, WHITE, a, Align::Center);
                if r.enabled {
                    self.hits.push((RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, act));
                }
            }
            Ctrl::Seg(labels, sel, acts) => {
                let n = labels.len() as i32;
                let (sw, sh) = (self.s(seg_w(n as usize)), self.s(32));
                let sx = right - sw;
                let sy = cy - sh / 2;
                self.c.fill_rrect(sx as f32, sy as f32, sw as f32, sh as f32, self.sf(6.0), 0x1F1F1F, a);
                self.c.stroke_rrect(sx as f32, sy as f32, sw as f32, sh as f32, self.sf(6.0), 1.0, 0x3C3C3C, a);
                let part = sw / n;
                for i in 0..labels.len() {
                    let hx = sx + part * i as i32;
                    if i == sel {
                        let p = self.s(3);
                        let (fx, fy) = ((hx + p) as f32, (sy + p) as f32);
                        let (fw, fh) = ((part - 2 * p) as f32, (sh - 2 * p) as f32);
                        self.c.fill_rrect(fx, fy, fw, fh, self.sf(4.0), self.accent, a);
                    }
                    let tc = if i == sel { 0x000000 } else { WHITE };
                    self.c.text(hx, sy, part, sh, labels[i], &self.f_sub, tc, a, Align::Center);
                    if r.enabled {
                        self.hits.push((RECT { left: hx, top: sy, right: hx + part, bottom: sy + sh }, acts[i]));
                    }
                }
            }
            Ctrl::Toggle(on, act) => {
                let (tw, th) = (self.s(40), self.s(20));
                let tx = right - tw;
                let ty = cy - th / 2;
                let (txf, tyf, twf, thf) = (tx as f32, ty as f32, tw as f32, th as f32);
                if on {
                    self.c.fill_rrect(txf, tyf, twf, thf, thf / 2.0, self.accent, a);
                    let k = self.sf(6.0);
                    self.c.fill_rrect(txf + twf - thf / 2.0 - k, tyf + thf / 2.0 - k, 2.0 * k, 2.0 * k, k, 0x000000, a * 0.9);
                } else {
                    self.c.stroke_rrect(txf, tyf, twf, thf, thf / 2.0, 1.0, 0xCFCFCF, a * 0.8);
                    let k = self.sf(5.0);
                    self.c.fill_rrect(txf + thf / 2.0 - k, tyf + thf / 2.0 - k, 2.0 * k, 2.0 * k, k, 0xCFCFCF, a);
                }
                let state_txt = if on { "Açık" } else { "Kapalı" };
                self.c.text(tx - self.s(70), y, self.s(60), h, state_txt, &self.f_sub, WHITE, a * 0.7, Align::Right);
                if r.enabled {
                    self.hits.push((RECT { left: x, top: y, right: x + w, bottom: y + h }, act));
                }
            }
            Ctrl::Chips(chips) => {
                let (ph, gap) = (self.s(26), self.s(6));
                let x0 = right - self.s(410);
                let lines = {
                    // lay out first to center the block vertically
                    let (mut x, mut n) = (x0, 1);
                    for (name, ..) in &chips {
                        let pw = self.c.measure(name, &self.f_sub) + self.s(22);
                        if x + pw > right {
                            x = x0;
                            n += 1;
                        }
                        x += pw + gap;
                    }
                    n
                };
                let (mut x, mut py) = (x0, y + (h - (lines * ph + (lines - 1) * gap)) / 2);
                for (name, on, act) in chips {
                    let pw = self.c.measure(name, &self.f_sub) + self.s(22);
                    if x + pw > right {
                        x = x0;
                        py += ph + gap;
                    }
                    let (xf, yf) = (x as f32, py as f32);
                    if on {
                        self.c.fill_rrect(xf, yf, pw as f32, ph as f32, ph as f32 / 2.0, self.accent, a);
                    } else {
                        self.c.fill_rrect(xf, yf, pw as f32, ph as f32, ph as f32 / 2.0, 0x1F1F1F, a);
                        self.c.stroke_rrect(xf, yf, pw as f32, ph as f32, ph as f32 / 2.0, 1.0, 0x3C3C3C, a);
                    }
                    self.c.text(x, py, pw, ph, name, &self.f_sub, if on { 0x000000 } else { WHITE }, a, Align::Center);
                    if r.enabled {
                        self.hits.push((RECT { left: x, top: py, right: x + pw, bottom: py + ph }, act));
                    }
                    x += pw + gap;
                }
            }
            Ctrl::Info(text, color) => {
                self.c.text(right - ctrl_w, y, ctrl_w, h, &text, &self.f_label, color, a, Align::Right);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn button(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str, primary: bool, act: Act) {
        let (xf, yf, wf, hf, r) = (x as f32, y as f32, w as f32, h as f32, self.sf(5.0));
        if primary {
            self.c.fill_rrect(xf, yf, wf, hf, r, self.accent, 1.0);
        } else {
            self.c.fill_rrect(xf, yf, wf, hf, r, CARD, 1.0);
            self.c.stroke_rrect(xf, yf, wf, hf, r, 1.0, 0x3C3C3C, 1.0);
        }
        let tc = if primary { 0x000000 } else { WHITE };
        self.c.text(x, y, w, h, text, &self.f_label, tc, 1.0, Align::Center);
        self.hits.push((RECT { left: x, top: y, right: x + w, bottom: y + h }, act));
    }
}

fn battery_text(b: &Battery) -> (String, u32) {
    match b.level {
        None => ("Uykuda / kapalı".into(), 0x9A9A9A),
        Some(l) => {
            let color = if b.charging {
                0x6CCB5F
            } else if l <= 15 {
                0xFF6B6B
            } else if l <= 30 {
                0xFFB340
            } else {
                WHITE
            };
            (format!("%{l}{}", if b.charging { "  ⚡ şarjda" } else { "" }), color)
        }
    }
}

/// Paints the whole window and returns its click areas.
fn paint(c: &mut Canvas, dpi: u32, cw: i32, ch: i32) -> Vec<(RECT, Act)> {
    let s = |v: i32| v * dpi as i32 / 96;
    let text = w!("Segoe UI Variable Text");
    let disp = w!("Segoe UI Variable Display");
    let side = s(SIDE_W);
    let mut p = Painter {
        c,
        dpi,
        hits: Vec::new(),
        accent: state::accent(),
        x0: side + s(28),
        w: cw - side - s(56),
        f_h1: Font::new(s(26), 600, disp),
        f_h2: Font::new(s(20), 600, disp),
        f_label: Font::new(s(14), 400, text),
        f_sub: Font::new(s(12), 400, text),
        f_nav: Font::new(s(14), 400, text),
        f_icon: Font::new(s(16), 400, w!("Segoe Fluent Icons")),
    };
    p.c.clear(0xFF00_0000 | BG);
    let set = state::settings();
    let page = PAGE.with(|p| p.get()).min(PAGES.len() - 1);

    // ---- sidebar
    p.c.fill_rrect(0.0, 0.0, side as f32, ch as f32, 0.0, SIDE, 1.0);
    // a small Nova face as the logo
    let (lx, ly) = (s(24), s(22));
    let u = s(36);
    p.c.fill_rrect(lx as f32, ly as f32, u as f32, u as f32, p.sf(10.0), 0x000000, 1.0);
    for k in [-1.0f32, 1.0] {
        let ex = lx as f32 + u as f32 / 2.0 + k * p.sf(6.0) - p.sf(2.5);
        p.c.fill_rrect(ex, ly as f32 + p.sf(11.0), p.sf(5.0), p.sf(13.0), p.sf(2.5), 0xEAF4FF, 1.0);
    }
    p.c.text(lx + u + s(12), ly - s(2), s(150), s(24), "Tepe", &p.f_h2, WHITE, 1.0, Align::Left);
    p.c.text(lx + u + s(12), ly + s(20), s(150), s(18), "Asistanın: Nova", &p.f_sub, WHITE, 0.55, Align::Left);

    let mut ny = s(86);
    let nh = s(38);
    for (i, (icon, title, _)) in PAGES.iter().enumerate() {
        let (nx, nw) = (s(10), side - s(20));
        if i == page {
            p.c.fill_rrect(nx as f32, ny as f32, nw as f32, nh as f32, p.sf(6.0), 0x2D2D2D, 1.0);
            p.c.fill_rrect(nx as f32, (ny + s(11)) as f32, p.sf(3.0), (nh - s(22)) as f32, p.sf(1.5), p.accent, 1.0);
        }
        let a = if i == page { 1.0 } else { 0.8 };
        p.c.text(nx + s(16), ny, s(20), nh, icon, &p.f_icon, WHITE, a, Align::Left);
        p.c.text(nx + s(46), ny, nw - s(50), nh, title, &p.f_nav, WHITE, a, Align::Left);
        p.hits.push((RECT { left: nx, top: ny, right: nx + nw, bottom: ny + nh }, Act::Page(i)));
        ny += nh + s(4);
    }
    p.c.text(s(24), ch - s(34), side - s(40), s(18), concat!("Sürüm ", env!("CARGO_PKG_VERSION")), &p.f_sub, WHITE, 0.35, Align::Left);

    // ---- page
    let (_, title, sub) = PAGES[page];
    let scroll = SCROLL.with(|c| c.get().0);
    let mut y = s(24) - scroll;
    p.c.text(p.x0, y, p.w, s(36), title, &p.f_h1, WHITE, 1.0, Align::Left);
    y += s(38);
    p.c.text(p.x0, y, p.w, s(18), sub, &p.f_sub, WHITE, 0.55, Align::Left);
    y += s(32);

    match page {
        0 => {
            let mut side_row = row(
                "Görev çubuğundaki yeri",
                None,
                Ctrl::Seg(vec!["Saatin yanı", "Sol uç"], if set.bottom_right { 0 } else { 1 }, vec![Act::Side(true), Act::Side(false)]),
            );
            side_row.enabled = set.strip();
            let mut expand = row("Üzerine gelince büyüsün", None, Ctrl::Toggle(set.expand, Act::Expand));
            // which screen: the main one or any other
            const SCREENS: [&str; 5] = ["Ana ekran", "1. ekran", "2. ekran", "3. ekran", "4. ekran"];
            let n = crate::overlay::monitors().len().clamp(1, 4);
            let screen = row(
                "Hangi ekranda",
                None,
                Ctrl::Seg(SCREENS[..=n].to_vec(), (set.monitor as usize).min(n), (0..=n as u32).map(Act::Monitor).collect()),
            );
            expand.enabled = set.island();
            p.card(
                &mut y,
                vec![
                    row(
                        "Nerede gösterilsin",
                        Some("İkisi birden: şeritte müzik ve pil, adada her şey"),
                        Ctrl::Seg(
                            vec!["Görev çubuğu", "Üstte ada", "İkisi birden"],
                            set.mode as usize,
                            vec![Act::Mode(0), Act::Mode(1), Act::Mode(2)],
                        ),
                    ),
                    side_row,
                    expand,
                    screen,
                ],
            );
            let mut accent = row(
                "Vurgu rengi",
                None,
                Ctrl::Seg(
                    vec!["Kapak", "Windows", "Turuncu", "Mavi", "Yeşil", "Pembe"],
                    set.accent as usize,
                    (0..6).map(Act::Accent).collect(),
                ),
            );
            accent.enabled = set.island();
            let mut size = row(
                "Ada boyutu",
                None,
                Ctrl::Seg(vec!["Küçük", "Normal", "Büyük"], set.size as usize, vec![Act::Size(0), Act::Size(1), Act::Size(2)]),
            );
            size.enabled = set.island();
            let gest = row("Göz animasyonları", None, Ctrl::Toggle(set.gestures, Act::Gestures));
            let lang = row("Dil", Some("Dil · Language"), Ctrl::Seg(vec!["Türkçe", "English"], set.lang.min(1) as usize, vec![Act::Lang(0), Act::Lang(1)]));
            p.card(&mut y, vec![lang, accent, size, gest]);
        }
        1 => p.card(
            &mut y,
            vec![
                row("Albüm kapağı", None, Ctrl::Toggle(set.cover, Act::Cover)),
                row("Pil seviyeleri", Some("Görev çubuğu şeridinde"), Ctrl::Toggle(set.batteries, Act::Batteries)),
                row("Şarkı sözleri", Some("Adanın Müzik sekmesinde; lrclib.net'ten bulunur"), Ctrl::Toggle(set.lyrics, Act::Lyrics)),
                row("Düşük pil bildirimi", Some("%15'in altına inince bir kez uyarır"), Ctrl::Toggle(set.low_alert, Act::Alert)),
                row(
                    "Pano resim belleği",
                    Some("Kopyalanan resimler en çok bu kadar yer kaplar"),
                    Ctrl::Seg(vec!["100 MB", "250 MB", "500 MB", "1 GB"], set.clip_mem as usize, (0..4).map(Act::ClipMem).collect()),
                ),
            ],
        ),
        3 => {
            use crate::extras;
            let urls = extras::calendar_urls();
            let info = extras::CAL_INFO.lock().unwrap().clone();
            let mut rows = vec![
                row(
                    "1. Google Takvim ayarlarını aç",
                    Some("Soldan bir takvim seç › en altta \"iCal biçimindeki gizli adres\" › kopyala"),
                    Ctrl::Button("Tarayıcıda aç", Act::CalendarHelp),
                ),
                row(
                    "2. Kopyaladığın takvimi ekle",
                    Some("Her takvimin (Aile, Görevler…) adresi ayrı; her biri için tekrarla"),
                    Ctrl::Button("Panodan ekle", Act::Calendar),
                ),
                row("Türkiye'deki tatiller", None, Ctrl::Toggle(extras::has_holidays(), Act::Holidays)),
            ];
            let mut n = 0;
            for (i, u) in urls.iter().enumerate() {
                if u == extras::HOLIDAYS_TR {
                    continue;
                }
                n += 1;
                let label = match info.get(i) {
                    Some(Ok(name)) => name.clone(),
                    Some(Err(e)) => format!("Takvim {} · {e}", n),
                    None => format!("Takvim {}", n),
                };
                let mut r = row(&label, None, Ctrl::Button("Kaldır", Act::CalendarDel(i)));
                r.icon = Some("\u{E787}");
                rows.push(r);
            }
            if urls.is_empty() {
                rows.push(row(
                    "Samsung telefon",
                    Some("Samsung Takvim'de etkinlikleri Google hesabındaki takvime kaydet"),
                    Ctrl::Info(String::new(), WHITE),
                ));
            }
            p.card(&mut y, rows);
        }
        2 => {
            let has = crate::gemini::has_key();
            let mut rows = vec![row(
                if has { "Gemini API anahtarı kayıtlı" } else { "Gemini API anahtarı" },
                Some("Şifreli saklanır; yalnız soru sorunca kullanılır"),
                Ctrl::Button(if has { "Değiştir" } else { "Anahtar ekle" }, Act::GeminiKey),
            )];
            if has {
                rows.push(row("Anahtarı sil", None, Ctrl::Button("Sil", Act::GeminiRemove)));
            } else {
                rows.push(row("Ücretsiz anahtar al", Some("Google AI Studio açılır"), Ctrl::Button("Tarayıcıda aç", Act::GeminiGet)));
            }
            let mut wake = row(
                "\"Nova\" diye seslenince dinlesin",
                Some("Uyandırma sözcüğü cihazda tanınır; mikrofon açık kalır"),
                Ctrl::Toggle(set.wake, Act::Wake),
            );
            wake.enabled = has;
            rows.push(wake);
            rows.push(row("Cevapları sesli oku", Some("Sesli sorulara Türkçe sesle cevap verir"), Ctrl::Toggle(set.speak, Act::Speak)));
            rows.push(row("Kısayollar", Some("Yazarak sor · sesle sor"), Ctrl::Info("Ctrl+Alt+G  ·  Ctrl+Alt+Space".into(), WHITE)));
            p.card(&mut y, rows);
        }
        4 => p.card(
            &mut y,
            vec![
                row(
                    "Claude Code'a bağla",
                    Some("Hook'ları ~/.claude/settings.json'a ekler"),
                    Ctrl::Toggle(crate::claude::hooks_installed(), Act::ClaudeHooks),
                ),
                row("Claude bildirimleri", Some("Bitince ya da izin isteyince haber verir"), Ctrl::Toggle(set.claude_alert, Act::ClaudeAlert)),
            ],
        ),
        5 => {
            let batts = state::STATE.lock().unwrap().batteries.clone();
            let rows: Vec<Row> = if batts.is_empty() {
                vec![row("Bağlı kablosuz cihaz bulunamadı", None, Ctrl::Info(String::new(), WHITE))]
            } else {
                batts
                    .iter()
                    .map(|b| {
                        let (t, c) = battery_text(b);
                        Row { icon: Some(kind_icon(b.kind)), label: b.name.to_string(), sub: None, ctrl: Ctrl::Info(t, c), enabled: true, h: 0, mv: None }
                    })
                    .collect()
            };
            p.card(&mut y, rows);
        }
        6 => {
            use crate::football;
            let teams = football::teams();
            let mut fav = row(
                &if teams.is_empty() { "Favori takım yok".to_string() } else { teams.join(", ") },
                Some("Bu takımların golü, maç başı ve maç sonu bildirilir"),
                Ctrl::Button("Takımları düzenle", Act::Teams),
            );
            fav.icon = Some("\u{E734}");
            let chips = football::LEAGUES.iter().enumerate().map(|(i, l)| (l.1, set.leagues & (1 << i) != 0, Act::League(i as u32))).collect();
            let mut leagues = row("Ligler", None, Ctrl::Chips(chips));
            leagues.h = 132;
            p.card(
                &mut y,
                vec![
                    fav,
                    leagues,
                    row("Bu liglerdeki tüm golleri bildir", None, Ctrl::Toggle(set.all_goals, Act::AllGoals)),
                    row("Gol efektini dene", Some("Adada bir örnek gol oynatır"), Ctrl::Button("Oynat", Act::GoalTest)),
                ],
            );
        }
        7 => {
            let names = crate::tools::TOOL_NAMES;
            let ord = state::order(set.tool_order, names.len());
            let last = ord.len() - 1;
            let tools: Vec<Row> = ord
                .iter()
                .enumerate()
                .map(|(k, &i)| {
                    let i32_ = i as u32;
                    let mut r = row(names[i], None, Ctrl::Toggle(set.tools_hidden & (1 << i) == 0, Act::Tool(i32_)));
                    r.h = 44;
                    r.mv = Some(((k > 0).then_some(Act::ToolMove(i32_, true)), (k < last).then_some(Act::ToolMove(i32_, false))));
                    r
                })
                .collect();
            let cols = row(
                "Döşeme boyutu",
                Some("Bir satırdaki araç sayısı"),
                Ctrl::Seg(vec!["Büyük", "Normal", "Küçük"], (set.tool_cols.clamp(3, 5) - 3) as usize, vec![Act::ToolCols(3), Act::ToolCols(4), Act::ToolCols(5)]),
            );
            p.card(&mut y, vec![cols]);
            p.card(&mut y, tools);
        }
        8 => {
            let names = crate::overlay::tab_names();
            let chips = names.iter().enumerate().skip(1).map(|(i, n)| (*n, set.tabs_hidden & (1 << i) == 0, Act::TabShow(i as u32))).collect();
            let mut tabs = row("Sekmeler", None, Ctrl::Chips(chips));
            tabs.h = 110;
            p.card(&mut y, vec![tabs]);
            let names = crate::overlay::HOME_WIDGETS;
            let ord = state::order(set.home_order, names.len());
            let last = ord.len() - 1;
            let rows = ord
                .iter()
                .enumerate()
                .map(|(k, &i)| {
                    let cur = ((set.home_sizes >> (2 * i)) & 3).min(2) as usize;
                    let i = i as u32;
                    let mut r = row(names[i as usize], None, Ctrl::Seg(vec!["Kapalı", "Yarım", "Tam"], cur, vec![Act::HomeSize(i, 0), Act::HomeSize(i, 1), Act::HomeSize(i, 2)]));
                    r.h = 48;
                    r.mv = Some(((k > 0).then_some(Act::HomeMove(i, true)), (k < last).then_some(Act::HomeMove(i, false))));
                    r
                })
                .collect();
            p.card(&mut y, rows);
        }
        _ => {
            p.card(
                &mut y,
                vec![
                    row("Windows ile başlat", None, Ctrl::Toggle(state::autostart_enabled(), Act::Autostart)),
                    {
                        use crate::update::{Status, VERSION};
                        let (label, button) = match crate::update::status() {
                            Status::Idle => (format!("Sürüm {VERSION}"), "Denetle"),
                            Status::Checking => (format!("Sürüm {VERSION} · denetleniyor…"), "Bekle…"),
                            Status::UpToDate => (format!("Sürüm {VERSION} · en güncel sürüm"), "Denetle"),
                            Status::Available(t) => (format!("Sürüm {VERSION} · {t} hazır"), "Güncelle"),
                            Status::Downloading(t) => (format!("{t} indiriliyor, birazdan yeniden açılır…"), "Bekle…"),
                            Status::Error(e) => (format!("Sürüm {VERSION} · {e}"), "Tekrar dene"),
                        };
                        let mut r = row(&label, Some("Güncellemeleri denetle: GitHub'daki son sürümü indirip kurar, ayarlar korunur"), Ctrl::Button(button, Act::Update));
                        r.icon = Some("\u{E895}");
                        r
                    },
                    row(
                        "Oyunlarda gizlen ve dur",
                        Some("Tam ekran oyun ya da video açıkken kaybolur, arka planda çalışmaz"),
                        Ctrl::Toggle(set.game_hide, Act::GameHide),
                    ),
                ],
            );
            p.card(&mut y, vec![row("Uygulamayı kapat", Some("Tepe ve Nova tamamen kapanır"), Ctrl::Button("Çıkış", Act::Quit))]);
        }
    }

    let bw = s(120);
    let (bx, by) = (cw - s(28) - bw, ch - s(24) - s(34));
    // long pages scroll; the bottom row with the button stays put
    let foot = by - s(12);
    let max = (y + scroll + s(12) - foot).max(0);
    SCROLL.with(|c| c.set((scroll.min(max), max)));
    p.c.fill_rrect(side as f32, foot as f32, (cw - side) as f32, (ch - foot) as f32, 0.0, BG, 1.0);
    p.hits.retain(|(r, _)| r.left < side || (r.top >= 0 && r.bottom <= foot));
    if max > 0 {
        // a thin scroll indicator
        let track = foot - s(24);
        let th = (track * track / (track + max)).max(s(30));
        let ty = s(12) + (track - th) * scroll.min(max) / max;
        p.c.fill_rrect((cw - s(8)) as f32, ty as f32, p.sf(3.0), th as f32, p.sf(1.5), WHITE, 0.25);
    }
    p.button(bx, by, bw, s(34), "Tamam", true, Act::Close);
    p.hits
}

fn apply(h: HWND, a: Act) {
    let mut s = state::settings();
    match a {
        Act::Page(i) => {
            PAGE.with(|p| p.set(i));
            SCROLL.with(|c| c.set((0, 0)));
            crate::overlay::settings_preview(Some(i));
            refresh();
            return;
        }
        Act::Mode(m) => s.mode = m,
        Act::Accent(a) => s.accent = a,
        Act::Size(z) => s.size = z,
        Act::Lang(l) => s.lang = l,
        Act::Gestures => s.gestures = !s.gestures,
        Act::ClipMem(m) => s.clip_mem = m,
        Act::Monitor(m) => s.monitor = m,
        Act::League(i) => s.leagues ^= 1 << i,
        Act::AllGoals => s.all_goals = !s.all_goals,
        Act::Tool(i) => s.tools_hidden ^= 1 << i,
        Act::ToolCols(n) => s.tool_cols = n,
        Act::GoalTest => {
            // the effect plays on the small island: let it close first
            crate::overlay::settings_preview(None);
            crate::football::demo_goal();
            return;
        }
        Act::TabShow(i) => s.tabs_hidden ^= 1 << i,
        Act::HomeSize(i, z) => s.home_sizes = (s.home_sizes & !(3 << (2 * i))) | (z << (2 * i)),
        Act::HomeMove(i, up) => s.home_order = state::moved(s.home_order, crate::overlay::HOME_WIDGETS.len(), i as usize, up),
        Act::ToolMove(i, up) => s.tool_order = state::moved(s.tool_order, crate::tools::TOOL_NAMES.len(), i as usize, up),
        Act::Teams => {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let dpi = unsafe { GetDpiForWindow(h) };
            let k = |v: i32| v * dpi as i32 / 96;
            let mid = (r.top + r.bottom) / 2;
            let rect = RECT { left: r.left + k(SIDE_W + 28), top: mid - k(22), right: r.right - k(28), bottom: mid + k(22) };
            crate::input::open(crate::input::Purpose::Teams, rect, dpi, Some(h));
            return;
        }
        Act::Lyrics => s.lyrics = !s.lyrics,
        Act::Wake => s.wake = !s.wake,
        Act::Speak => s.speak = !s.speak,
        Act::GameHide => s.game_hide = !s.game_hide,
        Act::GeminiKey => {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let dpi = unsafe { GetDpiForWindow(h) };
            let k = |v: i32| v * dpi as i32 / 96;
            let mid = (r.top + r.bottom) / 2;
            let rect = RECT { left: r.left + k(SIDE_W + 28), top: mid - k(22), right: r.right - k(28), bottom: mid + k(22) };
            crate::input::open(crate::input::Purpose::ApiKey, rect, dpi, Some(h));
            return;
        }
        Act::GeminiGet => {
            unsafe {
                windows::Win32::UI::Shell::ShellExecuteW(
                    Some(h),
                    w!("open"),
                    w!("https://aistudio.google.com/apikey"),
                    windows::core::PCWSTR::null(),
                    windows::core::PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
            return;
        }
        Act::Calendar => {
            // copied from the browser already: one click is enough
            if let Some(u) = crate::extras::clipboard_text(h).filter(|u| crate::extras::looks_like_ical(u)) {
                crate::extras::set_calendar_url(&u);
                refresh();
                return;
            }
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let dpi = unsafe { GetDpiForWindow(h) };
            let k = |v: i32| v * dpi as i32 / 96;
            let mid = (r.top + r.bottom) / 2;
            let rect = RECT { left: r.left + k(SIDE_W + 28), top: mid - k(22), right: r.right - k(28), bottom: mid + k(22) };
            crate::input::open(crate::input::Purpose::Calendar, rect, dpi, Some(h));
            return;
        }
        Act::CalendarDel(i) => {
            crate::extras::remove_calendar(i);
            refresh();
            return;
        }
        Act::Holidays => {
            let ex = &crate::extras::HOLIDAYS_TR.to_string();
            match crate::extras::calendar_urls().iter().position(|u| u == ex) {
                Some(i) => crate::extras::remove_calendar(i),
                None => crate::extras::set_calendar_url(ex),
            }
            refresh();
            return;
        }
        Act::CalendarHelp => {
            unsafe {
                windows::Win32::UI::Shell::ShellExecuteW(
                    Some(h),
                    w!("open"),
                    w!("https://calendar.google.com/calendar/r/settings"),
                    windows::core::PCWSTR::null(),
                    windows::core::PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
            return;
        }
        Act::GeminiRemove => {
            crate::gemini::set_key("");
            refresh();
            return;
        }
        Act::Side(right) => s.bottom_right = right,
        Act::Expand => s.expand = !s.expand,
        Act::Cover => s.cover = !s.cover,
        Act::Batteries => s.batteries = !s.batteries,
        Act::Alert => s.low_alert = !s.low_alert,
        Act::ClaudeAlert => s.claude_alert = !s.claude_alert,
        Act::ClaudeHooks => {
            if let Err(e) = crate::claude::install(!crate::claude::hooks_installed()) {
                let text: Vec<u16> = e.encode_utf16().chain(Some(0)).collect();
                unsafe {
                    MessageBoxW(Some(h), windows::core::PCWSTR(text.as_ptr()), w!("Tepe"), MB_ICONWARNING);
                }
            }
            refresh();
            return;
        }
        Act::Update => {
            use crate::update::Status;
            match crate::update::status() {
                Status::Available(_) => crate::update::install(),
                Status::Checking | Status::Downloading(_) => {}
                _ => crate::update::check(false),
            }
            refresh();
            return;
        }
        Act::Autostart => {
            state::set_autostart(!state::autostart_enabled());
            refresh();
            return;
        }
        Act::Close => {
            unsafe {
                let _ = DestroyWindow(h);
            }
            return;
        }
        Act::Quit => {
            unsafe {
                let _ = DestroyWindow(h);
                let _ = DestroyWindow(state::overlay());
            }
            return;
        }
    }
    let leagues_changed = s.leagues != state::settings().leagues;
    state::save(&s);
    if leagues_changed {
        crate::football::refresh();
    }
    overlay::apply_settings();
}

fn hit(lp: LPARAM) -> Option<Act> {
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    WIN.with(|w| {
        w.borrow().as_ref().and_then(|(_, hits)| {
            hits.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|h| h.1)
        })
    })
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(h, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            let dpi = GetDpiForWindow(h);
            if let Some(mut c) = Canvas::new(rc.right, rc.bottom) {
                let hits = paint(&mut c, dpi, rc.right, rc.bottom);
                c.blit_from(hdc, 0, rc.right, rc.bottom);
                WIN.with(|w| {
                    if let Some(st) = &mut *w.borrow_mut() {
                        st.1 = hits;
                    }
                });
            }
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let step = 70 * GetDpiForWindow(h) as i32 / 96;
            let changed = SCROLL.with(|c| {
                let (s, max) = c.get();
                let n = (s - d.signum() * step).clamp(0, max);
                c.set((n, max));
                n != s
            });
            if changed {
                let _ = InvalidateRect(Some(h), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(a) = hit(lp) {
                apply(h, a);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(h, &mut pt);
                let at = LPARAM(((pt.y as u16 as isize) << 16) | pt.x as u16 as isize);
                if hit(at).is_some() {
                    let _ = SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    return LRESULT(1);
                }
            }
            DefWindowProcW(h, msg, wp, lp)
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        }
        WM_DESTROY => {
            WIN.with(|w| *w.borrow_mut() = None);
            crate::overlay::settings_preview(None);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Windows refuses focus to background apps; a topmost flip still lifts it.
fn bring_to_front(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, SW_SHOWNORMAL);
        let flags = SWP_NOMOVE | SWP_NOSIZE;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        let _ = SetForegroundWindow(h);
    }
}

/// Opens the window on one page (3 = calendar).
pub fn open_page(page: usize) {
    PAGE.with(|p| p.set(page));
    refresh();
    open();
}

pub fn open() {
    if let Some(h) = WIN.with(|w| w.borrow().as_ref().map(|s| s.0)) {
        bring_to_front(h);
        return;
    }
    // TEPE_SETTINGS_PAGE=0..5 opens on a page (screenshots)
    if let Some(n) = std::env::var("TEPE_SETTINGS_PAGE").ok().and_then(|v| v.parse::<usize>().ok()) {
        PAGE.with(|p| p.set(n));
    }
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("TepeSettings");
        let icon_big = crate::tray::make_icon(32).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon_big,
            ..Default::default()
        };
        RegisterClassW(&wc); // fails harmlessly when already registered

        let dpi = GetDpiForSystem();
        let s = |v: i32| v * dpi as i32 / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut RECT as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let mut r = RECT { left: 0, top: 0, right: s(WIDTH), bottom: s(HEIGHT) };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        let (ww, wh) = (r.right - r.left, (r.bottom - r.top).min(wa.bottom - wa.top));
        let x = wa.left + (wa.right - wa.left - ww) / 2;
        // below the island, so changes show on it while the window is open
        let y = (wa.top + (wa.bottom - wa.top - wh) / 2).max(wa.top + s(250)).min(wa.bottom - wh).max(wa.top);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), class, &windows::core::HSTRING::from(&*crate::i18n::t("Tepe Ayarları")), style, x, y, ww, wh, None, None, Some(inst.into()), None)
        else {
            return;
        };
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const c_void, 4);
        let caption = COLORREF(SIDE);
        let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &caption as *const COLORREF as *const c_void, 4);
        let _ = SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon_big.0 as isize)));
        WIN.with(|w| *w.borrow_mut() = Some((h, Vec::new())));
        bring_to_front(h);
        crate::overlay::settings_preview(Some(PAGE.with(|p| p.get())));
    }
}
