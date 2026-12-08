//! Modlar: İş, Ders, Uyku and Oyun profiles. Each has a focus length (none for
//! Uyku and Oyun) and three switches: silence notifications, let only Claude
//! reach you, and keep the music playing. Starting one applies them; it ends
//! with its timer, or with Bitir, and everything goes back as it was.

use std::sync::Mutex;

use windows::core::{w, PCWSTR};

use crate::state::{self, reg_dword, set_reg_dword, KEY};

pub const NAMES: [&str; 4] = ["İş", "Ders", "Uyku", "Oyun"];
pub const MINUTES: [u64; 4] = [50, 25, 0, 0];
pub const GLYPHS: [&str; 4] = ["\u{E821}", "\u{E7BE}", "\u{E708}", "\u{E7FC}"];
/// the switches, one bit each
pub const BLOCK: u32 = 1;
pub const ONLY_CLAUDE: u32 = 2;
pub const MUSIC: u32 = 4;
pub const SWITCHES: [(u32, &str, &str); 3] = [
    (BLOCK, "\u{E7BA}", "Dikkat dağıtanları engelle"),
    (ONLY_CLAUDE, "\u{2733}", "Bana yalnız Claude ulaşsın"),
    (MUSIC, "\u{E8D6}", "Müziğim çalmaya devam etsin"),
];
const DEFAULT_FLAGS: [u32; 4] = [BLOCK | MUSIC, BLOCK | MUSIC, BLOCK | ONLY_CLAUDE, ONLY_CLAUDE | MUSIC];

/// Windows' own switch for notification banners.
const TOASTS_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings");
const TOASTS: PCWSTR = w!("NOC_GLOBAL_SETTING_TOASTS_ENABLED");

struct Active {
    profile: usize,
    flags: u32,
    /// the banners setting before we turned it off
    toasts_before: Option<u32>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

pub fn flags(i: usize) -> u32 {
    let all = reg_dword(KEY, w!("ModeFlags")).unwrap_or_else(|| DEFAULT_FLAGS.iter().enumerate().fold(0, |a, (k, f)| a | f << (3 * k)));
    (all >> (3 * i.min(3))) & 7
}

pub fn toggle(i: usize, bit: u32) {
    let mut all = (0..4).fold(0, |a, k| a | flags(k) << (3 * k));
    all ^= bit << (3 * i.min(3));
    set_reg_dword(KEY, w!("ModeFlags"), all);
    // a running mode follows its switches at once
    let running = active() == Some(i);
    if running {
        end();
        start(i);
    }
}

pub fn selected() -> usize {
    reg_dword(KEY, w!("ModeSel")).unwrap_or(1).min(3) as usize
}

pub fn select(i: usize) {
    set_reg_dword(KEY, w!("ModeSel"), i.min(3) as u32);
}

/// The running profile, if any.
pub fn active() -> Option<usize> {
    ACTIVE.lock().unwrap().as_ref().map(|a| a.profile)
}

/// Starts profile i: its switches now, and its timer (the caller ticks it).
pub fn start(i: usize) {
    end();
    let f = flags(i);
    let mut before = None;
    if f & BLOCK != 0 {
        before = Some(reg_dword(TOASTS_KEY, TOASTS).unwrap_or(1));
        set_reg_dword(TOASTS_KEY, TOASTS, 0);
    }
    if f & MUSIC == 0 {
        let playing = state::STATE.lock().unwrap().media.as_ref().is_some_and(|m| m.playing);
        if playing {
            state::media_cmd(crate::media::Cmd::Toggle);
        }
    }
    if MINUTES[i] > 0 {
        crate::extras::timer_start(MINUTES[i]);
    }
    *ACTIVE.lock().unwrap() = Some(Active { profile: i, flags: f, toasts_before: before });
}

/// Ends the running profile and puts things back.
pub fn end() {
    let Some(a) = ACTIVE.lock().unwrap().take() else { return };
    if let Some(v) = a.toasts_before {
        set_reg_dword(TOASTS_KEY, TOASTS, v);
    }
    if MINUTES[a.profile] > 0 {
        crate::extras::timer_reset();
    }
}

/// True while a profile lets only Claude through: Tepe's other banners stay quiet.
pub fn quiet() -> bool {
    ACTIVE.lock().unwrap().as_ref().is_some_and(|a| a.flags & ONLY_CLAUDE != 0)
}
