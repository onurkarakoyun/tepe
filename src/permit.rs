//! Answering Claude Code's permission prompts from the island.
//!
//! Claude runs `tepe.exe permit` (a blocking PermissionRequest hook). That
//! process asks the running Tepe over a local named pipe; the island opens
//! with "İzin ver" / "Reddet", and the answer goes back the same way. No
//! answer within `WAIT_SECS` (or no Tepe at all) means no decision: Claude's
//! own dialog then asks as usual, so nothing is ever approved by itself.
//!
//! The pipe only takes local clients, and the hook only talks to a pipe
//! served by this same executable, so another program cannot answer for it.

use serde_json::{json, Value};
use std::io::Read;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;

const PIPE: PCWSTR = w!(r"\\.\pipe\tepe-izin");
/// How long the island waits for a click before Claude's own dialog takes over.
pub const WAIT_SECS: u64 = 30;

pub struct Ask {
    pub id: u64,
    pub project: String,
    pub tool: String,
    pub text: String,
    pub at: Instant,
    tx: mpsc::Sender<bool>,
}

/// The prompts waiting on the island, oldest first.
pub static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());

/// The oldest waiting prompt: (id, project, tool, text, seconds left).
pub fn first() -> Option<(u64, String, String, String, u64)> {
    let a = ASKS.lock().unwrap();
    a.first().map(|x| (x.id, x.project.clone(), x.tool.clone(), x.text.clone(), WAIT_SECS.saturating_sub(x.at.elapsed().as_secs())))
}

/// The user's click on the island.
pub fn answer(id: u64, allow: bool) {
    let mut a = ASKS.lock().unwrap();
    if let Some(i) = a.iter().position(|x| x.id == id) {
        let _ = a.remove(i).tx.send(allow);
    }
}

// ---- the server, in Tepe ------------------------------------------------------

/// Serves the pipe; `notify` is called (on a worker thread) whenever the
/// waiting prompts change.
pub fn serve(notify: fn()) {
    std::thread::spawn(move || {
        let mut first = true;
        loop {
            let mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
            let h = unsafe { CreateNamedPipeW(PIPE, mode, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, None) };
            if h.is_invalid() {
                if first {
                    // the name is taken (another Tepe, or someone else): stay out
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            first = false;
            let ok = unsafe { ConnectNamedPipe(h, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            if !ok {
                unsafe {
                    let _ = CloseHandle(h);
                }
                continue;
            }
            let hv = h.0 as usize;
            std::thread::spawn(move || handle(HANDLE(hv as *mut _), notify));
        }
    });
}

fn handle(h: HANDLE, notify: fn()) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let req = read_line(h);
    let v: Value = serde_json::from_str(&req).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    ASKS.lock().unwrap().push(Ask { id, project: s("project"), tool: s("tool"), text: s("text"), at: Instant::now(), tx });
    notify();
    let got = rx.recv_timeout(Duration::from_secs(WAIT_SECS));
    // gone unanswered: it leaves the island too
    ASKS.lock().unwrap().retain(|x| x.id != id);
    let reply = match got {
        Ok(true) => "allow\n",
        Ok(false) => "deny\n",
        Err(_) => "none\n",
    };
    unsafe {
        let _ = WriteFile(h, Some(reply.as_bytes()), None, None);
        let _ = FlushFileBuffers(h);
        let _ = DisconnectNamedPipe(h);
        let _ = CloseHandle(h);
    }
    notify();
}

fn read_line(h: HANDLE) -> String {
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let mut n = 0u32;
        if unsafe { ReadFile(h, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
        if out.contains(&b'\n') || out.len() > 64 << 10 {
            break;
        }
    }
    let s = String::from_utf8_lossy(&out).to_string();
    s.split('\n').next().unwrap_or("").to_string()
}

// ---- the hook, run by Claude ------------------------------------------------

/// Whether the pipe is served by this very program (not one squatting its name).
fn server_is_us(h: HANDLE) -> bool {
    let mut pid = 0u32;
    if unsafe { GetNamedPipeServerProcessId(h, &mut pid) }.is_err() {
        return false;
    }
    let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return false };
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.is_ok();
    unsafe {
        let _ = CloseHandle(p);
    }
    let Ok(me) = std::env::current_exe() else { return false };
    ok && String::from_utf16_lossy(&buf[..n as usize]).eq_ignore_ascii_case(&me.display().to_string())
}

/// TEPE_HOOK_LOG=<file>: why the hook gave no answer.
fn dbg_log(what: &str) {
    if let Some(p) = std::env::var_os("TEPE_HOOK_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "permit: {what}");
        }
    }
}

/// Entry point for `tepe.exe permit`. Prints Claude's decision, or nothing.
pub fn run_permit() {
    let mut raw = String::new();
    let _ = std::io::stdin().take(16 << 20).read_to_string(&mut raw);
    let Ok(v) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else { return };
    let tool = v.get("tool_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if tool.is_empty() {
        return;
    }
    let cwd = v.get("cwd").and_then(|x| x.as_str()).unwrap_or("");
    let project = cwd.rsplit(['/', '\\']).find(|x| !x.is_empty()).unwrap_or(cwd).to_string();
    let text = crate::claude::tool_target(&tool, v.get("tool_input").unwrap_or(&Value::Null));
    let h = unsafe { CreateFileW(PIPE, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) };
    let Ok(h) = h else {
        dbg_log("no pipe");
        return;
    };
    if !server_is_us(h) {
        dbg_log("pipe served by another program");
        unsafe {
            let _ = CloseHandle(h);
        }
        return;
    }
    let req = json!({ "project": project, "tool": tool, "text": text }).to_string() + "\n";
    if unsafe { WriteFile(h, Some(req.as_bytes()), None, None) }.is_err() {
        return;
    }
    // the answer, or nothing once the wait is over
    let hv = h.0 as usize;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_line(HANDLE(hv as *mut _)));
    });
    let reply = rx.recv_timeout(Duration::from_secs(WAIT_SECS + 3)).unwrap_or_default();
    let decision = match reply.trim() {
        "allow" => json!({ "behavior": "allow" }),
        "deny" => json!({ "behavior": "deny", "message": "Tepe'den reddedildi" }),
        _ => return,
    };
    println!("{}", json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }));
}
