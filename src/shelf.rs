//! Raf: files dropped on the island wait here until you need them. Only the
//! paths are kept (in %APPDATA%\Tepe\raf.json); the files stay where they are.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL, SIZE, WPARAM};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, DROPEFFECT};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, IBindCtx, IDataObject, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Ole::{OleInitialize, IDropSource, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, SHCreateShellItemArrayFromIDLists,
    DragFinish, DragQueryFileW, FOLDERID_Downloads, IDataTransferManagerInterop, IShellItem, IShellItemImageFactory, SHCreateDataObject, SHCreateItemFromParsingName, SHDoDragDrop, SHGetKnownFolderPath,
    SHParseDisplayName, ShellExecuteW, HDROP, KF_FLAG_DEFAULT, SIIGBF_BIGGERSIZEOK, SIIGBF_CROPTOSQUARE,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::state::Cover;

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

/// Once, on the island's thread: files can be dropped on it and dragged
/// out of it, and new downloads start arriving on the shelf.
pub fn init(h: HWND) {
    unsafe {
        let _ = OleInitialize(None);
        windows::Win32::UI::Shell::DragAcceptFiles(h, true);
        // a real drop target, so the island hears a drag arrive (and opens)
        // before anything is dropped; WM_DROPFILES stays as a fallback
        let t: IDropTarget = Target { h: h.0 as isize, ok: std::cell::Cell::new(false) }.into();
        let _ = RegisterDragDrop(h, &t);
    }
    watch_downloads();
}

/// Files dropped on the island, waiting for the window to take them.
pub static DROPPED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[windows::core::implement(IDropTarget)]
struct Target {
    h: isize,
    /// the drag carries files
    ok: std::cell::Cell<bool>,
}

fn hdrop_format() -> FORMATETC {
    FORMATETC { cfFormat: 15 /* CF_HDROP */, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

impl Target {
    fn post(&self, what: usize) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(HWND(self.h as *mut _)), crate::state::WM_APP_DRAG, WPARAM(what), LPARAM(0));
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: windows::core::Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let ok = data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&hdrop_format()) } == windows::Win32::Foundation::S_OK);
        self.ok.set(ok);
        unsafe {
            *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
        if ok {
            self.post(1);
        }
        Ok(())
    }
    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            *effect = if self.ok.get() { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        if self.ok.replace(false) {
            self.post(0);
        }
        Ok(())
    }
    fn Drop(&self, data: windows::core::Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.ok.set(false);
        let mut files = Vec::new();
        if let Some(d) = data.as_ref() {
            unsafe {
                if let Ok(mut m) = d.GetData(&hdrop_format()) {
                    let drop = HDROP(m.u.hGlobal.0);
                    let n = DragQueryFileW(drop, u32::MAX, None);
                    for i in 0..n {
                        let len = DragQueryFileW(drop, i, None) as usize;
                        let mut buf = vec![0u16; len + 1];
                        DragQueryFileW(drop, i, Some(&mut buf));
                        files.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                    }
                    ReleaseStgMedium(&mut m);
                }
            }
        }
        unsafe {
            *effect = if files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY };
        }
        DROPPED.lock().unwrap().extend(files);
        self.post(2);
        Ok(())
    }
}

// ---------------------------------------------------------------- drag out

/// Drags these files out of the island, like dragging them from Explorer.
/// Returns once they are dropped somewhere (true) or the drag is cancelled.
pub fn drag_out(h: HWND, paths: &[PathBuf], mv: bool) -> bool {
    let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
    for p in paths.iter().filter(|p| p.exists()) {
        let mut pidl = std::ptr::null_mut();
        if unsafe { SHParseDisplayName(&HSTRING::from(p.as_os_str()), None::<&IBindCtx>, &mut pidl, 0, None) }.is_ok() && !pidl.is_null() {
            pidls.push(pidl);
        }
    }
    if pidls.is_empty() {
        return false;
    }
    let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const ITEMIDLIST).collect();
    let done = unsafe {
        // the files as Explorer itself hands them out (a shell item array's
        // data object: file names, shell IDs and all), so a folder takes them
        let data = SHCreateShellItemArrayFromIDLists(&list)
            .and_then(|a| a.BindToHandler::<_, IDataObject>(None::<&IBindCtx>, &BHID_DataObject))
            .or_else(|_| SHCreateDataObject::<_, IDataObject>(None, Some(&list), None::<&IDataObject>));
        match data {
            Ok(data) => {
                let fx = if mv { DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK } else { DROPEFFECT_COPY | DROPEFFECT_LINK };
                SHDoDragDrop(Some(h), &data, None::<&IDropSource>, fx).is_ok_and(|e| e != DROPEFFECT_NONE)
            }
            Err(_) => false,
        }
    };
    for p in pidls {
        unsafe { CoTaskMemFree(Some(p as *const _)) };
    }
    // moved away: they are no longer here to keep
    if mv {
        let mut v = all();
        let n = v.len();
        v.retain(|p| !(paths.contains(p) && !p.exists()));
        if v.len() != n {
            save(&v);
        }
    }
    done
}

