//! Settings window, custom drawn in a Windows 11 dark style.

use std::cell::RefCell;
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
    Mode(u32),
    Lyrics,
    GeminiKey,
    GeminiGet,
    GeminiRemove,
    Side(bool),
    Expand,
    Cover,
    Batteries,
    Alert,
    Autostart,
    ClaudeHooks,
    ClaudeAlert,
    Close,
    Quit,
}

thread_local! {
    static WIN: RefCell<Option<(HWND, Vec<(RECT, Act)>)>> = const { RefCell::new(None) };
    /// (scroll offset, content height) in pixels
    static SCROLL: RefCell<(i32, i32)> = const { RefCell::new((0, 0)) };
}

const BG: u32 = 0x202020;
const CARD: u32 = 0x2B2B2B;
const LINE: u32 = 0x1D1D1D;
const WHITE: u32 = 0xFFFFFF;
const WIDTH: i32 = 480;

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
}

struct Row {
    icon: Option<&'static str>,
    label: String,
    sub: Option<&'static str>,
    ctrl: Ctrl,
    enabled: bool,
}

fn row(label: &str, sub: Option<&'static str>, ctrl: Ctrl) -> Row {
    Row { icon: None, label: label.to_string(), sub, ctrl, enabled: true }
}

struct Painter<'a> {
    c: &'a mut Canvas,
    dpi: u32,
    hits: Vec<(RECT, Act)>,
    accent: u32,
    f_h1: Font,
    f_label: Font,
    f_sub: Font,
    f_sec: Font,
    f_icon: Font,
}

