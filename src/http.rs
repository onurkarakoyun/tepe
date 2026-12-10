//! Minimal HTTPS client on WinHTTP (ships with Windows, so no TLS crate).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

struct H(*mut c_void);

impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Percent-encodes a query parameter value.
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

// ---- connectivity -------------------------------------------------------------
// Right after the PC starts the network is often not up yet, so the first
// fetches fail. When a request can't reach the internet Tepe goes "offline":
// a watcher asks a tiny endpoint every 10 s, and the moment anything answers
// every fetcher that registered with `when_online` is woken to refresh.

static OFFLINE: AtomicBool = AtomicBool::new(false);
static WAITERS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

/// True after a request failed to reach the internet, until one gets through.
pub fn offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
}

/// Calls `f` (from the watcher thread) whenever the connection comes back.
/// `f` should only wake its own thread, not fetch itself.
pub fn when_online(f: fn()) {
    WAITERS.lock().unwrap().push(f);
}

fn mark(reached: bool) {
    if reached {
        if OFFLINE.swap(false, Ordering::Relaxed) {
            let fs = WAITERS.lock().unwrap().clone();
            for f in fs {
                f();
            }
        }
    } else if !OFFLINE.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            while offline() {
                std::thread::sleep(Duration::from_secs(10));
                // any answer at all means the internet is back; `mark` wakes the rest
                let _ = request_bytes("GET", "www.gstatic.com", "/generate_204", "", &[]);
            }
        });
    }
}

/// One HTTPS request. Returns the status code and body.
pub fn request(method: &str, host: &str, path: &str, headers: &str, body: &[u8]) -> Result<(u32, String), String> {
    request_bytes(method, host, path, headers, body).map(|(s, b)| (s, String::from_utf8_lossy(&b).into_owned()))
}

/// The same, with the body as raw bytes (images).
pub fn request_bytes(method: &str, host: &str, path: &str, headers: &str, body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let r = send(method, host, path, headers, body);
    match &r {
        Ok(_) => mark(true),
        Err(Fail::Net(_)) => mark(false),
        Err(Fail::Local(_)) => {}
    }
    r.map_err(|e| match e {
        Fail::Net(s) | Fail::Local(s) => s,
    })
}

/// Why a request failed: the network (worth retrying when it comes back) or something here.
enum Fail {
    Net(String),
    Local(String),
}

/// `TEPE_OFFLINE_SECS=n`: act as if there were no internet for the first n seconds (testing).
fn simulated_offline() -> bool {
    static UNTIL: std::sync::OnceLock<Option<std::time::Instant>> = std::sync::OnceLock::new();
    UNTIL
        .get_or_init(|| {
            let n: u64 = std::env::var("TEPE_OFFLINE_SECS").ok()?.parse().ok()?;
            Some(std::time::Instant::now() + Duration::from_secs(n))
        })
        .is_some_and(|t| std::time::Instant::now() < t)
}

fn send(method: &str, host: &str, path: &str, headers: &str, body: &[u8]) -> Result<(u32, Vec<u8>), Fail> {
    if simulated_offline() {
        return Err(Fail::Net("İnternete ulaşılamadı".into()));
    }
    unsafe {
        let ses = H(WinHttpOpen(
            w!("Tepe/0.2"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if ses.0.is_null() {
            return Err(Fail::Local("WinHTTP açılamadı".into()));
        }
        let _ = WinHttpSetTimeouts(ses.0, 8000, 8000, 15000, 12000);
        let host_w = wide(host);
        let con = H(WinHttpConnect(ses.0, PCWSTR(host_w.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if con.0.is_null() {
            return Err(Fail::Net("Sunucuya bağlanılamadı".into()));
        }
        let verb = wide(method);
        let obj = wide(path);
        let req = H(WinHttpOpenRequest(
            con.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(obj.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return Err(Fail::Local("İstek oluşturulamadı".into()));
        }
        let hdr: Vec<u16> = headers.encode_utf16().collect();
        let opt = if body.is_empty() { None } else { Some(body.as_ptr() as *const c_void) };
        WinHttpSendRequest(
            req.0,
            if hdr.is_empty() { None } else { Some(&hdr) },
            opt,
            body.len() as u32,
            body.len() as u32,
            0,
        )
        .map_err(|_| Fail::Net("İnternete ulaşılamadı".to_string()))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|_| Fail::Net("Yanıt gelmedi".to_string()))?;

        let mut status = 0u32;
        let mut len = 4u32;
        let mut idx = 0u32;
        let _ = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            &mut idx,
        );

        let mut out = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut got = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got).is_err() || got == 0 {
                break;
            }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() > 4 << 20 {
                break;
            }
        }
        Ok((status, out))
    }
}
