//! Logitech wireless mice, keyboards and headsets (HID++ through Unifying, Lightspeed and Bolt receivers, and cable).
//!
//! Protocol sources:
//! - Solaar, github.com/pwr-Solaar/Solaar, lib/logitech_receiver/:
//!   base.py (ping, request/reply matching, error replies 0x8F / 0xFF, software id),
//!   hidpp20.py (feature lookup through ROOT 0x0000, DEVICE_NAME 0x0005, BATTERY_STATUS 0x1000,
//!   BATTERY_VOLTAGE 0x1001, UNIFIED_BATTERY 0x1004, ADC_MEASUREMENT 0x1F20,
//!   estimate_battery_level_percentage), hidpp10.py (battery registers 0x07 / 0x0D),
//!   receiver.py (pairing information and codename in register 0x2B5), base_usb.py (receiver ids).
//! - HeadsetControl, github.com/Sapd/HeadsetControl, lib/devices/logitech_*.hpp and
//!   protocols/hidpp_protocol.hpp, logitech_calibrations.hpp (headset ids, collections,
//!   battery request and voltage curves).
//!
//! Only read requests are sent: ping, feature lookup, battery, name and receiver info registers.

#![allow(unused_imports)]
use std::collections::BTreeMap;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Devices::HumanInterfaceDevice::HidD_FlushQueue;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::IO::*;

use super::{Battery, Kind};
use crate::hid;

/// Our HID++ software id (low nibble of the function byte). Solaar uses 0x0B, OpenRGB 0x07,
/// LGSTrayEx 0x0A, G HUB 0x0D, firmware 0x0F (Solaar base.py), so 0x0E keeps clear of them.
const SW: u8 = 0x0E;
/// One request/reply exchange.
const T: Duration = Duration::from_millis(300);
/// Stop asking a receiver about more slots after this long.
const RECEIVER_BUDGET: Duration = Duration::from_millis(1500);

/// Every device of this kind found, once each.
pub fn read() -> Vec<Battery> {
    let paths = hid::device_paths("vid_046d&pid_");
    if paths.is_empty() {
        return Vec::new();
    }
    // the collections of one USB interface share a device instance; group them
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in paths {
        groups.entry(group_key(&p)).or_default().push(p);
    }
    let mut out = Vec::new();
    for paths in groups.values() {
        let Some(pid) = paths.first().and_then(|p| pid_of(p)) else { continue };
        let receiver = receiver_kind(pid);
        let headset = HEADSETS.iter().find(|h| h.pid == pid);
        if receiver.is_none() && pid >> 8 == 0xC5 {
            continue; // 27 MHz and other receivers Solaar does not drive over HID++
        }
        let Some(link) = Link::open(paths, pid) else { continue };
        match receiver {
            Some(rk) => read_receiver(&link, rk, &mut out),
            None => read_direct(&link, headset, &mut out),
        }
    }
    out
}

// ---- device discovery ---------------------------------------------------------

/// `\\?\hid#vid_046d&pid_c539&mi_02&col01#7&2a5c&0&0000#{...}` →
/// `vid_046d&pid_c539&mi_02#7&2a5c&0`
fn group_key(path: &str) -> String {
    let p = path.to_lowercase();
    let parts: Vec<&str> = p.split('#').collect();
    match (parts.get(1), parts.get(2)) {
        (Some(id), Some(inst)) => {
            let id = match id.find("&col") {
                Some(i) => &id[..i],
                None => id,
            };
            let inst = inst.rsplit_once('&').map_or(*inst, |(a, _)| a);
            format!("{id}#{inst}")
        }
        _ => p,
    }
}

