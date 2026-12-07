//! A one-line text box that pops up where it is needed: over the island's
//! "ask Gemini" pill, or over the settings window for the API key.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::Font;
use crate::{gemini, settings_win, state};

#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    Gemini,
    ApiKey,
    Note,
    Todo,
    Calendar,
    Calc,
    Teams,
}

struct Box_ {
    win: HWND,
    edit: HWND,
    purpose: Purpose,
    _font: Font,
    brush: HBRUSH,
    bg: u32,
}

thread_local! {
    static BOX: RefCell<Option<Box_>> = const { RefCell::new(None) };
}

const EM_SETCUEBANNER: u32 = 0x1501;

pub fn is_open() -> bool {
    BOX.with(|b| b.borrow().is_some())
}

pub fn close() {
    if let Some(h) = BOX.with(|b| b.borrow().as_ref().map(|b| b.win)) {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

fn submit() {
    let Some((edit, purpose)) = BOX.with(|b| b.borrow().as_ref().map(|b| (b.edit, b.purpose))) else { return };
    let text = unsafe {
        let mut buf = vec![0u16; 8192];
        let n = GetWindowTextW(edit, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    };
    close();
    match purpose {
        Purpose::Gemini => gemini::ask(&text),
        Purpose::ApiKey => {
            if !text.trim().is_empty() {
                gemini::set_key(&text);
                settings_win::refresh();
            }
        }
        Purpose::Note => crate::extras::add_note(&text),
        Purpose::Todo => crate::todo::add(&text),
        Purpose::Calc => crate::tools::calc(state::overlay(), &text),
        Purpose::Teams => {
            crate::football::set_teams(&text);
            settings_win::refresh();
        }
        Purpose::Calendar => {
            if !text.trim().is_empty() {
                crate::extras::set_calendar_url(&text);
                settings_win::refresh();
            }
        }
    }
}

/// Called from the message loop: Enter sends, Esc cancels.
pub fn pre_translate(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let ours = BOX.with(|b| b.borrow().as_ref().is_some_and(|b| b.edit == msg.hwnd));
    if !ours {
        return false;
    }
    match msg.wParam.0 as u16 {
        k if k == VK_RETURN.0 => {
            submit();
            true
        }
        k if k == VK_ESCAPE.0 => {
            close();
            true
        }
        _ => false,
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wp.0 as *mut c_void);
            let (brush, bg) = BOX.with(|b| b.borrow().as_ref().map(|b| (b.brush, b.bg))).unwrap_or_default();
            SetTextColor(hdc, COLORREF(0xFFFFFF));
            SetBkColor(hdc, COLORREF(bg));
            LRESULT(brush.0 as isize)
        }
        WM_ERASEBKGND => {
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            if let Some(brush) = BOX.with(|b| b.borrow().as_ref().map(|b| b.brush)) {
                FillRect(HDC(wp.0 as *mut c_void), &rc, brush);
            }
            LRESULT(1)
        }
        WM_ACTIVATE => {
            // clicking anywhere else closes it
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            BOX.with(|b| {
                if let Some(bx) = b.borrow_mut().take() {
                    let _ = DeleteObject(bx.brush.into());
                }
            });
            state::post(state::WM_APP_GEMINI);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Opens the box over `r` (screen pixels).
pub fn open(purpose: Purpose, r: RECT, dpi: u32, owner: Option<HWND>) {
    close();
    let s = |v: i32| v * dpi as i32 / 96;
    let (bg, hint, style) = match purpose {
        Purpose::Gemini => (0x1C1C1F, "Nova'ya yaz…  (Enter gönderir, Esc kapatır)", WINDOW_STYLE(0)),
        Purpose::ApiKey => (0x2B2B2B, "API anahtarını yapıştır ve Enter'a bas", WINDOW_STYLE(ES_PASSWORD as u32)),
        Purpose::Note => (0x1C1C1F, "Not yaz…  (Enter kaydeder, Esc kapatır)", WINDOW_STYLE(0)),
        Purpose::Todo => (0x1C1C1F, "Yapılacak yaz; sona tarih ekleyebilirsin: yarın 14:30 · cuma · 15.12  (Enter)", WINDOW_STYLE(0)),
        Purpose::Calc => (0x1C1C1F, "İşlemi yaz: 1250 x 1,18  ·  200 + %15  ·  sqrt 2  (Enter)", WINDOW_STYLE(0)),
        Purpose::Teams => (0x2B2B2B, "Takımları virgülle yaz: Galatasaray, Fenerbahçe, Real Madrid (Enter)", WINDOW_STYLE(0)),
        Purpose::Calendar => (0x2B2B2B, "Takvimin gizli iCal adresini yapıştır ve Enter'a bas", WINDOW_STYLE(ES_PASSWORD as u32)),
    };
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("TepeInput");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let Ok(win) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Tepe"),
            WS_POPUP,
            r.left,
            r.top,
            ww,
            wh,
            owner,
            None,
            Some(inst.into()),
            None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(win, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const c_void, 4);
        let border = COLORREF(0x00505050);
        let _ = DwmSetWindowAttribute(win, DWMWA_BORDER_COLOR, &border as *const _ as *const c_void, 4);

        let font = Font::new(s(13), 400, w!("Segoe UI"));
        let eh = s(20);
        let pad = s(14);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32) | style,
            pad,
            (wh - eh) / 2,
            ww - pad * 2,
            eh,
            Some(win),
            None,
            Some(inst.into()),
            None,
        ) else {
            let _ = DestroyWindow(win);
            return;
        };
        let _ = SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 .0 as usize)), Some(LPARAM(1)));
        let cue: Vec<u16> = crate::i18n::t(hint).encode_utf16().chain(Some(0)).collect();
        let _ = SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
        if purpose == Purpose::Teams {
            let cur: Vec<u16> = crate::football::teams().join(", ").encode_utf16().chain(Some(0)).collect();
            let _ = SetWindowTextW(edit, PCWSTR(cur.as_ptr()));
        }
        let brush = CreateSolidBrush(COLORREF(bg));
        BOX.with(|b| *b.borrow_mut() = Some(Box_ { win, edit, purpose, _font: font, brush, bg }));
        let _ = ShowWindow(win, SW_SHOW);
        let _ = SetForegroundWindow(win);
        let _ = SetFocus(Some(edit));
    }
}
