//! Now-playing info and album art from Windows' media session API
//! (Spotify, browsers, ...). Runs on its own thread; WinRT events only wake it.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Imaging::*;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Props,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::state::{self, Cover, Media};

#[derive(Clone, Copy)]
pub enum Cmd {
    Refresh,
    Rehook,
    Toggle,
    Next,
    Prev,
    /// jump to this position (100 ns ticks)
    Seek(i64),
}

pub fn spawn() -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    let tx2 = tx.clone();
    std::thread::spawn(move || {
        let _ = run(rx, tx2);
    });
    tx
}

/// Which track the current cover belongs to, and how often we tried.
struct CoverState {
    key: String,
    ok: bool,
    tries: u8,
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let mgr = Manager::RequestAsync()?.join()?;

    let t = tx.clone();
    mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Cmd::Rehook);
        Ok(())
    }))?;
    let t = tx.clone();
    mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Cmd::Refresh);
        Ok(())
    }))?;

    let mut hooked: Vec<(Session, i64, i64)> = Vec::new();
    let mut cs = CoverState { key: String::new(), ok: false, tries: 0 };
    rehook(&mgr, &tx, &mut hooked);
    refresh(&mgr, &mut cs);

    loop {
        // the timeout is only a safety net for missed events
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Cmd::Rehook) => {
                rehook(&mgr, &tx, &mut hooked);
                refresh(&mgr, &mut cs);
            }
            Ok(Cmd::Refresh) | Err(RecvTimeoutError::Timeout) => refresh(&mgr, &mut cs),
            Ok(cmd) => {
                if let Some(s) = pick(&mgr) {
                    let op = match cmd {
                        Cmd::Toggle => s.TryTogglePlayPauseAsync(),
                        Cmd::Next => s.TrySkipNextAsync(),
                        Cmd::Seek(p) => s.TryChangePlaybackPositionAsync(p),
                        _ => s.TrySkipPreviousAsync(),
                    };
                    if let Ok(op) = op {
                        let _ = op.join();
                    }
                    if matches!(cmd, Cmd::Seek(_)) {
                        std::thread::sleep(Duration::from_millis(150));
                        refresh(&mgr, &mut cs);
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

fn rehook(mgr: &Manager, tx: &Sender<Cmd>, hooked: &mut Vec<(Session, i64, i64)>) {
    for (s, a, b) in hooked.drain(..) {
        let _ = s.RemoveMediaPropertiesChanged(a);
        let _ = s.RemovePlaybackInfoChanged(b);
    }
    let Ok(sessions) = mgr.GetSessions() else { return };
    for s in sessions {
        let t = tx.clone();
        let a = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = t.send(Cmd::Refresh);
            Ok(())
        }));
        let t = tx.clone();
        let b = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = t.send(Cmd::Refresh);
            Ok(())
        }));
        if let (Ok(a), Ok(b)) = (a, b) {
            hooked.push((s, a, b));
        }
    }
}

fn is_playing(s: &Session) -> bool {
    s.GetPlaybackInfo()
        .and_then(|i| i.PlaybackStatus())
        .is_ok_and(|st| st == Status::Playing)
}

/// The session that is playing right now, otherwise Windows' current one.
fn pick(mgr: &Manager) -> Option<Session> {
    if let Ok(sessions) = mgr.GetSessions() {
        if let Some(s) = sessions.into_iter().find(is_playing) {
            return Some(s);
        }
    }
    mgr.GetCurrentSession().ok()
}

fn refresh(mgr: &Manager, cs: &mut CoverState) {
    let found = pick(mgr).and_then(|s| {
        let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let title = p.Title().ok()?.to_string_lossy();
        if title.trim().is_empty() {
            return None;
        }
        let artist = p.Artist().map(|a| a.to_string_lossy()).unwrap_or_default();
        let (mut pos, mut end, mut updated) = (0, 0, 0);
        if let Ok(t) = s.GetTimelineProperties() {
            pos = t.Position().map(|v| v.Duration).unwrap_or(0);
            end = t.EndTime().map(|v| v.Duration).unwrap_or(0);
            updated = t.LastUpdatedTime().map(|v| v.UniversalTime).unwrap_or(0);
        }
        let app = s.SourceAppUserModelId().map(|a| a.to_string_lossy()).unwrap_or_default();
        Some((Media { title, artist, playing: is_playing(&s), pos, end, updated, app }, p))
    });

    match found {
        None => {
            if !cs.key.is_empty() {
                cs.key.clear();
                state::set_cover(None);
            }
            state::set_media(None);
        }
        Some((m, props)) => {
            let key = format!("{}\u{1}{}", m.title, m.artist);
            if key != cs.key {
                cs.key = key;
                cs.ok = false;
                cs.tries = 0;
                state::set_cover(None);
            }
            // apps often publish the artwork a moment after the title
            if !cs.ok && cs.tries < 6 {
                cs.tries += 1;
                if let Some(c) = load_cover(&props) {
                    cs.ok = true;
                    state::set_cover(Some(Arc::new(c)));
                }
            }
            state::set_media(Some(m));
        }
    }
}

/// Covers are kept as sharp as they come, up to this size: Müzik shows the
/// art a few hundred pixels wide, and a small copy stretched up looks blocky.
const COVER_PX: u32 = 512;

fn load_cover(p: &Props) -> Option<Cover> {
    let stream = p.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let stream: IRandomAccessStream = stream.cast().ok()?;
    let dec = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    let (w, h) = (dec.PixelWidth().ok()?, dec.PixelHeight().ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    // scale the short side to COVER_PX, then crop the center square
    let side = w.min(h) as u64;
    // never blown up: a small thumbnail stays its own size
    let n = (side as u32).clamp(96, COVER_PX);
    let (sw, sh) = ((w as u64 * n as u64 / side) as u32, (h as u64 * n as u64 / side) as u32);
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(sw.max(n)).ok()?;
    t.SetScaledHeight(sh.max(n)).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    t.SetBounds(BitmapBounds { X: (sw.max(n) - n) / 2, Y: (sh.max(n) - n) / 2, Width: n, Height: n }).ok()?;
    let data = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &t,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .ok()?
        .join()
        .ok()?
        .DetachPixelData()
        .ok()?;
    let n = n as usize;
    if data.len() < n * n * 4 {
        return None;
    }
    let px: Vec<u32> = data.chunks_exact(4).take(n * n).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let accent = accent_of(&px);
    Some(Cover { n, px, accent })
}

/// A vivid, readable color taken from the artwork (saturated pixels count more).
fn accent_of(px: &[u32]) -> u32 {
    let (mut r, mut g, mut b, mut wsum) = (0f32, 0f32, 0f32, 0f32);
    for &p in px.iter().step_by(3) {
        let (pr, pg, pb) = (((p >> 16) & 255) as f32, ((p >> 8) & 255) as f32, (p & 255) as f32);
        let mx = pr.max(pg).max(pb);
        let mn = pr.min(pg).min(pb);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let wgt = sat * sat * (mx / 255.0) + 0.01;
        r += pr * wgt;
        g += pg * wgt;
        b += pb * wgt;
        wsum += wgt;
    }
    let (mut r, mut g, mut b) = (r / wsum, g / wsum, b / wsum);
    // push saturation up a little, then brighten so it shows on black
    let mean = (r + g + b) / 3.0;
    r = mean + (r - mean) * 1.4;
    g = mean + (g - mean) * 1.4;
    b = mean + (b - mean) * 1.4;
    let mx = r.max(g).max(b).max(1.0);
    let k = 235.0 / mx;
    let c = |v: f32| ((v * k).clamp(60.0, 255.0)) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}
