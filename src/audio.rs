//! Volume: the PC's speakers and the app playing the current song.
//! COM work runs on its own thread; the UI only reads the cached levels.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::state;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub master: f32,
    pub muted: bool,
    /// None when the song's app has no audio session we can find
    pub app: Option<f32>,
}

pub static LEVELS: Mutex<Levels> = Mutex::new(Levels { master: 0.0, muted: false, app: None });
/// Polled once a second only while someone looks at the sliders.
pub static WANT: AtomicBool = AtomicBool::new(false);

/// One app in the volume mixer (all of its sessions together).
#[derive(Clone, PartialEq)]
pub struct AppVol {
    pub stem: String,
    pub name: String,
    pub vol: f32,
    pub muted: bool,
}

pub static MIXER: Mutex<Vec<AppVol>> = Mutex::new(Vec::new());
/// The mixer is open: list every app's sessions too.
pub static WANT_MIX: AtomicBool = AtomicBool::new(false);

enum Op {
    Master(f32),
    App(f32),
    Nudge(bool, f32),
    Mute,
    Refresh,
    Session(String, f32),
    SessionMute(String),
    SessionNudge(String, f32),
}

static TX: OnceLock<Mutex<Sender<Op>>> = OnceLock::new();

fn send(op: Op) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap().send(op);
    }
}

pub fn set_master(v: f32) {
    send(Op::Master(v));
}
pub fn set_app(v: f32) {
    send(Op::App(v));
}
/// Scroll: the song's app if we can, otherwise the speakers.
pub fn nudge(app: bool, d: f32) {
    send(Op::Nudge(app, d));
}
pub fn toggle_mute() {
    send(Op::Mute);
}
pub fn refresh() {
    send(Op::Refresh);
}
/// Volume of one app in the mixer, by its exe name.
pub fn set_session(stem: &str, v: f32) {
    send(Op::Session(stem.to_string(), v));
}
/// Scroll on an app in Tepe's taskbar: its volume up or down.
pub fn nudge_session(stem: &str, d: f32) {
    send(Op::SessionNudge(stem.to_string(), d));
}
pub fn toggle_session_mute(stem: &str) {
    send(Op::SessionMute(stem.to_string()));
}