fn pid_of(path: &str) -> Option<u16> {
    let p = path.to_lowercase();
    let i = p.find("pid_")? + 4;
    u16::from_str_radix(p.get(i..i + 4)?, 16).ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Rx {
    Unifying,
    Bolt,
    Lightspeed,
    Nano,
}

/// Receiver product ids from Solaar base_usb.py (27 MHz EX100 0xC517 left out).
fn receiver_kind(pid: u16) -> Option<Rx> {
    match pid {
        0xC548 => Some(Rx::Bolt),
        0xC52B | 0xC532 => Some(Rx::Unifying),
        0xC539 | 0xC53A | 0xC53D | 0xC53F | 0xC541 | 0xC545 | 0xC547 | 0xC54D => Some(Rx::Lightspeed),
        0xC518 | 0xC51A | 0xC51B | 0xC521 | 0xC525 | 0xC526 | 0xC52E | 0xC52F | 0xC531 | 0xC534 | 0xC535
        | 0xC537 => Some(Rx::Nano),
        _ => None,
    }
}

struct Headset {
    pid: u16,
    name: &'static str,
    /// HeadsetControl's fixed battery request: feature index (function 0)
    index: u8,
    /// (mV, %) from HeadsetControl logitech_calibrations.hpp, highest first
    curve: &'static [(u16, u8)],
}

const G533_CURVE: &[(u16, u8)] = &[(4200, 100), (3850, 50), (3790, 30), (3750, 20), (3680, 5), (3330, 0)];
const G535_CURVE: &[(u16, u8)] = &[(4175, 100), (3817, 50), (3766, 30), (3730, 20), (3664, 5), (3310, 0)];
const G633_CURVE: &[(u16, u8)] =
    &[(4100, 100), (3950, 80), (3850, 60), (3750, 40), (3650, 20), (3500, 10), (3300, 5), (3150, 0)];
const GPRO_CURVE: &[(u16, u8)] = &[(4150, 100), (3830, 50), (3780, 30), (3740, 20), (3670, 5), (3320, 0)];

/// HeadsetControl logitech_g533.hpp, logitech_g535.hpp, logitech_g633_g933_935.hpp, logitech_gpro.hpp
const HEADSETS: &[Headset] = &[
    Headset { pid: 0x0A66, name: "Logitech G533", index: 0x07, curve: G533_CURVE },
    Headset { pid: 0x0AC4, name: "Logitech G535", index: 0x05, curve: G535_CURVE },
    Headset { pid: 0x0A5C, name: "Logitech G633", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0A89, name: "Logitech G635", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0A5B, name: "Logitech G933", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0A87, name: "Logitech G935", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0AB5, name: "Logitech G733", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0AFE, name: "Logitech G733", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0B1F, name: "Logitech G733", index: 0x08, curve: G633_CURVE },
    Headset { pid: 0x0AA7, name: "Logitech G PRO Wireless Headset", index: 0x06, curve: GPRO_CURVE },
    Headset { pid: 0x0AAA, name: "Logitech G PRO X Wireless", index: 0x06, curve: GPRO_CURVE },
    Headset { pid: 0x0ABA, name: "Logitech G PRO X Wireless", index: 0x06, curve: GPRO_CURVE },
    Headset { pid: 0x0AFB, name: "Logitech G PRO X 2", index: 0x06, curve: GPRO_CURVE },
    Headset { pid: 0x0AFC, name: "Logitech G PRO X 2", index: 0x06, curve: GPRO_CURVE },
];

// ---- HID++ transport ------------------------------------------------------------
// Windows splits the HID++ interface into a short (report 0x10, 7 bytes) and a long
// (report 0x11, 20 bytes) collection; a request goes out on one and its reply may come
// back on either, so both are read at once.

struct Port {
    h: HANDLE,
    ev: HANDLE,
    in_len: usize,
    out_len: usize,
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ev);
            let _ = CloseHandle(self.h);
        }
    }
}