impl Painter<'_> {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }
    fn sf(&self, v: f32) -> f32 {
        v * self.dpi as f32 / 96.0
    }

    fn section(&mut self, y: &mut i32, title: &str) {
        let (x, w, h) = (self.s(22), self.s(WIDTH - 44), self.s(20));
        self.c.text(x, *y, w, h, title, &self.f_sec, WHITE, 1.0, Align::Left);
        *y += h + self.s(8);
    }

    fn card(&mut self, y: &mut i32, rows: Vec<Row>) {
        let x = self.s(20);
        let w = self.s(WIDTH - 40);
        let heights: Vec<i32> = rows.iter().map(|r| self.s(if r.sub.is_some() { 62 } else { 50 })).collect();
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
        *y += total + self.s(18);
    }

    fn row(&mut self, x: i32, y: i32, w: i32, h: i32, r: Row) {
        let a = if r.enabled { 1.0 } else { 0.4 };
        let mut lx = x + self.s(16);
        if let Some(ic) = r.icon {
            self.c.text(lx, y, self.s(20), h, ic, &self.f_icon, WHITE, a, Align::Left);
            lx += self.s(30);
        }
        let right = x + w - self.s(16);
        let ctrl_w = match r.ctrl {
            Ctrl::Seg(ref l, ..) => self.s(if l.len() > 2 { 282 } else { 222 }),
            Ctrl::Button(..) => self.s(150),
            Ctrl::Toggle(..) => self.s(124),
            Ctrl::Info(..) => self.s(170),
        };
        let label_w = right - lx - ctrl_w;
        match r.sub {
            Some(sub) => {
                let top = y + (h - self.s(38)) / 2;
                self.c.text(lx, top, label_w, self.s(20), &r.label, &self.f_label, WHITE, a, Align::Left);
                self.c.text(lx, top + self.s(20), label_w, self.s(18), sub, &self.f_sub, WHITE, a * 0.6, Align::Left);
            }
            None => self.c.text(lx, y, label_w, h, &r.label, &self.f_label, WHITE, a, Align::Left),
        }
        let cy = y + h / 2;
        match r.ctrl {
            Ctrl::Button(text, act) => {
                let (bw, bh) = (self.s(130), self.s(30));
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
                let (sw, sh) = (self.s(if n > 2 { 270 } else { 210 }), self.s(32));
                let sx = right - sw;
                let sy = cy - sh / 2;
                self.c.fill_rrect(sx as f32, sy as f32, sw as f32, sh as f32, self.sf(6.0), 0x1F1F1F, a);
                self.c.stroke_rrect(sx as f32, sy as f32, sw as f32, sh as f32, self.sf(6.0), 1.0, 0x3C3C3C, a);
                let half = sw / n;
                for i in 0..labels.len() {
                    let hx = sx + half * i as i32;
                    if i == sel {
                        let p = self.s(3);
                        self.c.fill_rrect(
                            (hx + p) as f32,
                            (sy + p) as f32,
                            (half - 2 * p) as f32,
                            (sh - 2 * p) as f32,
                            self.sf(4.0),
                            self.accent,
                            a,
                        );
                    }
                    let tc = if i == sel { 0x000000 } else { WHITE };
                    self.c.text(hx, sy, half, sh, labels[i], &self.f_sub, tc, a, Align::Center);
                    if r.enabled {
                        self.hits.push((RECT { left: hx, top: sy, right: hx + half, bottom: sy + sh }, acts[i]));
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
            Ctrl::Info(text, color) => {
                self.c.text(right - self.s(160), y, self.s(160), h, &text, &self.f_label, color, a, Align::Right);
            }
        }
    }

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

/// Paints the whole window and returns its content height and click areas.
fn paint(c: &mut Canvas, dpi: u32) -> (i32, Vec<(RECT, Act)>) {
    let s = |v: i32| v * dpi as i32 / 96;
    let ui = w!("Segoe UI");
    let mut p = Painter {
        c,
        dpi,
        hits: Vec::new(),
        accent: state::accent(),
        f_h1: Font::new(s(22), 600, ui),
        f_label: Font::new(s(13), 400, ui),
        f_sub: Font::new(s(12), 400, ui),
        f_sec: Font::new(s(13), 600, ui),
        f_icon: Font::new(s(16), 400, w!("Segoe Fluent Icons")),
    };
    p.c.clear(0xFF00_0000 | BG);
    let set = state::settings();
    let batts = state::STATE.lock().unwrap().batteries.clone();

    let mut y = s(18);
    p.c.text(s(22), y, s(300), s(32), "Seritbar", &p.f_h1, WHITE, 1.0, Align::Left);
    y += s(32);
    p.c.text(s(22), y, s(400), s(18), "Şarkı, piller, Claude Code ve Gemini", &p.f_sub, WHITE, 0.6, Align::Left);
    y += s(34);

    p.section(&mut y, "Görünüm");
    let mut side = row(
        "Görev çubuğundaki yeri",
        None,
        Ctrl::Seg(vec!["Saatin yanı", "Sol uç"], if set.bottom_right { 0 } else { 1 }, vec![Act::Side(true), Act::Side(false)]),
    );
    side.enabled = set.strip();
    let mut expand = row("Üzerine gelince büyüsün", Some("Ada; şerit yalnız müzik ve pili gösterir"), Ctrl::Toggle(set.expand, Act::Expand));
    expand.enabled = set.island();
    p.card(
        &mut y,
        vec![
            row(
                "Nerede gösterilsin",
                None,
                Ctrl::Seg(
                    vec!["Görev çubuğu", "Üstte ada", "İkisi birden"],
                    set.mode as usize,
                    vec![Act::Mode(0), Act::Mode(1), Act::Mode(2)],
                ),
            ),
            side,
            expand,
        ],
    );

    p.section(&mut y, "İçerik");
    p.card(
        &mut y,
        vec![
            row("Albüm kapağı", None, Ctrl::Toggle(set.cover, Act::Cover)),
            row("Pil seviyeleri", None, Ctrl::Toggle(set.batteries, Act::Batteries)),
            row("Şarkı sözleri", Some("Adada; lrclib.net'ten şarkı adına göre bulunur"), Ctrl::Toggle(set.lyrics, Act::Lyrics)),
            row("Düşük pil bildirimi", Some("%15'in altına inince bir kez uyarır"), Ctrl::Toggle(set.low_alert, Act::Alert)),
        ],
    );

    p.section(&mut y, "Claude Code");
    p.card(
        &mut y,
        vec![
            row(
                "Claude Code'a bağla",
                Some("Hook'ları ~/.claude/settings.json'a ekler"),
                Ctrl::Toggle(crate::claude::hooks_installed(), Act::ClaudeHooks),
            ),
            row(
                "Claude bildirimleri",
                Some("Bitince ya da izin isteyince haber verir"),
                Ctrl::Toggle(set.claude_alert, Act::ClaudeAlert),
            ),
        ],
    );

    p.section(&mut y, "Gemini");
    let has = crate::gemini::has_key();
    let mut grows = vec![row(
        if has { "API anahtarı kayıtlı" } else { "API anahtarı" },
        Some("Şifreli saklanır; yalnız soru sorunca kullanılır"),
        Ctrl::Button(if has { "Değiştir" } else { "Anahtar ekle" }, Act::GeminiKey),
    )];
    if has {
        grows.push(row("Anahtarı sil", None, Ctrl::Button("Sil", Act::GeminiRemove)));
    } else {
        grows.push(row("Ücretsiz anahtar al", Some("Google AI Studio açılır"), Ctrl::Button("Tarayıcıda aç", Act::GeminiGet)));
    }
    grows.push(row("Kısayol", Some("Her yerden Gemini'ye sor"), Ctrl::Info("Ctrl+Alt+G".into(), WHITE)));
    p.card(&mut y, grows);

    p.section(&mut y, "Cihazlar");
    let rows: Vec<Row> = if batts.is_empty() {
        vec![row("Bağlı kablosuz cihaz bulunamadı", None, Ctrl::Info(String::new(), WHITE))]
    } else {
        batts
            .iter()
            .map(|b| {
                let (t, c) = battery_text(b);
                Row { icon: Some(kind_icon(b.kind)), label: b.name.to_string(), sub: None, ctrl: Ctrl::Info(t, c), enabled: true }
            })
            .collect()
    };
    p.card(&mut y, rows);

    p.section(&mut y, "Genel");
    p.card(&mut y, vec![row("Windows ile başlat", None, Ctrl::Toggle(state::autostart_enabled(), Act::Autostart))]);

    y += s(2);
    let bw = s(130);
    p.button(s(20), y, s(150), s(34), "Uygulamadan çık", false, Act::Quit);
    p.button(s(WIDTH - 20) - bw, y, bw, s(34), "Tamam", true, Act::Close);
    y += s(34) + s(20);
    (y, p.hits)
}

fn apply(h: HWND, a: Act) {
    let mut s = state::settings();
    match a {
        Act::Mode(m) => s.mode = m,
        Act::Lyrics => s.lyrics = !s.lyrics,
        Act::GeminiKey => {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let dpi = unsafe { GetDpiForWindow(h) };
            let k = |v: i32| v * dpi as i32 / 96;
            let mid = (r.top + r.bottom) / 2;
            let rect = RECT { left: r.left + k(24), top: mid - k(22), right: r.right - k(24), bottom: mid + k(22) };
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
                    MessageBoxW(Some(h), windows::core::PCWSTR(text.as_ptr()), w!("Seritbar"), MB_ICONWARNING);
                }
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
    state::save(&s);
    overlay::apply_settings();
}

fn hit(lp: LPARAM) -> Option<Act> {
    let off = SCROLL.with(|s| s.borrow().0);
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32 + off);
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
            let full = Canvas::new(1, 1).map_or(rc.bottom, |mut p| paint(&mut p, dpi).0).max(rc.bottom);
            let off = SCROLL.with(|s| {
                let mut s = s.borrow_mut();
                s.1 = full;
                s.0 = s.0.clamp(0, full - rc.bottom);
                s.0
            });
            if let Some(mut c) = Canvas::new(rc.right, full) {
                let (_, hits) = paint(&mut c, dpi);
                c.blit_from(hdc, off, rc.right, rc.bottom);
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
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            SCROLL.with(|s| s.borrow_mut().0 -= delta * 60 * GetDpiForWindow(h) as i32 / 96 / 120);
            let _ = InvalidateRect(Some(h), None, false);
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

pub fn open() {
    if let Some(h) = WIN.with(|w| w.borrow().as_ref().map(|s| s.0)) {
        bring_to_front(h);
        return;
    }
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("SeritbarSettings");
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
        let height = {
            let Some(mut probe) = Canvas::new(1, 1) else { return };
            paint(&mut probe, dpi).0
        };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut RECT as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let max_h = ((wa.bottom - wa.top) * 88 / 100).max(s(300));
        SCROLL.with(|sc| *sc.borrow_mut() = (0, height));
        let mut r = RECT { left: 0, top: 0, right: s(WIDTH), bottom: height.min(max_h) };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let Ok(h) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Seritbar Ayarları"),
            style,
            (sw - ww) / 2,
            (sh - wh) / 2,
            ww,
            wh,
            None,
            None,
            Some(inst.into()),
            None,
        ) else {
            return;
        };
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const c_void, 4);
        let caption = COLORREF(BG);
        let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &caption as *const COLORREF as *const c_void, 4);
        let _ = SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon_big.0 as isize)));
        WIN.with(|w| *w.borrow_mut() = Some((h, Vec::new())));
        bring_to_front(h);
    }
}