pub fn spawn() {
    let (tx, rx) = channel::<Op>();
    let _ = TX.set(Mutex::new(tx));
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut carry: Option<Op> = None;
        loop {
            let got = match carry.take() {
                Some(op) => Ok(op),
                None => rx.recv_timeout(Duration::from_secs(1)),
            };
            let op = match got {
                Ok(mut op) => {
                    // a dragged knob sends many: only the latest matters
                    while let Ok(next) = rx.try_recv() {
                        let same = match (&op, &next) {
                            (Op::Session(a, _), Op::Session(b, _)) => a == b,
                            (Op::Master(_), Op::Master(_)) | (Op::App(_), Op::App(_)) | (_, Op::Refresh) => true,
                            _ => false,
                        };
                        if !same {
                            carry = Some(next);
                            break;
                        }
                        if !matches!(next, Op::Refresh) {
                            op = next;
                        }
                    }
                    Some(op)
                }
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mix = WANT_MIX.load(Ordering::Relaxed);
            if op.is_none() && (!(WANT.load(Ordering::Relaxed) || mix) || state::paused()) {
                continue;
            }
            let Some(dev) = device() else { continue };
            let ep: Option<IAudioEndpointVolume> = dev.Activate(CLSCTX_ALL, None).ok();
            let token = state::STATE.lock().unwrap().media.as_ref().map(|m| token(&m.app)).unwrap_or_default();
            let vols = app_volumes(&dev, &token);
            let spot = token == "spotify" && spotify::available();
            if spot {
                spotify::want();
            }
            match op {
                Some(Op::App(v)) if spot => spotify::set(v),
                Some(Op::Nudge(true, d)) if spot && spotify::get().is_some() => {
                    spotify::set(spotify::get().unwrap_or(0.0) + d)
                }
                Some(Op::Master(v)) => {
                    if let Some(ep) = &ep {
                        let _ = ep.SetMute(false, std::ptr::null());
                        let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    }
                }
                Some(Op::App(v)) => {
                    for s in &vols {
                        let _ = s.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null());
                    }
                }
                Some(Op::Nudge(app, d)) => {
                    if app && !vols.is_empty() {
                        let cur = vols[0].GetMasterVolume().unwrap_or(1.0);
                        for s in &vols {
                            let _ = s.SetMasterVolume((cur + d).clamp(0.0, 1.0), std::ptr::null());
                        }
                    } else if let Some(ep) = &ep {
                        let cur = ep.GetMasterVolumeLevelScalar().unwrap_or(0.5);
                        let _ = ep.SetMasterVolumeLevelScalar((cur + d).clamp(0.0, 1.0), std::ptr::null());
                    }
                }
                Some(Op::Mute) => {
                    if let Some(ep) = &ep {
                        let m = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                        let _ = ep.SetMute(!m, std::ptr::null());
                    }
                }
                Some(Op::Session(stem, v)) => {
                    for (s, _) in sessions(&dev).into_iter().filter(|(_, n)| *n == stem) {
                        let _ = s.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null());
                        let _ = s.SetMute(false, std::ptr::null());
                    }
                }
                Some(Op::SessionNudge(stem, d)) => {
                    let all: Vec<_> = sessions(&dev).into_iter().filter(|(_, n)| *n == stem).collect();
                    let cur = all.first().and_then(|(s, _)| s.GetMasterVolume().ok()).unwrap_or(1.0);
                    for (s, _) in all {
                        let _ = s.SetMasterVolume((cur + d).clamp(0.0, 1.0), std::ptr::null());
                    }
                }
                Some(Op::SessionMute(stem)) => {
                    let all: Vec<_> = sessions(&dev).into_iter().filter(|(_, n)| *n == stem).collect();
                    let m = all.first().and_then(|(s, _)| s.GetMute().ok()).is_some_and(|b| b.as_bool());
                    for (s, _) in all {
                        let _ = s.SetMute(!m, std::ptr::null());
                    }
                }
                _ => {}
            }
            if mix {
                let mut list: Vec<AppVol> = Vec::new();
                for (s, stem) in sessions(&dev) {
                    if list.iter().any(|a| a.stem == stem) {
                        continue;
                    }
                    let vol = s.GetMasterVolume().unwrap_or(1.0);
                    let muted = s.GetMute().is_ok_and(|b| b.as_bool());
                    list.push(AppVol { name: pretty(&stem), stem, vol, muted });
                }
                list.sort_by(|a, b| (a.stem == "system").cmp(&(b.stem == "system")).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                let mut m = MIXER.lock().unwrap();
                if *m != list {
                    *m = list;
                    state::post(state::WM_APP_AUDIO);
                }
            }
            let new = Levels {
                master: ep.as_ref().and_then(|e| e.GetMasterVolumeLevelScalar().ok()).unwrap_or(0.0),
                muted: ep.as_ref().and_then(|e| e.GetMute().ok()).is_some_and(|b| b.as_bool()),
                app: if spot { spotify::get() } else { None }.or_else(|| vols.first().and_then(|s| s.GetMasterVolume().ok())),
            };
            let changed = {
                let mut l = LEVELS.lock().unwrap();
                let c = *l != new;
                *l = new;
                c
            };
            if changed {
                state::post(state::WM_APP_AUDIO);
            }
        }
    });
}

unsafe fn device() -> Option<IMMDevice> {
    let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    e.GetDefaultAudioEndpoint(eRender, eConsole).ok()
}

/// A short, lowercase name to find the player's process by
/// ("Spotify.exe" → spotify, "MSEdge" → msedge, Store ids → app name).
fn token(aumid: &str) -> String {
    let a = aumid.to_lowercase();
    for k in ["spotify", "msedge", "chrome", "firefox", "opera", "brave", "vlc", "deezer", "itunes", "applemusic", "vivaldi"] {
        if a.contains(k) {
            return k.into();
        }
    }
    if a.contains("308046b0af4a39cb") {
        return "firefox".into();
    }
    let a = a.split('!').next().unwrap_or("");
    let a = a.rsplit('\\').next().unwrap_or(a).trim_end_matches(".exe");
    let a = a.split('_').next().unwrap_or(a);
    a.rsplit('.').next().unwrap_or(a).to_string()
}

unsafe fn exe_stem(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 520];
    let mut n = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
    let _ = CloseHandle(h);
    if !ok {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
    let file = path.rsplit('\\').next().unwrap_or(&path);
    Some(file.trim_end_matches(".exe").to_string())
}

