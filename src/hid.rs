//! Minimal HID access: enumerate device paths, read caps, feature reports,
//! and output-report-then-input-report exchanges with a timeout.

use std::time::{Duration, Instant};

use windows::core::{Result, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::IO::*;

pub struct Caps {
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
}

pub struct Dev(HANDLE);

impl Drop for Dev {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// All present HID interface paths whose lowercase form contains `filter`.
pub fn device_paths(filter: &str) -> Vec<String> {
    unsafe {
        let guid = HidD_GetHidGuid();
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &guid, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
            != CR_SUCCESS
        {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(&guid, PCWSTR::null(), &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
            != CR_SUCCESS
        {
            return Vec::new();
        }
        buf.split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .filter(|p| p.to_lowercase().contains(filter))
            .collect()
    }
}

/// `rw = false` opens with no access rights, which still allows feature
/// reports on collections Windows owns exclusively (mice, keyboards).
pub fn open(path: &str, rw: bool, overlapped: bool) -> Option<Dev> {
    let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let access = if rw { GENERIC_READ.0 | GENERIC_WRITE.0 } else { 0 };
    let flags = if overlapped { FILE_FLAG_OVERLAPPED } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
    unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    }
    .ok()
    .map(Dev)
}

pub fn caps(d: &Dev) -> Option<Caps> {
    unsafe {
        let mut pp = PHIDP_PREPARSED_DATA::default();
        if !HidD_GetPreparsedData(d.0, &mut pp) {
            return None;
        }
        let mut c = HIDP_CAPS::default();
        let st = HidP_GetCaps(pp, &mut c);
        let _ = HidD_FreePreparsedData(pp);
        if st != HIDP_STATUS_SUCCESS {
            return None;
        }
        Some(Caps {
            usage_page: c.UsagePage,
            usage: c.Usage,
            input_len: c.InputReportByteLength,
            output_len: c.OutputReportByteLength,
            feature_len: c.FeatureReportByteLength,
        })
    }
}

pub fn set_feature(d: &Dev, buf: &[u8]) -> bool {
    unsafe { HidD_SetFeature(d.0, buf.as_ptr() as _, buf.len() as u32) }
}

pub fn get_feature(d: &Dev, buf: &mut [u8]) -> bool {
    unsafe { HidD_GetFeature(d.0, buf.as_mut_ptr() as _, buf.len() as u32) }
}

/// The device's current input report (no command is sent). `buf[0]` = report id.
pub fn get_input_report(d: &Dev, buf: &mut [u8]) -> bool {
    unsafe { HidD_GetInputReport(d.0, buf.as_mut_ptr() as _, buf.len() as u32) }
}

fn started(r: Result<()>) -> bool {
    match r {
        Ok(()) => true,
        Err(e) => e.code() == ERROR_IO_PENDING.to_hresult(),
    }
}

/// Write one output report, then read input reports until `accept` returns
/// true or `timeout` passes. The device must be opened overlapped.
pub fn write_read(
    d: &Dev,
    out: &[u8],
    in_len: usize,
    timeout: Duration,
    accept: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    unsafe {
        let ev = CreateEventW(None, true, false, None).ok()?;
        let result = (|| {
            let mut n = 0u32;
            let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
            if !started(WriteFile(d.0, Some(out), None, Some(&mut ov))) {
                return None;
            }
            if WaitForSingleObject(ev, 1000) != WAIT_OBJECT_0 {
                let _ = CancelIo(d.0);
                let _ = GetOverlappedResult(d.0, &ov, &mut n, true);
                return None;
            }
            GetOverlappedResult(d.0, &ov, &mut n, false).ok()?;

            let deadline = Instant::now() + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
                if left == 0 {
                    return None;
                }
                let _ = ResetEvent(ev);
                let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
                let mut buf = vec![0u8; in_len];
                if !started(ReadFile(d.0, Some(&mut buf), None, Some(&mut ov))) {
                    return None;
                }
                if WaitForSingleObject(ev, left) != WAIT_OBJECT_0 {
                    let _ = CancelIo(d.0);
                    let _ = GetOverlappedResult(d.0, &ov, &mut n, true);
                    return None;
                }
                GetOverlappedResult(d.0, &ov, &mut n, false).ok()?;
                if accept(&buf) {
                    return Some(buf);
                }
            }
        })();
        let _ = CloseHandle(ev);
        result
    }
}