impl Port {
    fn open(path: &str, in_len: u16, out_len: u16) -> Option<Port> {
        let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let h = CreateFileW(
                PCWSTR(w.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .ok()?;
            let ev = match CreateEventW(None, true, false, None) {
                Ok(e) => e,
                Err(_) => {
                    let _ = CloseHandle(h);
                    return None;
                }
            };
            Some(Port { h, ev, in_len: in_len as usize, out_len: out_len as usize })
        }
    }

    fn write(&self, msg: &[u8]) -> bool {
        if msg.len() > self.out_len {
            return false;
        }
        let mut buf = vec![0u8; self.out_len];
        buf[..msg.len()].copy_from_slice(msg);
        unsafe {
            let _ = ResetEvent(self.ev);
            let mut n = 0u32;
            let mut ov = OVERLAPPED { hEvent: self.ev, ..Default::default() };
            if !started(WriteFile(self.h, Some(&buf), None, Some(&mut ov))) {
                return false;
            }
            if WaitForSingleObject(self.ev, T.as_millis() as u32) != WAIT_OBJECT_0 {
                let _ = CancelIo(self.h);
                let _ = GetOverlappedResult(self.h, &ov, &mut n, true);
                return false;
            }
            GetOverlappedResult(self.h, &ov, &mut n, false).is_ok()
        }
    }
}

fn started(r: windows::core::Result<()>) -> bool {
    match r {
        Ok(()) => true,
        Err(e) => e.code() == ERROR_IO_PENDING.to_hresult(),
    }
}

#[derive(Debug)]
enum Fail {
    Timeout,
    /// HID++ 1.0 error (0x8F reply)
    Err10(u8),
    /// HID++ 2.0 error (0xFF reply)
    Err20,
}

struct Link {
    short: Option<Port>,
    long: Option<Port>,
}

impl Link {
    /// Opens only the vendor HID++ collections of one interface: usage page 0xFF00 usage 1
    /// (short) and 2 (long); 0xFF43 usage 0x0202 (headsets, HeadsetControl); and for the G535
    /// the 0x000C usage 1 collection HeadsetControl talks to.
    fn open(paths: &[String], pid: u16) -> Option<Link> {
        let mut short = None;
        let mut long = None;
        for p in paths {
            let caps = {
                let Some(d) = hid::open(p, false, false) else { continue };
                let Some(c) = hid::caps(&d) else { continue };
                c
            };
            let is_short = caps.usage_page == 0xFF00 && caps.usage == 0x0001 && caps.output_len >= 7;
            let is_long = caps.output_len >= 20
                && caps.input_len >= 20
                && ((caps.usage_page == 0xFF00 && caps.usage == 0x0002)
                    || (caps.usage_page == 0xFF43 && caps.usage == 0x0202)
                    || (pid == 0x0AC4 && caps.usage_page == 0x000C && caps.usage == 0x0001));
            if is_short && short.is_none() {
                short = Port::open(p, caps.input_len, caps.output_len);
            } else if is_long && long.is_none() {
                long = Port::open(p, caps.input_len, caps.output_len);
            }
        }
        if short.is_none() && long.is_none() {
            return None;
        }
        Some(Link { short, long })
    }