/// Every audio session of the song's app (browsers have several).
unsafe fn app_volumes(dev: &IMMDevice, token: &str) -> Vec<ISimpleAudioVolume> {
    let mut out = Vec::new();
    if token.len() < 3 {
        return out;
    }
    let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
    let Ok(en) = mgr.GetSessionEnumerator() else { return out };
    let n = en.GetCount().unwrap_or(0);
    for i in 0..n {
        let Ok(ctl) = en.GetSession(i) else { continue };
        let Ok(c2) = ctl.cast::<IAudioSessionControl2>() else { continue };
        let Ok(pid) = c2.GetProcessId() else { continue };
        let Some(stem) = exe_stem(pid) else { continue };
        if stem.contains(token) || (stem.len() >= 4 && token.contains(&stem)) {
            if let Ok(v) = ctl.cast::<ISimpleAudioVolume>() {
                out.push(v);
            }
        }
    }
    out
}

/// Every active audio session with its app's exe name ("system" for Windows sounds).
unsafe fn sessions(dev: &IMMDevice) -> Vec<(ISimpleAudioVolume, String)> {
    let mut out = Vec::new();
    let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
    let Ok(en) = mgr.GetSessionEnumerator() else { return out };
    for i in 0..en.GetCount().unwrap_or(0) {
        let Ok(ctl) = en.GetSession(i) else { continue };
        if ctl.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
            continue;
        }
        let Ok(c2) = ctl.cast::<IAudioSessionControl2>() else { continue };
        let stem = if c2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
            "system".to_string()
        } else {
            let Ok(pid) = c2.GetProcessId() else { continue };
            match exe_stem(pid) {
                Some(s) => s,
                None => continue,
            }
        };
        if let Ok(v) = ctl.cast::<ISimpleAudioVolume>() {
            out.push((v, stem));
        }
    }
    out
}

