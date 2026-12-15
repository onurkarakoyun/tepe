//! SteelSeries wireless keyboards, mice and headsets.

#![allow(unused_imports)]
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{Battery, Kind};
use crate::hid;

/// Every SteelSeries device found, once each.
pub fn read() -> Vec<Battery> {
    // one enumeration first: a PC without SteelSeries gear stops here
    let all = hid::device_paths("vid_1038&");
    if all.is_empty() {
        return Vec::new();
    }
    let mut list: Vec<Battery> = steelseries_apex_pro_mini().into_iter().collect();
    let started = Instant::now();
    for d in DEVICES {
        let tag = format!("vid_1038&pid_{:04x}", d.pid);
        let paths: Vec<&String> = all.iter().filter(|p| p.to_lowercase().contains(&tag)).collect();
        if paths.is_empty() {
            continue;
        }
        // a slow device must not hold up the rest of the poll for long
        let b = if started.elapsed() < Duration::from_millis(1500) { query(d, &paths) } else { None };
        let b = b.unwrap_or(Battery { kind: d.kind, name: d.name.into(), level: None, charging: false });
        // receiver and cable of one device share a name: keep one, with a level if any
        match list.iter_mut().find(|o| o.name == b.name) {
            Some(o) if o.level.is_none() && b.level.is_some() => *o = b,
            Some(_) => {}
            None => list.push(b),
        }
    }
    list
}

// ---- Table: SteelSeries devices with a documented battery query --------------
// Headsets: HeadsetControl, https://github.com/Sapd/HeadsetControl
//   lib/devices/steelseries_*.hpp (+ protocols/steelseries_protocol.hpp).
// Mice: rivalcfg, https://github.com/flozz/rivalcfg, rivalcfg/devices/*.py
//   ("battery_level" entries; rivalcfg/mouse.py Mouse.battery()).
// Only those GET/status requests are ever sent, and only to the vendor-defined
// collection (usage page >= 0xFF00) of a device listed here. Indices below are
// as hidapi on Windows gives them: a leading report id 0 is stripped.

#[derive(Clone, Copy)]
enum Proto {
    /// Arctis 1/7X/7P: 06 12 -> [2] = 1 offline, [3] = %
    Arctis1,
    /// Arctis 7/Pro 2019/GameDAC: 06 18 -> [2] = %
    Arctis7,
    /// Arctis 9: 00 20 -> [3] = 0x64..0x9A, [4] = 1 charging
    Arctis9,
    /// Arctis Pro Wireless: 41 AA -> [0] = 2 offline; 40 AA -> [0] = 0..4
    ArctisProWireless,
    /// Arctis 7+: 00 B0 -> [1] = 1 offline, [2] = 0..4, [3] = 1 charging
    Arctis7Plus,
    /// Nova 7 family: 00 B0 -> [3] = 0 offline, 1/2 charging; [2] = 0..4 or %
    Nova7 { discrete: bool },
    /// Nova 3P/3X Wireless, Nova 5/5X: 00 B0 -> [1] = 2 offline, [3] = %, [4] = 1 charging
    Nova5,
    /// GameBuds: 00 B0 -> [3]/[4] = 3 bud out of case, [5]/[6] = %
    GameBuds,
    /// Nova Pro Omni hub: 01 B0 -> reply 01 B0, [6] = %, [15] = 1 offline, 2 charging
    NovaProOmni,
    /// Nova Pro Wireless base: 06 B0 -> [6] = 0..8, [15] = 1 offline, 2 charging
    NovaProWireless,
    /// Aerox/Prime Wireless mice: 00 CMD -> [1] = charging bit 7 | (% / 5 + 1)
    MouseCode(u8),
    /// Rival 3 Wireless / Rival 650: 00 AA 01 -> [0] = %, [2] = charging
    MouseRaw,
}

struct Dev {
    pid: u16,
    name: &'static str,
    kind: Kind,
    /// USB interface number (`mi_xx` in the path)
    mi: u8,
    /// exact vendor collection, when the source names it
    page: Option<(u16, u16)>,
    proto: Proto,
}

