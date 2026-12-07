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

enum Op {
    Master(f32),
    App(f32),
    Nudge(bool, f32),
    Mute,
    Refresh,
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
                        let same = matches!((&op, &next), (Op::Master(_), Op::Master(_)) | (Op::App(_), Op::App(_)) | (_, Op::Refresh));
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
            if op.is_none() && (!WANT.load(Ordering::Relaxed) || state::paused()) {
                continue;
            }
            let Some(dev) = device() else { continue };
            let ep: Option<IAudioEndpointVolume> = dev.Activate(CLSCTX_ALL, None).ok();
            let token = state::STATE.lock().unwrap().media.as_ref().map(|m| token(&m.app)).unwrap_or_default();
            let vols = app_volumes(&dev, &token);
            match op {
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
                _ => {}
            }
            let new = Levels {
                master: ep.as_ref().and_then(|e| e.GetMasterVolumeLevelScalar().ok()).unwrap_or(0.0),
                muted: ep.as_ref().and_then(|e| e.GetMute().ok()).is_some_and(|b| b.as_bool()),
                app: vols.first().and_then(|s| s.GetMasterVolume().ok()),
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