/// "msedge" → "Edge", "spotify" → "Spotify".
fn pretty(stem: &str) -> String {
    match stem {
        "system" => "Sistem sesleri".into(),
        "msedge" | "msedgewebview2" => "Edge".into(),
        "chrome" => "Chrome".into(),
        "firefox" => "Firefox".into(),
        "discord" => "Discord".into(),
        "steamwebhelper" | "steam" => "Steam".into(),
        "ms-teams" | "teams" => "Teams".into(),
        "vlc" => "VLC".into(),
        "obs64" => "OBS".into(),
        s => {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// Spotify keeps its own volume (the slider in its window) apart from the
/// Windows mixer. Its command line tool (shipped with the Store app) sets that
/// one even while the window is hidden or minimized; the level is read from the
/// slider itself (UI Automation) while the window shows. A hidden Spotify's
/// slider reads stale, but then only the island can change it: the level last
/// set stays. Slow calls, so all of it runs on its own thread.
mod spotify {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GW_OWNER};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    struct S {
        /// last known level and when it was read or set
        level: Option<(f32, Instant)>,
        /// a level waiting to be sent
        pending: Option<f32>,
        /// when the island last showed the slider
        wanted: Option<Instant>,
        started: bool,
    }

    static S: Mutex<S> = Mutex::new(S { level: None, pending: None, wanted: None, started: false });
    static WAKE: Condvar = Condvar::new();

    fn cli() -> Option<PathBuf> {
        let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft").join("WindowsApps").join("spotify_cli.exe");
        // an app execution alias: only its own entry can be looked at
        std::fs::symlink_metadata(&p).is_ok().then_some(p)
    }

    pub fn available() -> bool {
        static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *HAS.get_or_init(|| cli().is_some())
    }

    fn run(args: &[&str]) -> Option<String> {
        let mut child = Command::new(cli()?)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .ok()?;
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(st)) if st.success() => break,
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let mut out = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
        Some(out)
    }

    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }

    /// Spotify's main window: titled, unowned, of a spotify.exe process.
    unsafe fn window() -> Option<HWND> {
        let mut all: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        all.into_iter().find(|&h| {
            if GetWindowTextLengthW(h) == 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return false;
            }
            // its helper windows ("GDI+ Window", IME) have titles too
            let mut class = [0u16; 64];
            let n = GetClassNameW(h, &mut class) as usize;
            if !String::from_utf16_lossy(&class[..n]).starts_with("Chrome_WidgetWin") {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            super::exe_stem(pid).is_some_and(|s| s == "spotify")
        })
    }

    #[derive(Default)]
    struct Uia {
        uia: Option<IUIAutomation>,
        knob: Option<IUIAutomationRangeValuePattern>,
    }

    impl Uia {
        /// Spotify's volume slider (0..1), found once and kept while it lives.
        unsafe fn knob(&mut self, w: HWND) -> Option<IUIAutomationRangeValuePattern> {
            if let Some(k) = &self.knob {
                if k.CurrentValue().is_ok() {
                    return Some(k.clone());
                }
                self.knob = None;
            }
            if self.uia.is_none() {
                self.uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
            }
            let uia = self.uia.as_ref()?;
            let root = uia.ElementFromHandle(w).ok()?;
            let cond = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SliderControlTypeId.0)).ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            for i in 0..all.Length().unwrap_or(0) {
                let Ok(e) = all.GetElement(i) else { continue };
                let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) else { continue };
                if p.CurrentMinimum().ok() == Some(0.0) && p.CurrentMaximum().ok() == Some(1.0) {
                    self.knob = Some(p.clone());
                    return Some(p);
                }
            }
            None
        }

        /// Spotify's own level. `known`: a level is already held, so a hidden
        /// window's stale slider is not asked.
        unsafe fn read(&mut self, known: bool) -> Option<f32> {
            let w = window()?;
            if known && (IsIconic(w).as_bool() || !IsWindowVisible(w).as_bool()) {
                return None;
            }
            self.knob(w)?.CurrentValue().ok().map(|v| (v as f32).clamp(0.0, 1.0))
        }
    }

    fn start() {
        let mut s = S.lock().unwrap();
        if s.started {
            return;
        }
        s.started = true;
        std::thread::spawn(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut uia = Uia::default();
            loop {
                let (pending, known) = {
                    let mut s = S.lock().unwrap();
                    loop {
                        let fresh = s.level.is_some_and(|l| l.1.elapsed() < Duration::from_secs(2));
                        let wanted = s.wanted.is_some_and(|w| w.elapsed() < Duration::from_secs(3));
                        if s.pending.is_some() || (wanted && !fresh) {
                            break;
                        }
                        s = WAKE.wait_timeout(s, Duration::from_millis(500)).unwrap().0;
                    }
                    (s.pending.take(), s.level.is_some())
                };
                if let Some(v) = pending {
                    // Spotify's slider follows a moment later: hold reads off
                    let _ = run(&["volume", &format!("{v:.2}")]);
                    S.lock().unwrap().level = Some((v, Instant::now() + Duration::from_secs(2)));
                } else if let Some(v) = uia.read(known) {
                    {
                        let mut s = S.lock().unwrap();
                        // a drag that arrived meanwhile wins over the old reading
                        if s.pending.is_none() {
                            let changed = s.level.is_none_or(|l| (l.0 - v).abs() > 0.005);
                            s.level = Some((v, Instant::now()));
                            if changed {
                                crate::state::post(crate::state::WM_APP_AUDIO);
                            }
                        }
                    }
                } else {
                    // hidden window (the level stays) or no slider found yet
                    let mut s = S.lock().unwrap();
                    match &mut s.level {
                        Some(l) => l.1 = Instant::now(),
                        None => {
                            drop(s);
                            std::thread::sleep(Duration::from_secs(3));
                        }
                    }
                }
            }
        });
    }

    /// The island shows Spotify's slider: keep the level fresh.
    pub fn want() {
        start();
        S.lock().unwrap().wanted = Some(Instant::now());
        WAKE.notify_one();
    }

    #[test]
    #[ignore]
    fn live() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        println!("cli {:?} level {:?}", cli(), unsafe { Uia::default().read(false) });
    }

    pub fn get() -> Option<f32> {
        S.lock().unwrap().level.map(|l| l.0)
    }

    pub fn set(v: f32) {
        start();
        let v = v.clamp(0.0, 1.0);
        let mut s = S.lock().unwrap();
        s.pending = Some(v);
        s.level = Some((v, Instant::now() + Duration::from_secs(2)));
        drop(s);
        WAKE.notify_one();
    }
}
