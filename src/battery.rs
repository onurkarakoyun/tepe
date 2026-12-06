//! Battery readers for 2.4 GHz dongle devices and Bluetooth devices, polled
//! on a background thread.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::{w, GUID};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::DEVPROPKEY;

use crate::hid;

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
        let mut list: Vec<Battery> = [razer_deathadder_v3_pro(), steelseries_apex_pro_mini(), hyperx_cloud_iii()]
            .into_iter()
            .flatten()
            .collect();
        list.extend(bluetooth());
        crate::state::set_batteries(list);
        match rx.recv_timeout(POLL) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    });
    tx
}

// ---- Razer DeathAdder V3 Pro, receiver 1532:00B7 ----------------------------
// 90-byte Razer report sent as feature report 0 on interface 0 (OpenRazer).

fn razer_deathadder_v3_pro() -> Option<Battery> {
    for path in hid::device_paths("vid_1532&pid_00b7&mi_00") {
        let Some(d) = hid::open(&path, false, false) else { continue };
        match hid::caps(&d) {
            Some(c) if c.feature_len == 91 => {}
            _ => continue,
        }
        let level = razer_cmd(&d, 0x80).map(|v| ((v as u32 * 100 + 127) / 255).min(100) as u8);
        let charging = level.is_some() && razer_cmd(&d, 0x84).is_some_and(|v| v != 0);
        return Some(Battery { kind: Kind::Mouse, name: "Razer DeathAdder V3 Pro".into(), level, charging });
    }
    None
}

fn razer_cmd(d: &hid::Dev, id: u8) -> Option<u8> {
    for _ in 0..3 {
        // byte 0 is the HID report id; the Razer report starts at byte 1
        let mut r = [0u8; 91];
        r[2] = 0x1F; // transaction id
        r[6] = 0x02; // data size
        r[7] = 0x07; // command class: power
        r[8] = id; // 0x80 battery level, 0x84 charging status
        r[89] = r[3..89].iter().fold(0, |a, b| a ^ b);
        if !hid::set_feature(d, &r) {
            sleep(Duration::from_millis(10));
            continue;
        }
        sleep(Duration::from_millis(35));
        let mut resp = [0u8; 91];
        if !hid::get_feature(d, &mut resp) {
            continue;
        }
        match resp[1] {
            0x02 if resp[7] == 0x07 && resp[8] == id => return Some(resp[10]),
            0x01 => sleep(Duration::from_millis(20)), // busy
            _ => return None,                         // 0x04: mouse asleep or off
        }
    }
    None
}

// ---- SteelSeries Apex Pro Mini Wireless, 1038:1624 (receiver) / 1626 (cable)
// Read-only: the vendor collection (page 0xFFC1) keeps a "current" input
// report 00 12 VV, VV = charging bit 7 | (percent / 5 + 1). Nothing is sent.

static LAST_KB: Mutex<Option<(u8, bool, Instant)>> = Mutex::new(None);

fn steelseries_apex_pro_mini() -> Option<Battery> {
    let mut paths = hid::device_paths("vid_1038&pid_1624");
    paths.extend(hid::device_paths("vid_1038&pid_1626"));
    if paths.is_empty() {
        return None;
    }
    let name = "SteelSeries Apex Pro Mini";
    for path in &paths {
        let Some(d) = hid::open(path, false, false) else { continue };
        let Some(c) = hid::caps(&d) else { continue };
        if c.usage_page != 0xFFC1 || c.usage != 1 || c.input_len < 3 {
            continue;
        }
        let mut buf = vec![0u8; c.input_len as usize];
        if hid::get_input_report(&d, &mut buf) && buf[1] == 0x12 {
            let code = buf[2] & 0x7F;
            if (1..=21).contains(&code) {
                let level = (code - 1) * 5;
                let charging = buf[2] & 0x80 != 0;
                *LAST_KB.lock().unwrap() = Some((level, charging, Instant::now()));
                return Some(Battery { kind: Kind::Keyboard, name: name.into(), level: Some(level), charging });
            }
        }
    }
    // the report holds other data after some events; keep the last good value
    let last = *LAST_KB.lock().unwrap();
    let recent = last.filter(|l| l.2.elapsed() < Duration::from_secs(3600));
    Some(Battery { kind: Kind::Keyboard, name: name.into(), level: recent.map(|l| l.0), charging: recent.is_some_and(|l| l.1) })
}

// ---- HyperX Cloud III Wireless, receiver 03F0:05B7 --------------------------
// Output report 0x66 0x89 on the vendor collection (page 0xFF13); the reply
// echoes those two bytes and carries the level in byte 4 (0 = headset off).

fn hyperx_cloud_iii() -> Option<Battery> {
    let name = "HyperX Cloud III Wireless";
    for path in hid::device_paths("vid_03f0&pid_05b7&mi_03") {
        let Some(probe) = hid::open(&path, false, false) else { continue };
        let Some(c) = hid::caps(&probe) else { continue };
        drop(probe);
        if c.usage_page != 0xFF13 || c.usage != 1 || c.output_len < 2 {
            continue;
        }
        let Some(d) = hid::open(&path, true, true) else {
            return Some(Battery { kind: Kind::Headset, name: name.into(), level: None, charging: false });
        };
        let mut out = vec![0u8; c.output_len as usize];
        out[0] = 0x66;
        out[1] = 0x89;
        let resp = hid::write_read(&d, &out, c.input_len as usize, Duration::from_millis(1000), |b| {
            b.len() > 4 && b[0] == 0x66 && b[1] == 0x89
        });
        let level = resp.map(|b| b[4]).filter(|&v| (1..=100).contains(&v));
        return Some(Battery { kind: Kind::Headset, name: name.into(), level, charging: false });
    }
    None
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