const fn hs(pid: u16, name: &'static str, mi: u8, page: Option<(u16, u16)>, proto: Proto) -> Dev {
    Dev { pid, name, kind: Kind::Headset, mi, page, proto }
}

const fn ms(pid: u16, name: &'static str, mi: u8, proto: Proto) -> Dev {
    Dev { pid, name, kind: Kind::Mouse, mi, page: None, proto }
}

const ARCTIS_OLD: Option<(u16, u16)> = Some((0xFF43, 0x0202));
const NOVA: Option<(u16, u16)> = Some((0xFFC0, 0x0001));
const N7D: Proto = Proto::Nova7 { discrete: true };
const N7P: Proto = Proto::Nova7 { discrete: false };
/// rivalcfg: wireless mode sets bit 6 of the command (0x92 -> 0xD2)
const AEROX_WL: Proto = Proto::MouseCode(0xD2);
const AEROX_WIRED: Proto = Proto::MouseCode(0x92);

const DEVICES: &[Dev] = &[
    // HeadsetControl steelseries_arctis_1.hpp
    hs(0x12b3, "SteelSeries Arctis 1 Wireless", 3, ARCTIS_OLD, Proto::Arctis1),
    hs(0x12b6, "SteelSeries Arctis 1 Wireless Xbox", 3, ARCTIS_OLD, Proto::Arctis1),
    hs(0x12d7, "SteelSeries Arctis 7X", 3, ARCTIS_OLD, Proto::Arctis1),
    hs(0x12d5, "SteelSeries Arctis 7P", 3, ARCTIS_OLD, Proto::Arctis1),
    // steelseries_arctis_7.hpp
    hs(0x1260, "SteelSeries Arctis 7", 5, ARCTIS_OLD, Proto::Arctis7),
    hs(0x12ad, "SteelSeries Arctis 7", 5, ARCTIS_OLD, Proto::Arctis7),
    hs(0x1252, "SteelSeries Arctis Pro", 5, ARCTIS_OLD, Proto::Arctis7),
    hs(0x1280, "SteelSeries Arctis Pro GameDAC", 5, ARCTIS_OLD, Proto::Arctis7),
    // steelseries_arctis_9.hpp (interface 0, collection not named)
    hs(0x12c2, "SteelSeries Arctis 9", 0, None, Proto::Arctis9),
    hs(0x12c4, "SteelSeries Arctis 9", 0, None, Proto::Arctis9),
    // steelseries_arctis_pro_wireless.hpp (interface 0, collection not named)
    hs(0x1290, "SteelSeries Arctis Pro Wireless", 0, None, Proto::ArctisProWireless),
    // steelseries_arctis_7_plus.hpp
    hs(0x220e, "SteelSeries Arctis 7+", 3, NOVA, Proto::Arctis7Plus),
    hs(0x2212, "SteelSeries Arctis 7P+", 3, NOVA, Proto::Arctis7Plus),
    hs(0x2216, "SteelSeries Arctis 7X+", 3, NOVA, Proto::Arctis7Plus),
    hs(0x2236, "SteelSeries Arctis 7+ Destiny", 3, NOVA, Proto::Arctis7Plus),
    // steelseries_arctis_nova_7.hpp / steelseries_arctis_nova_7p.hpp
    hs(0x2202, "SteelSeries Arctis Nova 7", 3, NOVA, N7D),
    hs(0x22a1, "SteelSeries Arctis Nova 7", 3, NOVA, N7P),
    hs(0x227e, "SteelSeries Arctis Nova 7 Gen 2", 3, NOVA, N7P),
    hs(0x2206, "SteelSeries Arctis Nova 7X", 3, NOVA, N7D),
    hs(0x2258, "SteelSeries Arctis Nova 7X", 3, NOVA, N7P),
    hs(0x229e, "SteelSeries Arctis Nova 7X", 3, NOVA, N7P),
    hs(0x22ad, "SteelSeries Arctis Nova 7X", 3, NOVA, N7P),
    hs(0x22a4, "SteelSeries Arctis Nova 7X", 3, NOVA, N7D),
    hs(0x22a5, "SteelSeries Arctis Nova 7X", 3, NOVA, N7P),
    hs(0x223a, "SteelSeries Arctis Nova 7 Diablo IV", 3, NOVA, N7D),
    hs(0x22a9, "SteelSeries Arctis Nova 7 Diablo IV", 3, NOVA, N7P),
    hs(0x227a, "SteelSeries Arctis Nova 7 WoW", 3, NOVA, N7D),
    hs(0x220a, "SteelSeries Arctis Nova 7P", 3, NOVA, N7D),
    hs(0x22a7, "SteelSeries Arctis Nova 7P", 3, NOVA, N7P),
    hs(0x2298, "SteelSeries Arctis Nova 7P", 3, NOVA, N7P),
    // steelseries_arctis_nova_3p_wireless.hpp, steelseries_arctis_nova_5.hpp
    hs(0x2269, "SteelSeries Arctis Nova 3P Wireless", 3, NOVA, Proto::Nova5),
    hs(0x226d, "SteelSeries Arctis Nova 3X Wireless", 3, NOVA, Proto::Nova5),
    hs(0x2232, "SteelSeries Arctis Nova 5", 3, NOVA, Proto::Nova5),
    hs(0x2253, "SteelSeries Arctis Nova 5X", 3, NOVA, Proto::Nova5),
    // steelseries_arctis_gamebuds.hpp
    hs(0x230a, "SteelSeries Arctis GameBuds", 3, NOVA, Proto::GameBuds),
    // steelseries_arctis_nova_pro_omni.hpp
    hs(0x2290, "SteelSeries Arctis Nova Pro Omni", 3, NOVA, Proto::NovaProOmni),
    // steelseries_arctis_nova_pro_wireless.hpp (interface 4, collection not named)
    hs(0x12e0, "SteelSeries Arctis Nova Pro Wireless", 4, None, Proto::NovaProWireless),
    hs(0x12e5, "SteelSeries Arctis Nova Pro Wireless X", 4, None, Proto::NovaProWireless),
    // rivalcfg aerox3_wireless_{wireless,wired}.py
    ms(0x1838, "SteelSeries Aerox 3 Wireless", 3, AEROX_WL),
    ms(0x183a, "SteelSeries Aerox 3 Wireless", 3, AEROX_WIRED),
    ms(0x1878, "SteelSeries Aerox 3 Wireless CS2", 3, AEROX_WL),
    ms(0x187a, "SteelSeries Aerox 3 Wireless CS2", 3, AEROX_WIRED),
    // aerox5_wireless_{wireless,wired}.py
    ms(0x1852, "SteelSeries Aerox 5 Wireless", 3, AEROX_WL),
    ms(0x1854, "SteelSeries Aerox 5 Wireless", 3, AEROX_WIRED),
    ms(0x185c, "SteelSeries Aerox 5 Wireless Destiny 2", 3, AEROX_WL),
    ms(0x185e, "SteelSeries Aerox 5 Wireless Destiny 2", 3, AEROX_WIRED),
    ms(0x1860, "SteelSeries Aerox 5 Wireless Diablo IV", 3, AEROX_WL),
    ms(0x1862, "SteelSeries Aerox 5 Wireless Diablo IV", 3, AEROX_WIRED),
    // aerox9_wireless_{wireless,wired}.py
    ms(0x1858, "SteelSeries Aerox 9 Wireless", 3, AEROX_WL),
    ms(0x185a, "SteelSeries Aerox 9 Wireless", 3, AEROX_WIRED),
    ms(0x1874, "SteelSeries Aerox 9 Wireless WoW", 3, AEROX_WL),
    ms(0x1876, "SteelSeries Aerox 9 Wireless WoW", 3, AEROX_WIRED),
    // prime_wireless_{wireless,wired}.py
    ms(0x1840, "SteelSeries Prime Wireless", 3, AEROX_WL),
    ms(0x1842, "SteelSeries Prime Wireless", 3, AEROX_WIRED),
    ms(0x1848, "SteelSeries Prime Mini Wireless", 3, AEROX_WL),
    ms(0x184a, "SteelSeries Prime Mini Wireless", 3, AEROX_WIRED),
    // rival3_wireless.py, rival3_wireless_gen2.py, rival650.py
    ms(0x1830, "SteelSeries Rival 3 Wireless", 3, Proto::MouseRaw),
    ms(0x1872, "SteelSeries Rival 3 Wireless Gen 2", 3, Proto::MouseRaw),
    ms(0x1726, "SteelSeries Rival 650 Wireless", 0, Proto::MouseRaw),
    ms(0x172b, "SteelSeries Rival 650 Wireless", 0, Proto::MouseRaw),
];