    /// One HID++ request, matched the way Solaar base.py request() does: same device
    /// index (or index ^ 0xFF), same sub id / feature index and function + software id.
    fn request(&self, dev: u8, b0: u8, b1: u8, params: &[u8]) -> Result<Vec<u8>, Fail> {
        if params.len() > 16 {
            return Err(Fail::Timeout);
        }
        let ports: Vec<&Port> = [self.short.as_ref(), self.long.as_ref()].into_iter().flatten().collect();
        for p in &ports {
            unsafe {
                let _ = HidD_FlushQueue(p.h);
            }
        }
        let sent = match (&self.short, &self.long) {
            (Some(s), _) if params.len() <= 3 => {
                let mut m = vec![0x10, dev, b0, b1];
                m.extend_from_slice(params);
                m.resize(7, 0);
                s.write(&m)
            }
            (_, Some(l)) => {
                let mut m = vec![0x11, dev, b0, b1];
                m.extend_from_slice(params);
                m.resize(20, 0);
                l.write(&m)
            }
            _ => false,
        };
        if !sent {
            return Err(Fail::Timeout);
        }

        let n = ports.len();
        let deadline = Instant::now() + T;
        let mut bufs: Vec<Vec<u8>> = ports.iter().map(|p| vec![0u8; p.in_len.max(1)]).collect();
        let mut ovs: Vec<OVERLAPPED> = ports.iter().map(|p| OVERLAPPED { hEvent: p.ev, ..Default::default() }).collect();
        let mut pending = vec![false; n];
        let mut result = Err(Fail::Timeout);
        unsafe {
            loop {
                for i in 0..n {
                    if !pending[i] {
                        let _ = ResetEvent(ports[i].ev);
                        ovs[i] = OVERLAPPED { hEvent: ports[i].ev, ..Default::default() };
                        bufs[i].fill(0);
                        pending[i] = started(ReadFile(ports[i].h, Some(&mut bufs[i]), None, Some(&mut ovs[i])));
                    }
                }
                let idx: Vec<usize> = (0..n).filter(|&i| pending[i]).collect();
                if idx.is_empty() {
                    break;
                }
                let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
                if left == 0 {
                    break;
                }
                let evs: Vec<HANDLE> = idx.iter().map(|&i| ports[i].ev).collect();
                let w = WaitForMultipleObjects(&evs, false, left);
                let k = w.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                let Some(&i) = idx.get(k) else { break };
                pending[i] = false;
                let mut got = 0u32;
                if GetOverlappedResult(ports[i].h, &ovs[i], &mut got, false).is_err() {
                    break;
                }
                let len = (got as usize).min(bufs[i].len());
                if let Some(r) = classify(&bufs[i][..len], dev, b0, b1, params) {
                    result = r;
                    break;
                }
            }
            for i in 0..n {
                if pending[i] {
                    let mut x = 0u32;
                    let _ = CancelIo(ports[i].h);
                    let _ = GetOverlappedResult(ports[i].h, &ovs[i], &mut x, true);
                }
            }
        }
        result
    }
}

/// None: not the reply to our request (a notification or someone else's traffic).
fn classify(buf: &[u8], dev: u8, b0: u8, b1: u8, params: &[u8]) -> Option<Result<Vec<u8>, Fail>> {
    let size = match buf.first()? {
        0x10 => 7,
        0x11 => 20,
        _ => return None,
    };
    let buf = buf.get(..size)?;
    let rdev = *buf.get(1)?;
    if rdev != dev && rdev != dev ^ 0xFF {
        return None;
    }
    let p = buf.get(2..)?;
    let same = |a: usize| at(p, a) == b0 && at(p, a + 1) == b1;
    if size == 7 && at(p, 0) == 0x8F && same(1) {
        return Some(Err(Fail::Err10(at(p, 3))));
    }
    if at(p, 0) == 0xFF && same(1) {
        return Some(Err(Fail::Err20));
    }
    if same(0) {
        // long receiver register reads also echo the sub-register (Solaar base.py)
        if b0 == 0x83 && b1 == 0xB5 && at(p, 2) != at(params, 0) {
            return None;
        }
        return Some(Ok(p.get(2..).unwrap_or(&[]).to_vec()));
    }
    None
}

fn at(v: &[u8], i: usize) -> u8 {
    v.get(i).copied().unwrap_or(0)
}

// ---- HID++ calls ------------------------------------------------------------------

enum Ping {
    /// HID++ major version
    Online(u8),
    Offline,
    /// no device paired at this index
    Absent,
}

/// ROOT ping (function 1) — Solaar base.py ping().
fn ping(link: &Link, dev: u8) -> Ping {
    match link.request(dev, 0x00, 0x10 | SW, &[0, 0, 0x5A]) {
        Ok(r) => Ping::Online(at(&r, 0).max(2)),
        Err(Fail::Err10(0x01)) => Ping::Online(1), // HID++ 1.0 answers "invalid sub id"
        Err(Fail::Err10(0x08)) => Ping::Absent,    // unknown device
        _ => Ping::Offline,                        // resource error, connection failed, timeout
    }
}

/// ROOT getFeature(id) → feature index (Solaar hidpp20.py FeaturesArray).
fn feature(link: &Link, dev: u8, id: u16) -> Option<u8> {
    let r = link.request(dev, 0x00, SW, &[(id >> 8) as u8, id as u8]).ok()?;
    let i = at(&r, 0);
    (i != 0).then_some(i)
}

fn call(link: &Link, dev: u8, index: u8, func: u8, params: &[u8]) -> Option<Vec<u8>> {
    link.request(dev, index, (func << 4) | SW, params).ok()
}

/// HID++ 1.0 short register read (0x81).
fn register(link: &Link, dev: u8, reg: u8) -> Option<Vec<u8>> {
    link.request(dev, 0x81, reg, &[0, 0, 0]).ok()
}

/// Receiver long register 0x2B5 read (0x83 0xB5 sub).
fn receiver_info(link: &Link, sub: u8, extra: u8) -> Option<Vec<u8>> {
    link.request(0xFF, 0x83, 0xB5, &[sub, extra, 0]).ok()
}

/// Linear interpolation over (mV, %) points, highest first.
fn curve_percent(mv: u16, curve: &[(u16, u8)]) -> u8 {
    let (Some(&(top_v, top_p)), Some(&(low_v, low_p))) = (curve.first(), curve.last()) else { return 0 };
    if mv >= top_v {
        return top_p;
    }
    if mv <= low_v {
        return low_p;
    }
    for w in curve.windows(2) {
        let ((vh, ph), (vl, pl)) = (w[0], w[1]);
        if vl <= mv && mv <= vh && vh > vl {
            let p = pl as u32 + (ph as u32 - pl as u32) * (mv - vl) as u32 / (vh - vl) as u32;
            return p.min(100) as u8;
        }
    }
    0
}

/// Solaar hidpp20.py estimate_battery_level_percentage
const SOLAAR_CURVE: &[(u16, u8)] = &[
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3811, 50),
    (3778, 40),
    (3751, 30),
    (3717, 20),
    (3671, 10),
    (3646, 5),
    (3579, 2),
    (3500, 0),
];

