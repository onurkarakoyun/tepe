//! Razer wireless mice and keyboards.
//!
//! Protocol, PIDs, transaction ids and interfaces follow OpenRazer
//! (github.com/openrazer/openrazer): driver/razermouse_driver.{c,h} and
//! driver/razerkbd_driver.{c,h}, functions razer_attr_read_charge_level /
//! razer_attr_read_charge_status (class 0x07, cmd 0x80 level 0..255, cmd 0x84
//! charging) and razer_get_report_params (keyboard USB interface 2 or 3).
//! OpenRazer has no battery query for Razer headsets or accessories.
//! Only those two GET commands are ever sent, and only to PIDs in `DEVICES`.

#![allow(unused_imports)]
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{Battery, Kind};
use crate::hid;

struct Dev {
    pid: u16,
    name: &'static str,
    kind: Kind,
    /// OpenRazer transaction id (0x1F, 0x3F, 0x9F or 0xFF)
    tid: u8,
    /// USB interface the report goes to (OpenRazer report_index)
    mi: u8,
    /// OpenRazer answers "0" without asking for these
    no_status: bool,
}

const fn m(pid: u16, name: &'static str, tid: u8) -> Dev {
    Dev { pid, name, kind: Kind::Mouse, tid, mi: 0, no_status: false }
}
const fn m_ns(pid: u16, name: &'static str, tid: u8) -> Dev {
    Dev { pid, name, kind: Kind::Mouse, tid, mi: 0, no_status: true }
}
const fn k(pid: u16, name: &'static str, tid: u8, mi: u8) -> Dev {
    Dev { pid, name, kind: Kind::Keyboard, tid, mi, no_status: false }
}