/// One reply's meaning; `None` = not the reply we asked for.
enum Reply {
    Level(u8, bool),
    Offline,
}

/// Asks `d` for its battery on the first vendor collection that answers.
/// `None` = present but nothing readable (off, asleep, busy).
fn query(d: &Dev, paths: &[&String]) -> Option<Battery> {
    let mi = format!("&mi_{:02x}", d.mi);
    let mut tried = 0;
    for path in paths {
        let lower = path.to_lowercase();
        // composite devices carry mi_xx; a single-interface one has none
        if lower.contains("&mi_") && !lower.contains(&mi) {
            continue;
        }
        let Some(probe) = hid::open(path, false, false) else { continue };
        let Some(c) = hid::caps(&probe) else { continue };
        drop(probe);
        let wanted = match d.page {
            Some((page, usage)) => c.usage_page == page && c.usage == usage,
            None => c.usage_page >= 0xFF00,
        };
        if !wanted || c.output_len < 2 || c.input_len < 2 {
            continue;
        }
        // at most two candidate collections, so a silent device costs little
        tried += 1;
        if tried > 2 {
            break;
        }
        let Some(dev) = hid::open(path, true, true) else { continue };
        if let Some(r) = exchange(&dev, &c, d.proto) {
            let (level, charging) = match r {
                Reply::Level(l, ch) => (Some(l.min(100)), ch),
                Reply::Offline => (None, false),
            };
            return Some(Battery { kind: d.kind, name: d.name.into(), level, charging });
        }
    }
    None
}