// ---------------------------------------------------------------- thumbnails

type Thumbs = HashMap<PathBuf, Option<Arc<Cover>>>;
static THUMBS: Mutex<Option<Thumbs>> = Mutex::new(None);

/// A picture of the file: the photo itself for images and videos, its icon
/// otherwise. Loaded in the background; None until it is ready.
pub fn thumb(p: &Path) -> Option<Arc<Cover>> {
    let mut g = THUMBS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(p) {
        return v.clone();
    }
    m.insert(p.to_path_buf(), None);
    let p = p.to_path_buf();
    std::thread::spawn(move || {
        let c = load_thumb(&p, 128).map(Arc::new);
        if c.is_some() {
            if let Some(m) = THUMBS.lock().unwrap().as_mut() {
                m.insert(p, c);
            }
            crate::state::post(crate::state::WM_APP_UPDATE);
        }
    });
    None
}

fn load_thumb(p: &Path, n: i32) -> Option<Cover> {
    if !p.exists() {
        return None;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None::<&IBindCtx>).ok()?;
        let fac: IShellItemImageFactory = item.cast().ok()?;
        let bmp = fac.GetImage(SIZE { cx: n, cy: n }, SIIGBF_CROPTOSQUARE | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut buf = vec![0u32; (w.max(0) * h.max(0)) as usize];
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let dc = GetDC(None);
        let rows = GetDIBits(dc, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bmp.into());
        if rows == 0 || w <= 0 || h <= 0 {
            return None;
        }
        // photos come without alpha: make them opaque
        if buf.iter().all(|p| p >> 24 == 0) {
            for p in &mut buf {
                *p |= 0xFF00_0000;
            }
        }
        let s = w.max(h) as usize;
        let (ox, oy) = ((s - w as usize) / 2, (s - h as usize) / 2);
        let mut px = vec![0u32; s * s];
        for y in 0..h as usize {
            px[(y + oy) * s + ox..(y + oy) * s + ox + w as usize].copy_from_slice(&buf[y * w as usize..(y + 1) * w as usize]);
        }
        Some(Cover { n: s, px, accent: 0x7FB8FF })
    }
}

// ---------------------------------------------------------------- share

thread_local! {
    static SHARE_HOOK: std::cell::RefCell<Option<(windows::ApplicationModel::DataTransfer::DataTransferManager, i64)>> = const { std::cell::RefCell::new(None) };
}

/// Opens Windows' share window for these files: Quick Share (Samsung and
/// other phones nearby), Bağlantılı Telefon, mail and the rest.
pub fn share(h: HWND, paths: &[PathBuf]) -> bool {
    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows_collections::IIterable;
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
    let paths: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    if paths.is_empty() {
        return false;
    }
    // the share window asks for the files once it is open
    let items = move |paths: &[PathBuf]| -> Vec<Option<IStorageItem>> {
        paths
            .iter()
            .filter_map(|p| {
                let s = HSTRING::from(p.as_os_str());
                if p.is_dir() {
                    StorageFolder::GetFolderFromPathAsync(&s).ok()?.join().ok()?.cast().ok()
                } else {
                    StorageFile::GetFileFromPathAsync(&s).ok()?.join().ok()?.cast().ok()
                }
            })
            .map(Some)
            .collect()
    };
    let title = HSTRING::from(if paths.len() == 1 { name(&paths[0]) } else { format!("{} dosya", paths.len()) });
    let run = || -> windows::core::Result<()> {
        let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
        // the island never takes focus, and Windows only opens the share
        // window for one that can: a tiny see-through window under it does
        let h = anchor(h);
        let mgr: DataTransferManager = unsafe { interop.GetForWindow(h)? };
        SHARE_HOOK.with(|k| {
            if let Some((m, t)) = k.borrow_mut().take() {
                let _ = m.RemoveDataRequested(t);
            }
        });
        let token = mgr.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            let data = args.ok()?.Request()?.Data()?;
            data.Properties()?.SetTitle(&title)?;
            data.SetStorageItems(&IIterable::<IStorageItem>::from(items(&paths)), true)?;
            Ok(())
        }))?;
        SHARE_HOOK.with(|k| *k.borrow_mut() = Some((mgr, token)));
        unsafe { interop.ShowShareUIForWindow(h) }
    };
    run().is_ok()
}

