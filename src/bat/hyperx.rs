//! HyperX (HP) wireless headsets, mice and keyboards.

#![allow(unused_imports)]
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{Battery, Kind};
use crate::hid;

/// Every HyperX device found, once each.
pub fn read() -> Vec<Battery> {
    let mut v: Vec<Battery> = hyperx_cloud_iii().into_iter().collect();
    v.extend(others());
    v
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


// ---- Other HyperX wireless headsets ------------------------------------------
// Protocols follow HeadsetControl (github.com/Sapd/HeadsetControl,
// lib/devices/hyperx_*.hpp). Only battery/link/charging GET queries are sent,
// and only to a collection matching the table (usage page and/or exact output
// report length), so no unrelated collection is ever written to.
// No battery protocol is documented for HyperX wireless mice/keyboards, so
// none are included.

#[derive(Clone, Copy)]
enum Proto {
    Cloud2,         // hyperx_cloud_2_wireless.hpp
    Cloud2Kingston, // hyperx_cloud_2_wireless_kingston.hpp
    AlphaWireless,  // hyperx_cloud_alpha_wireless.hpp
    Flight,         // hyperx_cloud_flight.hpp
    Cloud3S,        // hyperx_cloud_3s_wireless.hpp
    Alpha2,         // hyperx_cloud_alpha_2_wireless.hpp
}

struct Entry {
    vid: u16,
    pid: u16,
    name: &'static str,
    /// Required (usage page, usage); None = any vendor page (>= 0xFF00 or 0x01C0).
    page: Option<(u16, u16)>,
    /// Required exact output report length (incl. report id); 0 = any >= 5.
    out_len: usize,
    proto: Proto,
}

const TABLE: &[Entry] = &[
    Entry { vid: 0x03f0, pid: 0x0696, name: "HyperX Cloud II Wireless", page: Some((0xFF90, 0x0303)), out_len: 0, proto: Proto::Cloud2 },
    Entry { vid: 0x03f0, pid: 0x018b, name: "HyperX Cloud II Wireless", page: Some((0xFF90, 0x0303)), out_len: 0, proto: Proto::Cloud2 },
    Entry { vid: 0x0951, pid: 0x1718, name: "HyperX Cloud II Wireless", page: None, out_len: 62, proto: Proto::Cloud2Kingston },
    Entry { vid: 0x03f0, pid: 0x098d, name: "HyperX Cloud Alpha Wireless", page: None, out_len: 31, proto: Proto::AlphaWireless },
    Entry { vid: 0x0951, pid: 0x16c4, name: "HyperX Cloud Flight", page: None, out_len: 20, proto: Proto::Flight },
    Entry { vid: 0x0951, pid: 0x1723, name: "HyperX Cloud Flight", page: None, out_len: 20, proto: Proto::Flight },
    Entry { vid: 0x03f0, pid: 0x02cc, name: "HyperX Cloud III S Wireless", page: Some((0x01c0, 0x0001)), out_len: 64, proto: Proto::Cloud3S },
    Entry { vid: 0x03f0, pid: 0x08be, name: "HyperX Cloud Alpha 2 Wireless", page: Some((0xff13, 0xff00)), out_len: 64, proto: Proto::Alpha2 },
];

const EXCHANGE: Duration = Duration::from_millis(500);

fn others() -> Vec<Battery> {
    let mut paths = hid::device_paths("vid_03f0&pid_");
    paths.extend(hid::device_paths("vid_0951&pid_"));
    let mut found = Vec::new();
    if paths.is_empty() {
        return found;
    }
    let lower: Vec<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    for e in TABLE {
        let tag = format!("vid_{:04x}&pid_{:04x}", e.vid, e.pid);
        // One entry per physical device: stop at the first matching collection.
        for (i, lp) in lower.iter().enumerate() {
            if !lp.contains(&tag) {
                continue;
            }
            if let Some(b) = query(e, &paths[i]) {
                found.push(b);
                break;
            }
        }
    }
    found
}

fn query(e: &Entry, path: &str) -> Option<Battery> {
    let probe = hid::open(path, false, false)?;
    let c = hid::caps(&probe)?;
    drop(probe);
    let ok_page = match e.page {
        Some((p, u)) => c.usage_page == p && c.usage == u,
        None => c.usage_page >= 0xFF00 || c.usage_page == 0x01c0,
    };
    let olen = c.output_len as usize;
    let ok_len = if e.out_len == 0 { olen >= 5 } else { olen == e.out_len };
    if !ok_page || !ok_len || c.input_len < 5 {
        return None;
    }
    let mk = |level: Option<u8>, charging: bool| Battery { kind: Kind::Headset, name: e.name.into(), level, charging };
    let Some(d) = hid::open(path, true, true) else { return Some(mk(None, false)) };
    let ilen = c.input_len as usize;
    // Pads the request to the output report length and waits for a reply.
    let xchg = |req: &[u8], accept: &dyn Fn(&[u8]) -> bool| -> Option<Vec<u8>> {
        let mut out = vec![0u8; olen];
        let n = req.len().min(olen);
        out[..n].copy_from_slice(&req[..n]);
        hid::write_read(&d, &out, ilen, EXCHANGE, |b| accept(b))
    };
    let pct = |v: u8| if v <= 100 { Some(v) } else { None };
    Some(match e.proto {
        Proto::Cloud2 => {
            let get = |cmd: u8| xchg(&[0x06, 0xff, 0xbb, cmd, 0x00], &|b| b.len() > 7 && b[..4] == [0x06, 0xff, 0xbb, cmd]);
            match get(0x02) {
                Some(r) => {
                    let chg = get(0x03).map(|c| c[4] == 1).unwrap_or(false);
                    mk(pct(r[7]), chg)
                }
                None => mk(None, false),
            }
        }
        Proto::Cloud2Kingston => {
            let get = |cmd: u8| {
                let mut req = [0u8; 17];
                req[..14].copy_from_slice(&[0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00, 0x00]);
                req[14] = 0xBB;
                req[15] = cmd;
                xchg(&req, &|b| b.len() > 7 && b[0] == 0x0B && b[2] == 0xBB && b[3] == cmd)
            };
            match get(0x02) {
                Some(r) => {
                    let chg = get(0x03).map(|c| c[4] == 1).unwrap_or(false);
                    mk(pct(r[7]), chg)
                }
                None => mk(None, false),
            }
        }
        Proto::AlphaWireless => {
            // The source does not validate any reply header; byte 3 carries the value.
            let get = |cmd: u8| xchg(&[0x21, 0xbb, cmd], &|b| b.len() > 3);
            match get(0x03) {
                Some(r) if r[3] != 0x01 => {
                    if get(0x0c).map(|c| c[3] == 0x01).unwrap_or(false) {
                        mk(None, true)
                    } else {
                        match get(0x0b) {
                            Some(l) => mk(pct(l[3]), false),
                            None => mk(None, false),
                        }
                    }
                }
                _ => mk(None, false),
            }
        }
        Proto::Flight => {
            // Reply carries battery voltage (mV, big endian) in bytes 3..5.
            match xchg(&[0x21, 0xff, 0x05], &|b| b.len() > 4) {
                Some(r) => {
                    let mv = ((r[3] as u32) << 8) | r[4] as u32;
                    if !(3000..=4600).contains(&mv) {
                        mk(None, false)
                    } else {
                        mk(Some(flight_percent(mv as f64)), mv > 0x100B)
                    }
                }
                None => mk(None, false),
            }
        }
        Proto::Cloud3S => {
            let get = |op: u8, need: usize| {
                xchg(&[0x0c, 0x02, 0x03, 0x01, 0x00, op], &|b| b.len() >= 6 + need && b[0] == 0x0c && b[3] == 0x01 && b[5] == op)
            };
            match get(0x02, 1) {
                Some(l) if l[6] == 0x02 => match get(0x06, 3) {
                    Some(r) if r[6] <= 100 => {
                        let chg = get(0x48, 1).map(|c| c[6] == 0x01).unwrap_or(false);
                        mk(Some(r[6]), chg)
                    }
                    _ => mk(None, false),
                },
                _ => mk(None, false),
            }
        }
        Proto::Alpha2 => {
            let get = |cmd: u8, sub: u8| xchg(&[cmd, sub], &|b| b.len() > 3 && b[0] == cmd + 1 && b[1] == sub);
            match get(0x52, 0x01) {
                Some(l) if l[2] != 0 => match get(0x50, 0x02) {
                    Some(r) => mk(pct(r[2]), r[3] == 0x01),
                    None => mk(None, false),
                },
                _ => mk(None, false),
            }
        }
    })
}

/// Voltage (mV) to percent, curve from HeadsetControl's hyperx_cloud_flight.hpp.
fn flight_percent(v: f64) -> u8 {
    let p = if v <= 3648.0 {
        0.00125 * v
    } else if v > 3975.0 {
        100.0
    } else {
        2.547505e-8 * v.powi(4) - 3.900299e-4 * v.powi(3) + 2.238321 * v.powi(2) - 5706.256 * v + 5452299.0
    };
    p.round().clamp(0.0, 100.0) as u8
}
