//! Other brands: Corsair wireless headsets (read-only battery queries).
//!
//! Sources (HeadsetControl, github.com/Sapd/HeadsetControl, lib/devices/):
//!  - corsair_void_rich.hpp   (Void / Void Pro / Void Elite / Void RGB family)
//!  - corsair_void_v2w.hpp    (Void Wireless V2, Virtuoso Max, HS80 Max)
//!  - corsair_virtuoso_xt.hpp (Virtuoso XT / SE)
//! Not covered, no documented battery read: Roccat Elo 7.1 Air (only lights /
//! inactive time in HeadsetControl). Only battery GETs are sent; the software
//! mode switch of Corsair devices is never touched.

#![allow(unused_imports)]
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{Battery, Kind};
use crate::hid;

const VID: &str = "vid_1b1c";

/// Every device of this kind found, once each.
pub fn read() -> Vec<Battery> {
    let paths = hid::device_paths(VID);
    if paths.is_empty() {
        return Vec::new();
    }
    let lower: Vec<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    let mut out = Vec::new();
    let mut done: Vec<&str> = Vec::new();
    // Each physical device is handled at most once (by its pid).
    for (path, low) in paths.iter().zip(lower.iter()) {
        let Some(pid) = pid_of(low) else { continue };
        if done.contains(&pid) {
            continue;
        }
        let r = if VOID_RICH.contains(&pid) {
            if !low.contains("&mi_03") {
                continue;
            }
            void_rich(path)
        } else if let Some(&(_, name)) = V2W.iter().find(|(p, _)| *p == pid) {
            if !low.contains("&mi_04") {
                continue;
            }
            bragi_headset(path, name, Layout::Pre0, 0x09, None)
        } else if let Some(&(_, name, first)) = XT.iter().find(|(p, _, _)| *p == pid) {
            if !low.contains("&mi_03") {
                continue;
            }
            bragi_headset(path, name, Layout::Raw, first, Some(first))
        } else {
            continue;
        };
        if let Some(b) = r {
            done.push(pid);
            out.push(b);
        }
    }
    out
}

fn pid_of(low: &str) -> Option<&str> {
    let i = low.find("pid_")?;
    low.get(i + 4..i + 8)
}

// ---- Void Rich family: interface 3, page 0xFFC5 ------------------------------
// Output 0xC9 0x64; reply byte 2 = level (bit 7 = mic up), byte 4 = status:
// 0 off, 1/2 available, 4/5 charging.
const VOID_RICH: &[&str] = &[
    "0a14", "0a16", "0a17", "0a1a", "0a1d", "1b23", "1b27", "1b29", "1b2a", "0a55", "0a51", "0a52", "0a38",
    "0a4f", "0a2b", "0a75", "0a56",
];

fn void_rich(path: &str) -> Option<Battery> {
    let name = "Corsair Void Wireless Headset";
    let probe = hid::open(path, false, false)?;
    let c = hid::caps(&probe)?;
    drop(probe);
    if c.usage_page != 0xFFC5 || c.output_len < 2 {
        return None;
    }
    let d = hid::open(path, true, true)?;
    let mut out = vec![0u8; c.output_len as usize];
    out[0] = 0xC9;
    out[1] = 0x64;
    let resp = hid::write_read(&d, &out, (c.input_len as usize).max(5), Duration::from_millis(400), |b| {
        b.len() > 4 && matches!(b[4], 0 | 1 | 2 | 4 | 5) && (b[2] & 0x7F) <= 100
    })?;
    let status = *resp.get(4)?;
    let level = (*resp.get(2)? & 0x7F) as u8;
    if status == 0 {
        return Some(Battery { kind: Kind::Headset, name: name.into(), level: None, charging: false });
    }
    Some(Battery {
        kind: Kind::Headset,
        name: name.into(),
        level: Some(level),
        charging: status == 4 || status == 5,
    })
}

// ---- Bragi headsets (Void Wireless V2 / Virtuoso Max / HS80 Max, Virtuoso XT) --
// GET property 0x0f = level in tenths of a percent (LE, reply bytes 4..8),
// property 0x10 = charge state (1 = charging). No software mode needed.