/// A 1×1, nearly invisible window under the island that can take focus, for
/// the share window to open from. Made once and moved each time.
fn anchor(near: HWND) -> HWND {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GetWindowRect, RegisterClassW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOSIZE, SW_SHOW, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    unsafe extern "system" fn proc(h: HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    thread_local! {
        static ANCHOR: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }
    unsafe {
        let mut h = HWND(ANCHOR.with(|a| a.get()) as *mut _);
        if h.0.is_null() {
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("TepeShareAnchor"), ..Default::default() };
            RegisterClassW(&wc);
            h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("TepeShareAnchor"), w!("Tepe"), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None).unwrap_or_default();
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA);
            ANCHOR.with(|a| a.set(h.0 as isize));
        }
        // the middle of the island's screen, so the share window opens clear of it
        let mut r = RECT::default();
        let _ = GetWindowRect(near, &mut r);
        let mon = MonitorFromWindow(near, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let y = if GetMonitorInfoW(mon, &mut mi).as_bool() { (mi.rcWork.top + mi.rcWork.bottom) / 2 } else { r.bottom + 300 };
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), (r.left + r.right) / 2, y, 0, 0, SWP_NOSIZE);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        h
    }
}

// ---------------------------------------------------------------- selection

static SELECTED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The selected files, in shelf order (ones no longer on the shelf drop out).
pub fn selected() -> Vec<PathBuf> {
    let all = all();
    let mut sel = SELECTED.lock().unwrap();
    sel.retain(|p| all.contains(p));
    all.into_iter().filter(|p| sel.contains(p)).collect()
}

pub fn is_selected(p: &Path) -> bool {
    SELECTED.lock().unwrap().iter().any(|x| x == p)
}

/// Selects the i-th file, or lets it go if it was selected.
pub fn toggle_select(i: usize) {
    let Some(p) = all().get(i).cloned() else { return };
    let mut sel = SELECTED.lock().unwrap();
    if let Some(k) = sel.iter().position(|x| *x == p) {
        sel.remove(k);
    } else {
        sel.push(p);
    }
}

/// Picks exactly these (by place on the shelf), as a box drawn over them does.
pub fn set_selected(ix: &[usize]) {
    let all = all();
    *SELECTED.lock().unwrap() = ix.iter().filter_map(|i| all.get(*i).cloned()).collect();
}

pub fn select_all() {
    *SELECTED.lock().unwrap() = all();
}

pub fn select_none() {
    SELECTED.lock().unwrap().clear();
}

/// Takes the selected files off the shelf (the files themselves stay).
pub fn remove_selected() {
    let sel = selected();
    let mut v = all();
    v.retain(|p| !sel.contains(p));
    select_none();
    save(&v);
}

/// What the buttons act on: the selection, or every file when none is.
pub fn targets() -> Vec<PathBuf> {
    let s = selected();
    if s.is_empty() {
        all()
    } else {
        s
    }
}

// ---------------------------------------------------------------- move / copy

/// Asks for a folder with Windows' own folder picker.
fn pick_folder(h: HWND, title: &str, ok: &str) -> Option<IShellItem> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS};
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = dlg.GetOptions().ok()?;
        dlg.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dlg.SetTitle(&HSTRING::from(crate::i18n::t(title).as_ref()));
        let _ = dlg.SetOkButtonLabel(&HSTRING::from(crate::i18n::t(ok).as_ref()));
        dlg.Show(Some(anchor(h))).ok()?;
        dlg.GetResult().ok()
    }
}