/// (level, charging); level None = feature present but no reading (headset idle).
fn battery20(link: &Link, dev: u8, curve: &[(u16, u8)]) -> Option<(Option<u8>, bool)> {
    // UNIFIED_BATTERY get_status (function 1): soc %, level flags, status, external power
    if let Some(i) = feature(link, dev, 0x1004) {
        if let Some(r) = call(link, dev, i, 1, &[]) {
            let level = match (at(&r, 0), at(&r, 1)) {
                (s, _) if s > 0 => s.min(100),
                (_, l) if l & 8 != 0 => 90,
                (_, l) if l & 4 != 0 => 50,
                (_, l) if l & 2 != 0 => 20,
                (_, l) if l & 1 != 0 => 5,
                _ => 0,
            };
            // BatteryStatus: 1 recharging, 2 almost full, 3 full, 4 slow recharge
            return Some((Some(level), matches!(at(&r, 2), 1 | 2 | 4)));
        }
    }
    // BATTERY_STATUS (function 0): level %, next level, status
    if let Some(i) = feature(link, dev, 0x1000) {
        if let Some(r) = call(link, dev, i, 0, &[]) {
            let level = at(&r, 0);
            let level = (level > 0).then(|| level.min(100));
            return Some((level, matches!(at(&r, 2), 1 | 2 | 4)));
        }
    }
    // BATTERY_VOLTAGE (function 0): mV (BE), flags (bit 7 = on charge)
    if let Some(i) = feature(link, dev, 0x1001) {
        if let Some(r) = call(link, dev, i, 0, &[]) {
            let mv = u16::from_be_bytes([at(&r, 0), at(&r, 1)]);
            let flags = at(&r, 2);
            let full = flags & 0x80 != 0 && flags & 0x03 == 0x01;
            let level = if full { 100 } else { curve_percent(mv, SOLAAR_CURVE) };
            return Some((Some(level), flags & 0x80 != 0 && !full));
        }
    }
    // ADC_MEASUREMENT (function 0): mV (BE), flags (bit 0 = valid, bit 1 = charging); headsets
    if let Some(i) = feature(link, dev, 0x1F20) {
        return Some(match call(link, dev, i, 0, &[]) {
            Some(r) => adc(&r, curve),
            None => (None, false), // Solaar: errors while the headset is connected but inactive
        });
    }
    None
}