const WAIT: Duration = Duration::from_millis(400);

/// Sends `req` (report id first, padded to the output length, as hidapi does)
/// and returns the first input report `parse` accepts.
fn ask(dev: &hid::Dev, c: &hid::Caps, req: &[u8], parse: fn(&[u8]) -> Option<Reply>) -> Option<Reply> {
    let mut out = vec![0u8; c.output_len as usize];
    out.get_mut(..req.len())?.copy_from_slice(req);
    let buf = hid::write_read(dev, &out, c.input_len as usize, WAIT, |b| parse(strip(b)).is_some())?;
    parse(strip(&buf))
}

/// hidapi on Windows drops a leading report id 0 from what it reads.
fn strip(b: &[u8]) -> &[u8] {
    match b.split_first() {
        Some((0, rest)) => rest,
        _ => b,
    }
}

/// `v` scaled from `lo..=hi` to 0..=100 (HeadsetControl's `map`).
fn scale(v: u8, lo: u8, hi: u8) -> u8 {
    if hi <= lo {
        return 0;
    }
    let v = v.clamp(lo, hi);
    ((v - lo) as u32 * 100 / (hi - lo) as u32) as u8
}

fn at(b: &[u8], i: usize) -> Option<u8> {
    b.get(i).copied()
}

fn exchange(dev: &hid::Dev, c: &hid::Caps, proto: Proto) -> Option<Reply> {
    match proto {
        Proto::Arctis1 => ask(dev, c, &[0x06, 0x12], |b| {
            if at(b, 2)? == 0x01 {
                return Some(Reply::Offline);
            }
            at(b, 3).filter(|&v| v <= 100).map(|v| Reply::Level(v, false))
        }),
        Proto::Arctis7 => ask(dev, c, &[0x06, 0x18], |b| at(b, 2).filter(|&v| v <= 100).map(|v| Reply::Level(v, false))),
        Proto::Arctis9 => ask(dev, c, &[0x00, 0x20], |b| {
            let v = at(b, 3)?;
            let st = at(b, 4)?;
            Some(Reply::Level(scale(v, 0x64, 0x9A), st == 0x01))
        }),
        Proto::ArctisProWireless => {
            let st = ask(dev, c, &[0x41, 0xAA], |b| {
                Some(if at(b, 0)? == 0x02 { Reply::Offline } else { Reply::Level(0, false) })
            })?;
            if let Reply::Offline = st {
                return Some(Reply::Offline);
            }
            ask(dev, c, &[0x40, 0xAA], |b| at(b, 0).filter(|&v| v <= 4).map(|v| Reply::Level(scale(v, 0, 4), false)))
        }
        Proto::Arctis7Plus => ask(dev, c, &[0x00, 0xB0], |b| {
            if at(b, 0)? != 0xB0 {
                return None;
            }
            if at(b, 1)? == 0x01 {
                return Some(Reply::Offline);
            }
            Some(Reply::Level(scale(at(b, 2)?, 0, 4), at(b, 3)? == 0x01))
        }),
        Proto::Nova7 { discrete } => {
            let parse: fn(&[u8]) -> Option<Reply> = if discrete { nova7_discrete } else { nova7_percent };
            ask(dev, c, &[0x00, 0xB0], parse)
        }
        Proto::Nova5 => ask(dev, c, &[0x00, 0xB0], |b| {
            if at(b, 0)? != 0xB0 {
                return None;
            }
            if at(b, 1)? == 0x02 {
                return Some(Reply::Offline);
            }
            Some(Reply::Level(at(b, 3)?, at(b, 4)? == 0x01))
        }),
        Proto::GameBuds => ask(dev, c, &[0x00, 0xB0], |b| {
            if at(b, 0)? != 0xB0 {
                return None;
            }
            let left = (at(b, 3)? == 0x03).then_some(at(b, 5)?);
            let right = (at(b, 4)? == 0x03).then_some(at(b, 6)?);
            // a bud in the case reports 0%: only buds that are out count
            match (left, right) {
                (Some(l), Some(r)) => Some(Reply::Level(l.min(r), false)),
                (Some(v), None) | (None, Some(v)) => Some(Reply::Level(v, false)),
                (None, None) => Some(Reply::Offline),
            }
        }),
        Proto::NovaProOmni => ask(dev, c, &[0x01, 0xB0], |b| {
            if at(b, 0)? != 0x01 || at(b, 1)? != 0xB0 {
                return None;
            }
            match at(b, 15)? {
                0x01 => Some(Reply::Offline),
                st => at(b, 6).filter(|&v| v <= 100).map(|v| Reply::Level(v, st == 0x02)),
            }
        }),
        Proto::NovaProWireless => ask(dev, c, &[0x06, 0xB0], |b| match at(b, 15)? {
            0x01 => Some(Reply::Offline),
            st => Some(Reply::Level(scale(at(b, 6)?, 0, 8), st == 0x02)),
        }),
        Proto::MouseCode(cmd) => {
            let parse: fn(&[u8]) -> Option<Reply> = |b| {
                let v = at(b, 1)?;
                let code = v & 0x7F;
                (1..=21).contains(&code).then(|| Reply::Level((code - 1) * 5, v & 0x80 != 0))
            };
            ask(dev, c, &[0x00, cmd], parse)
        }
        Proto::MouseRaw => ask(dev, c, &[0x00, 0xAA, 0x01], |b| {
            let v = at(b, 0)?;
            (v <= 100).then(|| Reply::Level(v, at(b, 2).is_some_and(|x| x != 0)))
        }),
    }
}

fn nova7_status(b: &[u8], discrete: bool) -> Option<Reply> {
    if at(b, 0)? != 0xB0 {
        return None;
    }
    let st = at(b, 3)?;
    if st == 0x00 {
        return Some(Reply::Offline);
    }
    let raw = at(b, 2)?;
    let level = if discrete { scale(raw, 0, 4) } else { raw.min(100) };
    Some(Reply::Level(level, st == 0x01 || st == 0x02))
}

fn nova7_discrete(b: &[u8]) -> Option<Reply> {
    nova7_status(b, true)
}

fn nova7_percent(b: &[u8]) -> Option<Reply> {
    nova7_status(b, false)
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

