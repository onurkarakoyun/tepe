//! Game controllers: Xbox (XInput) and PlayStation DualShock 4 / DualSense (HID input report).
//! Nintendo Switch Pro is skipped: its battery needs a subcommand (output report 0x01/0x10) or
//! the device streaming full 0x30 reports, which only starts after a handshake command.

use windows::Win32::UI::Input::XboxController::*;

use super::{Battery, Kind};
use crate::hid;

/// Every device of this kind found, once each.
pub fn read() -> Vec<Battery> {
    let mut out = xbox();
    out.extend(sony());
    out
}

// ---- Xbox -------------------------------------------------------------------

/// XInput only reports 4 steps (empty/low/medium/full), so the percents are
/// rough. Wired pads and empty slots are skipped. Only the battery call is used
/// (no XInputGetState polling); an empty slot returns an error immediately.
/// The name equals what Windows calls the pad over Bluetooth, so battery.rs
/// keeps a single entry (ours, listed first) instead of two.
fn xbox() -> Vec<Battery> {
    let mut found: Vec<Battery> = Vec::new();
    for user in 0..4u32 {
        let mut info = XINPUT_BATTERY_INFORMATION::default();
        let rc = unsafe { XInputGetBatteryInformation(user, BATTERY_DEVTYPE_GAMEPAD, &mut info) };
        if rc != 0 {
            continue;
        }
        if info.BatteryType == BATTERY_TYPE_DISCONNECTED || info.BatteryType == BATTERY_TYPE_WIRED {
            continue;
        }
        let level = match info.BatteryLevel {
            BATTERY_LEVEL_EMPTY => 5,
            BATTERY_LEVEL_LOW => 25,
            BATTERY_LEVEL_MEDIUM => 60,
            BATTERY_LEVEL_FULL => 100,
            _ => continue,
        };
        found.push(Battery { kind: Kind::Gamepad, name: String::new(), level: Some(level), charging: false });
    }
    let n = found.len();
    for (i, b) in found.iter_mut().enumerate() {
        b.name = if n > 1 { format!("Xbox Wireless Controller {}", i + 1) } else { "Xbox Wireless Controller".to_string() };
    }
    found
}

// ---- Sony -------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Model {
    Ds4,
    DualSense,
}

/// (product id as 4 hex digits, model, name)
const SONY: [(&str, Model, &str); 5] = [
    ("05c4", Model::Ds4, "DualShock 4"),
    ("09cc", Model::Ds4, "DualShock 4"),
    ("0ba0", Model::Ds4, "DualShock 4"), // wireless adapter (reports like a DS4 when a pad is paired)
    ("0ce6", Model::DualSense, "DualSense"),
    ("0df2", Model::DualSense, "DualSense Edge"),
];

fn sony() -> Vec<Battery> {
    // one cheap enumeration; empty when no Sony HID device is attached
    let paths = hid::device_paths("054c");
    let mut out: Vec<Battery> = Vec::new();
    for path in paths {
        let low = path.to_lowercase();
        // USB paths: vid_054c&pid_0ce6; Bluetooth: vid&0002054c_pid&0ce6
        let Some(&(_, model, name)) =
            SONY.iter().find(|(pid, _, _)| low.contains(&format!("pid_{pid}")) || low.contains(&format!("pid&{pid}")))
        else {
            continue;
        };
        let bt = low.contains("vid&0002054c");
        let Some(b) = read_pad(&path, model, name, bt) else { continue };
        // the same pad can expose several HID interfaces; list it once per name
        if out.iter().any(|o| o.name == b.name) {
            let n = out.iter().filter(|o| o.name.starts_with(&b.name)).count() + 1;
            let mut b = b;
            b.name = format!("{} {n}", b.name);
            out.push(b);
        } else {
            out.push(b);
        }
    }
    out
}

fn read_pad(path: &str, model: Model, name: &str, bt: bool) -> Option<Battery> {
    let dev = hid::open(path, true, false).or_else(|| hid::open(path, false, false))?;
    let caps = hid::caps(&dev)?;
    // only the gamepad collection (Generic Desktop / Game Pad)
    if caps.usage_page != 0x01 || caps.usage != 0x05 {
        return None;
    }
    let (id, status_at): (u8, usize) = match (model, bt) {
        (Model::Ds4, false) => (0x01, 30),
        (Model::Ds4, true) => (0x11, 32),
        (Model::DualSense, false) => (0x01, 53),
        (Model::DualSense, true) => (0x31, 54),
    };
    // passive: asks the HID stack for the current input report, sends nothing to the device
    let len = (caps.input_len as usize).clamp(status_at + 1, 1024);
    let mut buf = vec![0u8; len];
    buf[0] = id;
    if !hid::get_input_report(&dev, &mut buf) {
        return None;
    }
    // Bluetooth pads start in a short report with no battery field (0x01) until a host
    // switches them to the extended mode; we do not (that needs a feature-report read).
    if buf[0] != id {
        return None;
    }
    let st = *buf.get(status_at)?;
    let (level, charging) = match model {
        Model::Ds4 => ds4_battery(st),
        Model::DualSense => dualsense_battery(st),
    }?;
    Some(Battery { kind: Kind::Gamepad, name: name.to_string(), level: Some(level), charging })
}

/// hid-sony.c (dualshock4_parse_report): low nibble = battery, bit 4 = USB cable.
/// On cable the scale is 0..10 (11 = full), on battery 0..8.
fn ds4_battery(st: u8) -> Option<(u8, bool)> {
    let data = (st & 0x0F) as u32;
    let cable = st & 0x10 != 0;
    if cable {
        if data >= 11 {
            Some((100, false))
        } else {
            Some(((data * 10).min(100) as u8, true))
        }
    } else {
        Some(((data.min(8) * 100 / 8) as u8, false))
    }
}

/// hid-playstation.c (dualsense_parse_report): low nibble = level in tenths,
/// high nibble = state: 0 discharging, 1 charging, 2 full, others errors.
fn dualsense_battery(st: u8) -> Option<(u8, bool)> {
    let data = (st & 0x0F) as u32;
    let pct = (data * 10 + 5).min(100) as u8;
    match st >> 4 {
        0 => Some((pct, false)),
        1 => Some((pct, true)),
        2 => Some((100, false)),
        _ => None,
    }
}