// Receiver/wireless and cable PIDs of one product share a name: shown once.
// Atheris (0x0062) is left out: OpenRazer waits 400 ms per command for it.
static DEVICES: &[Dev] = &[
    // --- mice, transaction id 0xFF
    m(0x001F, "Razer Naga Epic", 0xFF),
    m(0x0024, "Razer Mamba 2012", 0xFF),
    m(0x0025, "Razer Mamba 2012", 0xFF),
    m(0x0032, "Razer Ouroboros", 0xFF),
    m(0x003E, "Razer Naga Epic Chroma", 0xFF),
    m(0x003F, "Razer Naga Epic Chroma", 0xFF),
    m(0x0044, "Razer Mamba", 0xFF),
    m(0x0045, "Razer Mamba", 0xFF),
    m(0x007A, "Razer Viper Ultimate", 0xFF),
    m(0x007B, "Razer Viper Ultimate", 0xFF),
    m_ns(0x0083, "Razer Basilisk X HyperSpeed", 0xFF),
    // --- mice, transaction id 0x3F
    m(0x0059, "Razer Lancehead", 0x3F),
    m(0x005A, "Razer Lancehead", 0x3F),
    m(0x0072, "Razer Mamba Wireless", 0x3F),
    m(0x0073, "Razer Mamba Wireless", 0x3F),
    m(0x007C, "Razer DeathAdder V2 Pro", 0x3F),
    m(0x007D, "Razer DeathAdder V2 Pro", 0x3F),
    // --- mice, transaction id 0x1F
    m(0x006F, "Razer Lancehead Wireless", 0x1F),
    m(0x0070, "Razer Lancehead Wireless", 0x1F),
    m(0x0077, "Razer Pro Click", 0x1F),
    m(0x0080, "Razer Pro Click", 0x1F),
    m(0x0086, "Razer Basilisk Ultimate", 0x1F),
    m(0x0088, "Razer Basilisk Ultimate", 0x1F),
    m(0x008F, "Razer Naga Pro", 0x1F),
    m(0x0090, "Razer Naga Pro", 0x1F),
    m_ns(0x0094, "Razer Orochi V2", 0x1F),
    m(0x009A, "Razer Pro Click Mini", 0x1F),
    m_ns(0x009C, "Razer DeathAdder V2 X HyperSpeed", 0x1F),
    m(0x009E, "Razer Viper Mini SE", 0x1F),
    m(0x009F, "Razer Viper Mini SE", 0x1F),
    m(0x00A5, "Razer Viper V2 Pro", 0x1F),
    m(0x00A6, "Razer Viper V2 Pro", 0x1F),
    m(0x00A7, "Razer Naga V2 Pro", 0x1F),
    m(0x00A8, "Razer Naga V2 Pro", 0x1F),
    m(0x00AA, "Razer Basilisk V3 Pro", 0x1F),
    m(0x00AB, "Razer Basilisk V3 Pro", 0x1F),
    m(0x00AF, "Razer Cobra Pro", 0x1F),
    m(0x00B0, "Razer Cobra Pro", 0x1F),
    m(0x00B3, "Razer mouse (HyperPolling dongle)", 0x1F),
    m_ns(0x00B4, "Razer Naga V2 HyperSpeed", 0x1F),
    m(0x00B6, "Razer DeathAdder V3 Pro", 0x1F),
    m(0x00B7, "Razer DeathAdder V3 Pro", 0x1F),
    m_ns(0x00B8, "Razer Viper V3 HyperSpeed", 0x1F),
    m_ns(0x00B9, "Razer Basilisk V3 X HyperSpeed", 0x1F),
    m(0x00BE, "Razer DeathAdder V4 Pro", 0x1F),
    m(0x00BF, "Razer DeathAdder V4 Pro", 0x1F),
    m(0x00C0, "Razer Viper V3 Pro", 0x1F),
    m(0x00C1, "Razer Viper V3 Pro", 0x1F),
    m(0x00C2, "Razer DeathAdder V3 Pro", 0x1F),
    m(0x00C3, "Razer DeathAdder V3 Pro", 0x1F),
    m(0x00C4, "Razer DeathAdder V3 HyperSpeed", 0x1F),
    m(0x00C5, "Razer DeathAdder V3 HyperSpeed", 0x1F),
    m(0x00C7, "Razer Pro Click V2 Vertical", 0x1F),
    m(0x00C8, "Razer Pro Click V2 Vertical", 0x1F),
    m(0x00CB, "Razer Basilisk V3 35K", 0x1F),
    m(0x00CC, "Razer Basilisk V3 Pro 35K", 0x1F),
    m(0x00CD, "Razer Basilisk V3 Pro 35K", 0x1F),
    m(0x00D0, "Razer Pro Click V2", 0x1F),
    m(0x00D1, "Razer Pro Click V2", 0x1F),
    m_ns(0x00D3, "Razer Basilisk Mobile", 0x1F),
    m_ns(0x00D4, "Razer Basilisk Mobile", 0x1F),
    m(0x00D6, "Razer Basilisk V3 Pro 35K Phantom Green", 0x1F),
    m(0x00D7, "Razer Basilisk V3 Pro 35K Phantom Green", 0x1F),
    m(0x00DA, "Razer Cobra HyperSpeed", 0x1F),
    m(0x00DB, "Razer Cobra HyperSpeed", 0x1F),
    m(0x00DE, "Razer Viper V3 Pro SE", 0x1F),
    m(0x00DF, "Razer Viper V3 Pro SE", 0x1F),
    m_ns(0x00E0, "Razer Orochi V2", 0x1F),
    m(0x00E5, "Razer Viper V4 Pro", 0x1F),
    m(0x00E6, "Razer Viper V4 Pro", 0x1F),
    // --- keyboards (razerkbd_driver.c)
    k(0x025A, "Razer BlackWidow V3 Pro", 0x3F, 2),
    k(0x025C, "Razer BlackWidow V3 Pro", 0x9F, 2),
    k(0x0258, "Razer BlackWidow V3 Mini HyperSpeed", 0x1F, 3),
    k(0x0271, "Razer BlackWidow V3 Mini HyperSpeed", 0x9F, 3),
    k(0x02B9, "Razer BlackWidow V4 Mini HyperSpeed", 0x1F, 3),
    k(0x02BA, "Razer BlackWidow V4 Mini HyperSpeed", 0x9F, 3),
    k(0x0292, "Razer DeathStalker V2 Pro", 0x1F, 3),
    k(0x0290, "Razer DeathStalker V2 Pro", 0x9F, 2),
    k(0x0298, "Razer DeathStalker V2 Pro TKL", 0x1F, 3),
    k(0x0296, "Razer DeathStalker V2 Pro TKL", 0x9F, 2),
    k(0x02D7, "Razer BlackWidow V4 TKL HyperSpeed", 0x1F, 3),
    k(0x02D5, "Razer BlackWidow V4 TKL HyperSpeed", 0x9F, 2),
    k(0x02D4, "Razer BlackWidow V4 Low Profile TKL HyperSpeed", 0x1F, 3),
    k(0x02D2, "Razer BlackWidow V4 Low Profile TKL HyperSpeed", 0x9F, 2),
    k(0x02CD, "Razer Joro", 0x1F, 3),
];