/// HeadsetControl / Solaar ADC reply: [mV hi, mV lo, flags]
fn adc(r: &[u8], curve: &[(u16, u8)]) -> (Option<u8>, bool) {
    let mv = u16::from_be_bytes([at(r, 0), at(r, 1)]);
    let flags = at(r, 2);
    let low = curve.last().map_or(0, |c| c.0);
    if flags & 0x01 == 0 || mv < low {
        return (None, false); // HeadsetControl: below the curve = unavailable
    }
    (Some(curve_percent(mv, curve)), flags & 0x02 != 0)
}

/// DEVICE_NAME 0x0005: getCount (0), getDeviceName(offset) (1), getType (2).
fn name20(link: &Link, dev: u8) -> (Option<String>, Option<Kind>) {
    let Some(i) = feature(link, dev, 0x0005) else { return (None, None) };
    let mut name = Vec::new();
    if let Some(r) = call(link, dev, i, 0, &[]) {
        let len = (at(&r, 0) as usize).min(64);
        while name.len() < len {
            let Some(frag) = call(link, dev, i, 1, &[name.len() as u8]) else { break };
            let take = frag.iter().take(len - name.len()).copied().collect::<Vec<u8>>();
            if take.is_empty() {
                break;
            }
            name.extend(take);
        }
    }
    let name = String::from_utf8_lossy(&name).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    // hidpp20_constants.py DEVICE_KIND
    let kind = call(link, dev, i, 2, &[]).and_then(|r| match at(&r, 0) {
        0x00 | 0x02 => Some(Kind::Keyboard),
        0x03..=0x05 => Some(Kind::Mouse),
        0x01 | 0x06 => Some(Kind::Other),
        _ => None,
    });
    ((!name.is_empty()).then_some(name), kind)
}

/// HID++ 1.0 battery registers, Solaar hidpp10.py parse_battery_status.
fn battery10(link: &Link, dev: u8) -> Option<(Option<u8>, bool)> {
    if let Some(r) = register(link, dev, 0x0D) {
        let st = at(&r, 2) & 0xF0;
        return Some((Some(at(&r, 0).min(100)), st == 0x50));
    }
    if let Some(r) = register(link, dev, 0x07) {
        let level = match at(&r, 0) {
            7 => 90,
            5 => 50,
            3 => 20,
            1 => 5,
            _ => 0,
        };
        let c = at(&r, 1);
        let charging = c & 0x21 == 0x21 && c & 0x22 != 0x22;
        let level = if c & 0x03 != 0 && at(&r, 0) == 0 { None } else { Some(level) };
        return Some((level, charging));
    }
    None
}

fn branded(name: &str) -> String {
    let n = name.trim();
    if n.to_lowercase().starts_with("logitech") {
        n.to_string()
    } else {
        format!("Logitech {n}")
    }
}

fn kind_from_name(name: &str) -> Option<Kind> {
    let n = name.to_lowercase();
    if n.contains("mouse") || n.contains("mx master") || n.contains("mx anywhere") || n.contains("trackball") {
        Some(Kind::Mouse)
    } else if n.contains("keyboard") || n.contains("keys") {
        Some(Kind::Keyboard)
    } else if n.contains("headset") || n.contains("head") {
        Some(Kind::Headset)
    } else {
        None
    }
}

// ---- receivers ----------------------------------------------------------------------