/// Void Wireless V2 / Virtuoso Max / HS80 Max receivers, interface 4.
const V2W: &[(&str, &str)] = &[
    ("2a08", "Corsair Void Wireless V2"),
    ("2a02", "Corsair Virtuoso Max Wireless"),
    ("0a97", "Corsair HS80 Max Wireless"),
];

/// Virtuoso XT / SE, interface 3, page 0xFF42: (pid, name, first target).
const XT: &[(&str, &str, u8)] = &[
    ("0a64", "Corsair Virtuoso XT Wireless", 0x09),
    ("0a62", "Corsair Virtuoso XT", 0x08),
    ("0a3e", "Corsair Virtuoso SE Wireless", 0x09),
    ("0a3d", "Corsair Virtuoso SE", 0x08),
];

#[derive(Clone, Copy)]
enum Layout {
    /// [0x02, target, 0x02, prop] (Virtuoso XT)
    Raw,
    /// [0x00, 0x02, target, 0x02, prop] (Void Wireless V2 family)
    Pre0,
}

fn bragi_get(d: &hid::Dev, c: &hid::Caps, lay: Layout, target: u8, prop: u8, ms: u64) -> Option<u32> {
    let mut out = vec![0u8; (c.output_len as usize).max(8)];
    match lay {
        Layout::Raw => {
            out[0] = 0x02;
            out[1] = target;
            out[2] = 0x02;
            out[3] = prop;
        }
        Layout::Pre0 => {
            out[1] = 0x02;
            out[2] = target;
            out[3] = 0x02;
            out[4] = prop;
        }
    }
    let resp = hid::write_read(d, &out, (c.input_len as usize).max(12), Duration::from_millis(ms), |b| {
        parse_bragi(b).is_some()
    })?;
    parse_bragi(&resp)
}

/// Reply: [0x01, source, cmd, status, value LE x4]; Windows may prepend a 0x00 id.
fn parse_bragi(b: &[u8]) -> Option<u32> {
    let o = if *b.first()? == 0x01 {
        0
    } else if *b.first()? == 0x00 && *b.get(1)? == 0x01 {
        1
    } else {
        return None;
    };
    if *b.get(o + 2)? == 0x0E || *b.get(o + 3)? != 0 {
        return None;
    }
    Some(
        u32::from(*b.get(o + 4)?)
            | u32::from(*b.get(o + 5)?) << 8
            | u32::from(*b.get(o + 6)?) << 16
            | u32::from(*b.get(o + 7)?) << 24,
    )
}

/// `first`: for the XT a probe of this target, then the other one.
fn bragi_headset(path: &str, name: &str, lay: Layout, target: u8, xt: Option<u8>) -> Option<Battery> {
    let probe = hid::open(path, false, false)?;
    let c = hid::caps(&probe)?;
    drop(probe);
    let ok_page = match lay {
        Layout::Raw => c.usage_page == 0xFF42,
        Layout::Pre0 => true,
    };
    if !ok_page || c.output_len < 5 {
        return None;
    }
    let off = Battery { kind: Kind::Headset, name: name.into(), level: None, charging: false };
    let Some(d) = hid::open(path, true, true) else { return Some(off) };

    let mut tgt = target;
    let mut raw = None;
    if xt.is_some() {
        let other = if target == 0x09 { 0x08 } else { 0x09 };
        for t in [target, other] {
            if let Some(v) = bragi_get(&d, &c, lay, t, 0x0F, 300) {
                tgt = t;
                raw = Some(v);
                break;
            }
        }
    } else {
        // Wake handshake as in HeadsetControl (heartbeats only, no mode change).
        let _ = bragi_get(&d, &c, lay, 0x08, 0x13, 150);
        let _ = bragi_get(&d, &c, lay, 0x08, 0x12, 150);
        if bragi_get(&d, &c, lay, 0x09, 0x12, 150).is_some() {
            for _ in 0..3 {
                if let Some(v) = bragi_get(&d, &c, lay, tgt, 0x0F, 300) {
                    if (1..=1000).contains(&v) {
                        raw = Some(v);
                        break;
                    }
                }
            }
        }
    }
    let Some(v) = raw.filter(|v| (1..=1000).contains(v)) else { return Some(off) };
    let charging = xt.is_some() && bragi_get(&d, &c, lay, tgt, 0x10, 200) == Some(1);
    Some(Battery { kind: Kind::Headset, name: name.into(), level: Some((v / 10) as u8), charging })
}
