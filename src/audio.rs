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
        let mut spot = spotify::Spot::default();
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
            let is_spot = token == "spotify";
            match op {
                Some(Op::Master(v)) => {
                    if let Some(ep) = &ep {
                        let _ = ep.SetMute(false, std::ptr::null());
                        let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    }
                }
                Some(Op::App(v)) if is_spot && spot.set(v) => {}
                Some(Op::Nudge(true, d)) if is_spot && spot.get().is_some_and(|cur| spot.set(cur + d)) => {}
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
                app: if is_spot { spot.get() } else { None }.or_else(|| vols.first().and_then(|s| s.GetMasterVolume().ok())),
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
/// Spotify keeps its own volume next to the mixer's: the island's music
/// slider drives that one (through UI Automation), so the two always agree.
mod spotify {
    use std::time::{Duration, Instant};
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, GW_OWNER};

    #[derive(Default)]
    pub struct Spot {
        uia: Option<IUIAutomation>,
        knob: Option<IUIAutomationRangeValuePattern>,
        tried: Option<Instant>,
    }

    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }

    unsafe fn window() -> Option<HWND> {
        let mut all: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        all.into_iter().find(|&h| {
            if GetWindowTextLengthW(h) == 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            super::exe_stem(pid).is_some_and(|s| s == "spotify")
        })
    }

    impl Spot {
        /// Spotify's own volume slider (0..1), found once and kept.
        unsafe fn knob(&mut self) -> Option<IUIAutomationRangeValuePattern> {
            if let Some(k) = &self.knob {
                if k.CurrentValue().is_ok() {
                    return Some(k.clone());
                }
                self.knob = None;
            }
            // Spotify builds its accessibility tree on the first ask: look again later
            if self.tried.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                return None;
            }
            self.tried = Some(Instant::now());
            if self.uia.is_none() {
                self.uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
            }
            let uia = self.uia.as_ref()?;
            let root = uia.ElementFromHandle(window()?).ok()?;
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

        pub unsafe fn get(&mut self) -> Option<f32> {
            self.knob()?.CurrentValue().ok().map(|v| v as f32)
        }

        /// false when Spotify's slider can't be reached (use the mixer instead)
        pub unsafe fn set(&mut self, v: f32) -> bool {
            self.knob().is_some_and(|k| k.SetValue(v.clamp(0.0, 1.0) as f64).is_ok())
        }
    }
}
