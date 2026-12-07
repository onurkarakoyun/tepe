//! One-file install: run tepe.exe from anywhere (Downloads, a USB stick) and
//! it copies itself to %LOCALAPPDATA%\Programs\Tepe, adds Desktop and Start
//! menu shortcuts, and starts from there. Running a newer copy updates it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::state;

pub fn install_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Tepe"))
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// True when this copy handed over to the installed one and should exit.
pub fn self_install() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(dir) = install_dir() else { return false };
    let dest = dir.join("tepe.exe");
    let lower = exe.to_string_lossy().to_lowercase();
    // already installed, a developer build, or asked not to
    if same(&exe, &dest) || lower.contains("\\target\\") || std::env::var_os("TEPE_NO_INSTALL").is_some() {
        return false;
    }
    unsafe {
        // an older Tepe is running: ask it to close first
        if let Ok(old) = FindWindowW(w!("TepeWindow"), w!("Tepe")) {
            let _ = PostMessageW(Some(old), state::WM_APP_QUIT, WPARAM(0), LPARAM(0));
            let t = Instant::now();
            while IsWindow(Some(old)).as_bool() && t.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100));
            }
            // versions before this one don't know that message
            if IsWindow(Some(old)).as_bool() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(old, Some(&mut pid));
                if let Ok(p) = windows::Win32::System::Threading::OpenProcess(windows::Win32::System::Threading::PROCESS_TERMINATE, false, pid) {
                    let _ = windows::Win32::System::Threading::TerminateProcess(p, 0);
                    let _ = CloseHandle(p);
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut ok = false;
    for _ in 0..20 {
        if std::fs::copy(&exe, &dest).is_ok() {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if !ok {
        return false;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for folder in [FOLDERID_Desktop, FOLDERID_Programs] {
            if let Some(f) = known_folder(&folder) {
                let _ = shortcut(&dest, &f.join("Tepe.lnk"));
            }
        }
        CoUninitialize();
    }
    std::process::Command::new(&dest).current_dir(&dir).spawn().is_ok()
}

unsafe fn known_folder(id: &GUID) -> Option<PathBuf> {
    let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s.map(PathBuf::from)
}

unsafe fn shortcut(target: &Path, lnk: &Path) -> windows::core::Result<()> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    link.SetPath(&HSTRING::from(target.as_os_str()))?;
    if let Some(d) = target.parent() {
        link.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?;
    }
    link.SetDescription(w!("Tepe: ekranın tepesinde kişisel asistan Nova"))?;
    let pf: IPersistFile = link.cast()?;
    pf.Save(PCWSTR(HSTRING::from(lnk.as_os_str()).as_ptr()), true)
}
