//! Battery readers for 2.4 GHz dongle devices and Bluetooth devices, polled
//! on a background thread.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use windows::core::{w, GUID};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::DEVPROPKEY;


#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headset,
    Gamepad,
    Other,
}

#[derive(Clone, PartialEq)]
pub struct Battery {
    pub kind: Kind,
    pub name: String,
    /// None: the receiver is plugged in but the device is off or asleep.
    pub level: Option<u8>,
    pub charging: bool,
}

const POLL: Duration = Duration::from_secs(60);

// one file per brand; each has `pub fn read() -> Vec<Battery>`
#[path = "bat/gamepad.rs"]
mod gamepad;
#[path = "bat/hyperx.rs"]
mod hyperx;
#[path = "bat/logitech.rs"]
mod logitech;
#[path = "bat/others.rs"]
mod others;
#[path = "bat/razer.rs"]
mod razer;
#[path = "bat/steelseries.rs"]
mod steelseries;

/// Every device found right now, every brand and Bluetooth.
pub fn read_all() -> Vec<Battery> {
    let mut list: Vec<Battery> = Vec::new();
    for read in [razer::read, logitech::read, steelseries::read, hyperx::read, others::read] {
        add(&mut list, read());
    }
    // before XInput: Windows' Bluetooth reading of an Xbox pad is a percent,
    // XInput's only four steps
    add(&mut list, bluetooth());
    add(&mut list, gamepad::read());
    list
}

/// `tepe.exe pil`: prints what was found, to see why a device is missing.
pub fn print_all() {
    let list = read_all();
    if list.is_empty() {
        println!("Pili okunabilen cihaz bulunamadı.");
    }
    for b in list {
        let kind = match b.kind {
            Kind::Mouse => "fare",
            Kind::Keyboard => "klavye",
            Kind::Headset => "kulaklık",
            Kind::Gamepad => "kumanda",
            Kind::Other => "diğer",
        };
        let level = b.level.map_or("kapalı / uykuda".to_string(), |l| format!("%{l}"));
        println!("{} ({kind}): {level}{}", b.name, if b.charging { ", şarjda" } else { "" });
    }
}

/// Adds what a reader found, skipping a device already listed under the same
/// name (one headset seen through its receiver and over Bluetooth); a reading
/// with a level wins over one without.
fn add(list: &mut Vec<Battery>, found: Vec<Battery>) {
    for b in found {
        match list.iter_mut().find(|o| o.name.eq_ignore_ascii_case(&b.name)) {
            Some(o) if o.level.is_none() && b.level.is_some() => *o = b,
            Some(_) => {}
            None => list.push(b),
        }
    }
}

/// Starts the polling thread. Sending `()` forces an immediate refresh.
pub fn spawn() -> Sender<()> {
    let (tx, rx) = channel::<()>();
    std::thread::spawn(move || loop {
        // games: leave the USB devices alone until they are done
        while crate::state::paused() {
            match rx.recv_timeout(std::time::Duration::from_secs(5)) {
                Err(RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
        }
        crate::state::set_batteries(read_all());
        match rx.recv_timeout(POLL) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    });
    tx
}

// ---- Bluetooth --------------------------------------------------------------
// Windows reads the battery of Bluetooth devices itself (GATT battery service,
// hands-free profile) and keeps it as a device property, the same value the
// Settings app shows. Covers Xbox controllers, earbuds, BLE mice and so on.

const BT_BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 };
const IS_CONNECTED: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x83DA6326_97A6_4088_9453_A1923F573B29), pid: 15 };
const FRIENDLY_NAME: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0), pid: 14 };

fn prop(set: HDEVINFO, d: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    unsafe {
        let mut ty = DEVPROPTYPE::default();
        let mut buf = vec![0u8; 512];
        let mut need = 0u32;
        SetupDiGetDevicePropertyW(set, d, key, &mut ty, Some(&mut buf), Some(&mut need), 0).ok()?;
        buf.truncate(need as usize);
        Some(buf)
    }
}

fn kind_of(name: &str) -> Kind {
    let n = name.to_lowercase();
    if ["xbox", "controller", "gamepad", "dualsense", "dualshock", "joy-con"].iter().any(|k| n.contains(k)) {
        Kind::Gamepad
    } else if n.contains("mouse") || n.contains("mx ") {
        Kind::Mouse
    } else if n.contains("keyboard") || n.contains("keys") {
        Kind::Keyboard
    } else if ["bud", "head", "ear", "pods", "hands-free", "audio", "speaker", "wh-", "wf-"].iter().any(|k| n.contains(k)) {
        Kind::Headset
    } else {
        Kind::Other
    }
}

/// "Redmi Buds 5 Pro Hands-Free AG" → "Redmi Buds 5 Pro"
fn clean_name(n: &str) -> String {
    let mut s = n.trim().to_string();
    for suffix in [" Hands-Free AG", " Hands-Free", " Stereo", " Avrcp Transport", " LE"] {
        if let Some(t) = s.strip_suffix(suffix) {
            s = t.to_string();
        }
    }
    s
}

fn bluetooth() -> Vec<Battery> {
    let mut out: Vec<Battery> = Vec::new();
    for en in [w!("BTHLE"), w!("BTHENUM")] {
        unsafe {
            let Ok(set) = SetupDiGetClassDevsW(None, en, None, DIGCF_ALLCLASSES | DIGCF_PRESENT) else { continue };
            let mut i = 0;
            loop {
                let mut d = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
                if SetupDiEnumDeviceInfo(set, i, &mut d).is_err() {
                    break;
                }
                i += 1;
                let Some(b) = prop(set, &d, &BT_BATTERY) else { continue };
                // paired but away: no battery to show
                if !prop(set, &d, &IS_CONNECTED).is_some_and(|v| v.first().is_some_and(|&x| x != 0)) {
                    continue;
                }
                let Some(nm) = prop(set, &d, &FRIENDLY_NAME) else { continue };
                let wide: Vec<u16> = nm.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                let name = clean_name(&String::from_utf16_lossy(&wide));
                if name.is_empty() || out.iter().any(|o| o.name == name) {
                    continue;
                }
                let level = b.first().copied().filter(|&l| l <= 100);
                out.push(Battery { kind: kind_of(&name), name, level, charging: false });
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
        }
    }
    out
}