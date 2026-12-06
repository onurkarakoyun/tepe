//! If Tepe ever crashes: Windows starts it again, and a short note about
//! where it happened is left in %LOCALAPPDATA%\Tepe\cokme.txt.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Recovery::{RegisterApplicationRestart, REGISTER_APPLICATION_RESTART_FLAGS};

static WROTE: AtomicBool = AtomicBool::new(false);

/// "user32.dll+0x246b2" for an address.
fn where_is(addr: usize) -> Option<String> {
    unsafe {
        let mut m = HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(addr as *const u16),
            &mut m,
        )
        .ok()?;
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(Some(m), &mut buf) as usize;
        let path = String::from_utf16_lossy(&buf[..n]);
        let name = path.rsplit('\\').next().unwrap_or("?").to_string();
        Some(format!("{name}+0x{:x}", addr - m.0 as usize))
    }
}

unsafe extern "system" fn on_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    let rec = &*(*info).ExceptionRecord;
    // only real crashes, and only the first one
    if rec.ExceptionCode != EXCEPTION_ACCESS_VIOLATION || WROTE.swap(true, Ordering::SeqCst) {
        return CONTINUE_SEARCH;
    }
    let ctx = &*(*info).ContextRecord;
    let mut note = format!(
        "Tepe çöktü: {:?} at {}\n",
        rec.ExceptionCode,
        where_is(rec.ExceptionAddress as usize).unwrap_or_default()
    );
    // return addresses on the stack that point into our own exe
    let me = GetModuleHandleW(None).map(|m| m.0 as usize).unwrap_or(0);
    let sp = ctx.Rsp as *const usize;
    for i in 0..1024 {
        let v = *sp.add(i);
        if let Some(w) = where_is(v) {
            if w.starts_with("tepe") || (me != 0 && v > me && v < me + 0x400000) {
                note.push_str(&format!("  {w}\n"));
            }
        }
    }
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        let dir = std::path::PathBuf::from(dir).join("Tepe");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::File::create(dir.join("cokme.txt")) {
            let _ = f.write_all(note.as_bytes());
        }
    }
    CONTINUE_SEARCH
}

pub fn install() {
    unsafe {
        // restarted by Windows after a crash (once it has run for a minute)
        let _ = RegisterApplicationRestart(PCWSTR::null(), REGISTER_APPLICATION_RESTART_FLAGS(0));
        let _ = AddVectoredExceptionHandler(1, Some(on_exception));
    }
}