fn item_path(it: &IShellItem) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::SIGDN_FILESYSPATH;
    unsafe {
        let s = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const _));
        out.map(PathBuf::from)
    }
}

/// Moves (or copies) these files into a folder the user picks, with
/// Explorer's own progress, "replace?" questions and undo. Files that moved
/// keep their place on the shelf at the new address. Returns the folder.
pub fn transfer(h: HWND, paths: &[PathBuf], mv: bool) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{FileOperation, IFileOperation, IFileOperationProgressSink, FOF_ALLOWUNDO, FOF_NOCONFIRMMKDIR};
    let paths: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    if paths.is_empty() {
        return None;
    }
    let (title, ok) = if mv { ("Nereye taşınsın?", "Buraya taşı") } else { ("Nereye kopyalansın?", "Buraya kopyala") };
    let dest = pick_folder(h, title, ok)?;
    let dir = item_path(&dest)?;
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).ok()?;
        let _ = op.SetOwnerWindow(anchor(h));
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR).ok()?;
        for p in &paths {
            let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None::<&IBindCtx>) else { continue };
            let _ = if mv {
                op.MoveItem(&it, &dest, PCWSTR::null(), None::<&IFileOperationProgressSink>)
            } else {
                op.CopyItem(&it, &dest, PCWSTR::null(), None::<&IFileOperationProgressSink>)
            };
        }
        let _ = op.PerformOperations();
    }
    if mv {
        // the shelf follows the files to their new folder
        let mut v = all();
        for p in v.iter_mut() {
            if paths.contains(p) && !p.exists() {
                let n = dir.join(p.file_name().unwrap_or_default());
                if n.exists() {
                    *p = n;
                }
            }
        }
        select_none();
        save(&v);
    }
    Some(dir)
}

// ---------------------------------------------------------------- downloads

static ARRIVED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether new downloads (and files from the phone) go on the shelf.
pub fn auto() -> bool {
    crate::state::reg_dword(crate::state::KEY, w!("ShelfDownloads")).unwrap_or(1) != 0
}

pub fn set_auto(on: bool) {
    crate::state::set_reg_dword(crate::state::KEY, w!("ShelfDownloads"), on as u32);
}

/// Files that just arrived on their own, for the "Rafa geldi" notice.
pub fn take_arrived() -> Vec<PathBuf> {
    std::mem::take(&mut *ARRIVED.lock().unwrap())
}

fn downloads_dir() -> Option<PathBuf> {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            if let Some(s) = s {
                return Some(PathBuf::from(s));
            }
        }
    }
    Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads"))
}

/// Still being written by a browser or another app.
fn partial(p: &Path) -> bool {
    let n = name(p).to_lowercase();
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    n.starts_with('.') || n.starts_with("~$") || matches!(ext.as_str(), "crdownload" | "part" | "partial" | "tmp" | "download" | "opdownload" | "!ut")
}

/// Watches the Downloads folder (where Quick Share and Bağlantılı Telefon
/// save what the phone sends, and where browsers save) and puts each new
/// file on the shelf once it is complete.
fn watch_downloads() {
    std::thread::spawn(|| {
        let Some(dir) = downloads_dir() else { return };
        let list = || -> Vec<PathBuf> { std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default() };
        let mut known: HashSet<PathBuf> = list().into_iter().collect();
        // a new file waits until its size stops changing
        let mut growing: HashMap<PathBuf, u64> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let on = auto();
            let mut got = Vec::new();
            for p in list() {
                if known.contains(&p) || partial(&p) {
                    continue;
                }
                let Ok(m) = std::fs::metadata(&p) else { continue };
                if !on || m.is_dir() {
                    known.insert(p);
                    continue;
                }
                let size = m.len();
                if size > 0 && growing.get(&p) == Some(&size) {
                    growing.remove(&p);
                    known.insert(p.clone());
                    got.push(p);
                } else {
                    growing.insert(p, size);
                }
            }
            growing.retain(|p, _| p.exists());
            if !got.is_empty() {
                add(&got);
                ARRIVED.lock().unwrap().extend(got);
            }
        }
    });
}
