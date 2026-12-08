//! Raf: files dropped on the island wait here until you need them. Only the
//! paths are kept (in %APPDATA%\Tepe\raf.json); the files stay where they are.

use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, ShellExecuteW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const KEEP: usize = 24;

fn path() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("Tepe");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("raf.json"))
}

/// The files on the shelf, newest first.
pub fn all() -> Vec<PathBuf> {
    let Some(s) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    serde_json::from_str::<Vec<String>>(&s).unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

fn save(v: &[PathBuf]) {
    let a: Vec<String> = v.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    if let Some(p) = path() {
        let _ = std::fs::write(p, serde_json::to_string_pretty(&a).unwrap_or_default());
    }
    crate::state::post(crate::state::WM_APP_UPDATE);
}

pub fn add(paths: &[PathBuf]) {
    let mut v = all();
    for p in paths.iter().rev() {
        v.retain(|x| x != p);
        v.insert(0, p.clone());
    }
    v.truncate(KEEP);
    save(&v);
}

pub fn remove(i: usize) {
    let mut v = all();
    if i < v.len() {
        v.remove(i);
        save(&v);
    }
}

pub fn clear() {
    save(&[]);
}

fn shell(verb: PCWSTR, file: &str, args: Option<&str>) {
    let f = HSTRING::from(file);
    let a = args.map(HSTRING::from);
    unsafe {
        ShellExecuteW(None, verb, &f, a.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Opens the i-th file with its app (or shows it in its folder if it is gone).
pub fn open(i: usize) {
    let Some(p) = all().get(i).cloned() else { return };
    if p.exists() {
        shell(w!("open"), &p.to_string_lossy(), None);
    } else if let Some(dir) = p.parent().filter(|d| d.exists()) {
        shell(w!("open"), &dir.to_string_lossy(), None);
    }
}

/// Shows the i-th file selected in Explorer.
pub fn reveal(i: usize) {
    let Some(p) = all().get(i).cloned() else { return };
    shell(w!("open"), "explorer.exe", Some(&format!("/select,\"{}\"", p.to_string_lossy())));
}

/// WM_DROPFILES: the paths dropped on the window.
pub fn dropped(drop: HDROP) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        DragFinish(drop);
    }
    out
}

pub fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// A Segoe Fluent glyph for the kind of file.
pub fn glyph(p: &Path) -> &'static str {
    if p.is_dir() {
        return "\u{E8B7}";
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "svg" => "\u{EB9F}",
        "mp4" | "mov" | "mkv" | "avi" | "webm" => "\u{E714}",
        "mp3" | "wav" | "flac" | "m4a" | "ogg" => "\u{E8D6}",
        "zip" | "rar" | "7z" | "tar" | "gz" => "\u{F012}",
        "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" | "odt" => "\u{E8A5}",
        "xls" | "xlsx" | "csv" => "\u{E80A}",
        "exe" | "msi" | "lnk" => "\u{ECAA}",
        _ => "\u{E7C3}",
    }
}

/// The file's size, short ("2,4 MB"), or "Klasör" / "Bulunamadı".
pub fn size(p: &Path) -> String {
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => "Klasör".into(),
        Ok(m) => {
            let b = m.len() as f64;
            if b >= 1e9 {
                format!("{:.1} GB", b / 1e9)
            } else if b >= 1e6 {
                format!("{:.1} MB", b / 1e6)
            } else {
                format!("{:.0} KB", (b / 1e3).max(1.0))
            }
        }
        Err(_) => "Bulunamadı".into(),
    }
}

pub fn accept(h: HWND) {
    unsafe {
        windows::Win32::UI::Shell::DragAcceptFiles(h, true);
    }
}
