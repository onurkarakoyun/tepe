//! CPU, GPU, RAM, disk and network usage from Windows performance counters.
//! Samples once a second, and only while the island is showing them.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::state;

/// Lets Windows report values above 100 (multi-engine GPUs); clamped later.
const FMT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);

pub static WANT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
pub struct Sys {
    pub ready: bool,
    pub cpu: f32,
    pub gpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub vram_used: u64,
    pub disk_busy: f32,
    pub disk_free: u64,
    pub disk_total: u64,
    /// bytes per second
    pub net_down: f64,
    pub net_up: f64,
    pub hist_cpu: VecDeque<f32>,
    pub hist_gpu: VecDeque<f32>,
}

pub static SYS: Mutex<Option<Sys>> = Mutex::new(None);

pub fn get() -> Sys {
    SYS.lock().unwrap().clone().unwrap_or_default()
}

struct Q {
    q: PDH_HQUERY,
    cpu: PDH_HCOUNTER,
    gpu: PDH_HCOUNTER,
    vram: PDH_HCOUNTER,
    disk: PDH_HCOUNTER,
    down: PDH_HCOUNTER,
    up: PDH_HCOUNTER,
}

fn add(q: PDH_HQUERY, path: PCWSTR) -> PDH_HCOUNTER {
    let mut c = PDH_HCOUNTER::default();
    unsafe {
        let _ = PdhAddEnglishCounterW(q, path, 0, &mut c);
    }
    c
}

fn one(c: PDH_HCOUNTER) -> f64 {
    let mut v = PDH_FMT_COUNTERVALUE::default();
    unsafe {
        if PdhGetFormattedCounterValue(c, FMT, None, &mut v) == 0 {
            return v.Anonymous.doubleValue;
        }
    }
    0.0
}

/// Sum over all instances of a wildcard counter.
fn sum(c: PDH_HCOUNTER) -> f64 {
    unsafe {
        let (mut size, mut n) = (0u32, 0u32);
        let _ = PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut n, None);
        if size == 0 {
            return 0.0;
        }
        let mut buf = vec![0u8; size as usize + 64];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut n, Some(items)) != 0 {
            return 0.0;
        }
        (0..n as usize).map(|i| (*items.add(i)).FmtValue.Anonymous.doubleValue).filter(|v| v.is_finite()).sum()
    }
}

fn open() -> Option<Q> {
    unsafe {
        let mut q = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
            return None;
        }
        Some(Q {
            q,
            cpu: add(q, w!("\\Processor Information(_Total)\\% Processor Utility")),
            gpu: add(q, w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage")),
            vram: add(q, w!("\\GPU Adapter Memory(*)\\Dedicated Usage")),
            disk: add(q, w!("\\PhysicalDisk(_Total)\\% Idle Time")),
            down: add(q, w!("\\Network Interface(*)\\Bytes Received/sec")),
            up: add(q, w!("\\Network Interface(*)\\Bytes Sent/sec")),
        })
    }
}

fn push(h: &mut VecDeque<f32>, v: f32) {
    h.push_back(v);
    while h.len() > 40 {
        h.pop_front();
    }
}

pub fn spawn() {
    std::thread::spawn(|| {
        let mut q: Option<Q> = None;
        let mut warm = false;
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            if !WANT.load(Ordering::Relaxed) || state::paused() {
                // close the query while nobody looks, so it costs nothing
                if let Some(old) = q.take() {
                    unsafe {
                        let _ = PdhCloseQuery(old.q);
                    }
                }
                warm = false;
                continue;
            }
            if q.is_none() {
                q = open();
            }
            let Some(qq) = &q else { continue };
            unsafe {
                let _ = PdhCollectQueryData(qq.q);
            }
            if !warm {
                // rates need two samples
                warm = true;
                continue;
            }
            let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            let _ = unsafe { GlobalMemoryStatusEx(&mut ms) };
            let (mut free, mut total) = (0u64, 0u64);
            unsafe {
                let _ = GetDiskFreeSpaceExW(w!("C:\\"), None, Some(&mut total), Some(&mut free));
            }
            let mut g = SYS.lock().unwrap();
            let s = g.get_or_insert_with(Sys::default);
            s.ready = true;
            s.cpu = one(qq.cpu).clamp(0.0, 100.0) as f32;
            s.gpu = sum(qq.gpu).clamp(0.0, 100.0) as f32;
            s.vram_used = sum(qq.vram) as u64;
            s.disk_busy = (100.0 - one(qq.disk)).clamp(0.0, 100.0) as f32;
            s.ram_total = ms.ullTotalPhys;
            s.ram_used = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);
            s.disk_free = free;
            s.disk_total = total;
            s.net_down = sum(qq.down);
            s.net_up = sum(qq.up);
            let (c, gp) = (s.cpu, s.gpu);
            push(&mut s.hist_cpu, c);
            push(&mut s.hist_gpu, gp);
            drop(g);
            state::post(state::WM_APP_SYS);
        }
    });
}