fn read_receiver(link: &Link, rx: Rx, out: &mut Vec<Battery>) {
    let start = Instant::now();
    let max = match rx {
        Rx::Unifying | Rx::Bolt => 6,
        // Solaar receiver.py: receiver information sub-register 0x03, byte 6
        _ => match receiver_info(link, 0x03, 0).map(|r| at(&r, 6)) {
            Some(m @ 1..=6) => m,
            _ => 6,
        },
    };
    for n in 1..=max {
        if start.elapsed() > RECEIVER_BUDGET {
            break;
        }
        // pairing information: Unifying style 0x20+n-1 (kind = byte 7 & 0x0F), Bolt 0x50+n (byte 1)
        let pair = match rx {
            Rx::Bolt => receiver_info(link, 0x50 + n, 0).map(|r| at(&r, 1) & 0x0F),
            _ => receiver_info(link, 0x20 + n - 1, 0).map(|r| at(&r, 7) & 0x0F),
        };
        if pair.is_none() && matches!(rx, Rx::Unifying | Rx::Bolt) {
            continue; // nothing paired in this slot
        }
        // hidpp10_constants.py DEVICE_KIND
        let pair_kind = pair.and_then(|k| match k {
            0x01 | 0x03 => Some(Kind::Keyboard),
            0x02 | 0x08 | 0x09 => Some(Kind::Mouse),
            0x0B | 0x0C => Some(Kind::Gamepad),
            0x0D => Some(Kind::Headset),
            _ => None,
        });
        let codename = || -> Option<String> {
            let s = match rx {
                Rx::Bolt => {
                    let r = receiver_info(link, 0x60 + n, 0x01)?;
                    let len = (at(&r, 2) as usize).min(14);
                    r.get(3..3 + len)?.to_vec()
                }
                _ => {
                    let r = receiver_info(link, 0x40 + n - 1, 0)?;
                    let len = (at(&r, 1) as usize).min(16);
                    r.get(2..2 + len)?.to_vec()
                }
            };
            let s = String::from_utf8_lossy(&s).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
            (!s.is_empty()).then_some(s)
        };
        match ping(link, n) {
            Ping::Absent => {}
            Ping::Offline => {
                if let Some(name) = codename() {
                    let kind = pair_kind.or_else(|| kind_from_name(&name)).unwrap_or(Kind::Other);
                    out.push(Battery { kind, name: branded(&name), level: None, charging: false });
                }
            }
            Ping::Online(v) => {
                let (name, kind, bat) = if v >= 2 {
                    let bat = battery20(link, n, SOLAAR_CURVE);
                    if bat.is_none() {
                        continue; // no battery feature (or it went to sleep meanwhile)
                    }
                    let (name, kind) = name20(link, n);
                    (name.or_else(|| codename()), kind, bat)
                } else {
                    let bat = battery10(link, n);
                    if bat.is_none() {
                        continue;
                    }
                    (codename(), None, bat)
                };
                let Some((level, charging)) = bat else { continue };
                let name = name.unwrap_or_else(|| format!("wireless device {n}"));
                let kind = kind.or(pair_kind).or_else(|| kind_from_name(&name)).unwrap_or(Kind::Other);
                out.push(Battery { kind, name: branded(&name), level, charging });
            }
        }
    }
}

// ---- cable devices and headset dongles (device index 0xFF) -----------------------------

fn read_direct(link: &Link, headset: Option<&Headset>, out: &mut Vec<Battery>) {
    let curve = headset.map_or(SOLAAR_CURVE, |h| h.curve);
    let online = matches!(ping(link, 0xFF), Ping::Online(v) if v >= 2);
    let mut bat = if online { battery20(link, 0xFF, curve) } else { None };
    if online && bat.is_none() {
        // HeadsetControl's fixed request: feature index, function 0 → [mV hi, mV lo, state]
        if let Some(h) = headset {
            bat = call(link, 0xFF, h.index, 0, &[]).map(|r| adc(&r, curve));
        }
    }
    let (name, kind) = if online && bat.is_some() { name20(link, 0xFF) } else { (None, None) };
    let name = match (headset, name) {
        (Some(h), _) => h.name.to_string(),
        (None, Some(n)) => branded(&n),
        (None, None) => return,
    };
    let kind = if headset.is_some() {
        Kind::Headset
    } else {
        match kind.or_else(|| kind_from_name(&name)) {
            Some(k) => k,
            None => Kind::Other,
        }
    };
    match bat {
        Some((level, charging)) => out.push(Battery { kind, name, level, charging }),
        // dongle plugged in, headset off or asleep
        None if headset.is_some() => out.push(Battery { kind, name, level: None, charging: false }),
        None => {}
    }
}