/// Every Razer device found, once each.
pub fn read() -> Vec<Battery> {
    // one enumeration; a PC without Razer gear stops here
    let paths = hid::device_paths("vid_1532&pid_");
    if paths.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Battery> = Vec::new();
    let mut done: Vec<u16> = Vec::new();
    for p in &paths {
        let Some(pid) = pid_of(p) else { continue };
        if done.contains(&pid) {
            continue;
        }
        let Some(dev) = DEVICES.iter().find(|d| d.pid == pid) else { continue };
        done.push(pid);
        // a sibling PID of the same product already gave a level
        if out.iter().any(|b| b.name == dev.name && b.level.is_some()) {
            continue;
        }
        let Some(b) = read_dev(dev, &paths) else { continue };
        match out.iter_mut().find(|x| x.name == b.name) {
            Some(x) => {
                if x.level.is_none() && b.level.is_some() {
                    *x = b;
                }
            }
            None => out.push(b),
        }
    }
    out
}

/// Product id from an interface path such as `\\?\hid#vid_1532&pid_00b7&mi_00#...`.
fn pid_of(path: &str) -> Option<u16> {
    let low = path.to_lowercase();
    let i = low.find("vid_1532&pid_")? + "vid_1532&pid_".len();
    let hex = low.get(i..i + 4)?;
    u16::from_str_radix(hex, 16).ok()
}

/// Interface number of a path (`&mi_02`), None for a non-composite device.
fn mi_of(path: &str) -> Option<u8> {
    let low = path.to_lowercase();
    let i = low.find("&mi_")? + 4;
    u8::from_str_radix(low.get(i..i + 2)?, 16).ok()
}

enum Reply {
    Value(u8),
    /// the device answered but has no value (asleep, off, unsupported)
    NoValue,
    /// feature reports failed on this collection
    NoIo,
}

fn read_dev(dev: &Dev, paths: &[String]) -> Option<Battery> {
    let start = Instant::now();
    // the documented interface first, then other interfaces of the same PID
    let mut cands: Vec<&String> = paths.iter().filter(|p| pid_of(p) == Some(dev.pid)).collect();
    cands.sort_by_key(|p| if mi_of(p).unwrap_or(0) == dev.mi { 0 } else { 1 });
    let mut seen = false;
    for path in cands {
        if start.elapsed() > Duration::from_millis(500) {
            break;
        }
        let Some(d) = hid::open(path, false, false) else { continue };
        match hid::caps(&d) {
            Some(c) if c.feature_len == 91 => {}
            _ => continue,
        }
        seen = true;
        let level = match razer_cmd(&d, dev.tid, 0x80) {
            Reply::Value(v) => Some(((v as u32 * 100 + 127) / 255).min(100) as u8),
            Reply::NoValue => None,
            Reply::NoIo => continue,
        };
        let charging = level.is_some()
            && !dev.no_status
            && matches!(razer_cmd(&d, dev.tid, 0x84), Reply::Value(v) if v != 0);
        return Some(Battery { kind: dev.kind, name: dev.name.into(), level, charging });
    }
    // present but never answered: show it as asleep
    seen.then(|| Battery { kind: dev.kind, name: dev.name.into(), level: None, charging: false })
}

/// One power-class GET (0x80 battery level, 0x84 charging status) as the
/// 90-byte Razer report in feature report 0. At most ~250 ms.
fn razer_cmd(d: &hid::Dev, tid: u8, id: u8) -> Reply {
    let start = Instant::now();
    let mut io = false;
    for _ in 0..3 {
        if start.elapsed() > Duration::from_millis(200) {
            break;
        }
        // byte 0 is the HID report id; the Razer report starts at byte 1
        let mut r = [0u8; 91];
        r[2] = tid; // transaction id
        r[6] = 0x02; // data size
        r[7] = 0x07; // command class: power
        r[8] = id;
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
        io = true;
        match resp[1] {
            0x02 if resp[7] == 0x07 && resp[8] == id => return Reply::Value(resp[10]),
            0x01 => sleep(Duration::from_millis(20)), // busy
            _ => return Reply::NoValue,               // 0x04: asleep or off, 0x05: unsupported
        }
    }
    if io { Reply::NoValue } else { Reply::NoIo }
}
