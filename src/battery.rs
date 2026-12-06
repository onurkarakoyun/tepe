//! Battery readers for 2.4 GHz dongle devices, polled on a background thread.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::hid;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headset,
}

#[derive(Clone, PartialEq)]
pub struct Battery {
    pub kind: Kind,
    pub name: &'static str,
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
        let list: Vec<Battery> = [razer_deathadder_v3_pro(), steelseries_apex_pro_mini(), hyperx_cloud_iii()]
            .into_iter()
            .flatten()
            .collect();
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
        return Some(Battery { kind: Kind::Mouse, name: "Razer DeathAdder V3 Pro", level, charging });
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
                return Some(Battery { kind: Kind::Keyboard, name, level: Some(level), charging });
            }
        }
    }
    // the report holds other data after some events; keep the last good value
    let last = *LAST_KB.lock().unwrap();
    let recent = last.filter(|l| l.2.elapsed() < Duration::from_secs(3600));
    Some(Battery { kind: Kind::Keyboard, name, level: recent.map(|l| l.0), charging: recent.is_some_and(|l| l.1) })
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
            return Some(Battery { kind: Kind::Headset, name, level: None, charging: false });
        };
        let mut out = vec![0u8; c.output_len as usize];
        out[0] = 0x66;
        out[1] = 0x89;
        let resp = hid::write_read(&d, &out, c.input_len as usize, Duration::from_millis(1000), |b| {
            b.len() > 4 && b[0] == 0x66 && b[1] == 0x89
        });
        let level = resp.map(|b| b[4]).filter(|&v| (1..=100).contains(&v));
        return Some(Battery { kind: Kind::Headset, name, level, charging: false });
    }
    None
}
