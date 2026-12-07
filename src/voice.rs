//! Nova's ears and voice.
//!
//! - Ask by voice: the island's mic button or Ctrl+Alt+Space records one
//!   question (it stops by itself when you go quiet) and sends the audio to
//!   Gemini, which hears Turkish fine.
//! - Optional wake word: Windows' offline speech recognizer listens only for
//!   "Nova"; nothing leaves the PC until the name is heard.
//! - Answers are read aloud with a Windows voice (Turkish "Tolga" if present).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows_collections::IIterable;
use windows::Foundation::TypedEventHandler;
use windows::Globalization::Language;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::MediaPlayer;
use windows::Media::SpeechRecognition::*;
use windows::Media::SpeechSynthesis::SpeechSynthesizer;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::{gemini, state};

#[derive(Clone, Copy, PartialEq)]
pub enum VState {
    Idle,
    /// recording; 0..1 loudness for the island to show
    Listening(f32),
    Sending,
    Speaking,
}

pub static VSTATE: Mutex<VState> = Mutex::new(VState::Idle);
/// the wake word recognizer could not start on this PC
pub static WAKE_BROKEN: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<Sender<Cmd>> = OnceLock::new();

enum Cmd {
    Listen,
    Speak(String),
    StopSpeaking,
}

fn set(v: VState) {
    *VSTATE.lock().unwrap() = v;
    state::post(state::WM_APP_VOICE);
}

pub fn state() -> VState {
    *VSTATE.lock().unwrap()
}

pub fn listen() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Listen);
    }
}

pub fn speak(text: &str) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Speak(text.to_string()));
    }
}

pub fn stop_speaking() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::StopSpeaking);
    }
}

pub fn spawn() {
    let (tx, rx) = channel();
    let _ = TX.set(tx.clone());
    std::thread::spawn(move || run(rx, tx));
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>) {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let mut wake: Option<SpeechRecognizer> = None;
    let mut player: Option<MediaPlayer> = None;
    loop {
        // the wake word runs only when wanted, and never during games
        let want = state::settings().wake && !state::paused() && !WAKE_BROKEN.load(Ordering::Relaxed);
        if want && wake.is_none() {
            match start_wake(tx.clone()) {
                Some(r) => wake = Some(r),
                None => {
                    WAKE_BROKEN.store(true, Ordering::Relaxed);
                    state::post(state::WM_APP_VOICE);
                }
            }
        } else if !want {
            if let Some(r) = wake.take() {
                if let Ok(s) = r.ContinuousRecognitionSession() {
                    let _ = s.StopAsync().and_then(|a| a.join());
                }
            }
        }
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Cmd::Listen) => {
                if !matches!(state(), VState::Idle | VState::Speaking) {
                    continue;
                }
                if let Some(p) = player.take() {
                    let _ = p.Pause();
                }
                // drop extra triggers that queued up meanwhile
                while let Ok(Cmd::Listen) = rx.try_recv() {}
                match record() {
                    Some(wav) => {
                        set(VState::Sending);
                        gemini::ask_audio(wav);
                    }
                    None => set(VState::Idle),
                }
            }
            Ok(Cmd::Speak(text)) => {
                if let Some(p) = player.take() {
                    let _ = p.Pause();
                }
                player = say(&text);
                if player.is_some() {
                    set(VState::Speaking);
                } else if state() != VState::Idle {
                    set(VState::Idle);
                }
            }
            Ok(Cmd::StopSpeaking) => {
                if let Some(p) = player.take() {
                    let _ = p.Pause();
                }
                if state() == VState::Speaking {
                    set(VState::Idle);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // notice when the voice finished
                if let Some(p) = &player {
                    let playing = p
                        .PlaybackSession()
                        .and_then(|s| s.PlaybackState())
                        .is_ok_and(|s| s == windows::Media::Playback::MediaPlaybackState::Playing
                            || s == windows::Media::Playback::MediaPlaybackState::Opening
                            || s == windows::Media::Playback::MediaPlaybackState::Buffering);
                    if !playing {
                        player = None;
                        if state() == VState::Speaking {
                            set(VState::Idle);
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

// ---- wake word --------------------------------------------------------------

fn start_wake(tx: Sender<Cmd>) -> Option<SpeechRecognizer> {
    let lang = Language::CreateLanguage(&HSTRING::from("en-US")).ok()?;
    let rec = SpeechRecognizer::Create(&lang).ok()?;
    let words: Vec<HSTRING> = ["nova", "hey nova", "okay nova", "hi nova"].iter().map(|s| HSTRING::from(*s)).collect();
    let list = SpeechRecognitionListConstraint::Create(&IIterable::<HSTRING>::from(words)).ok()?;
    rec.Constraints().ok()?.Append(&list).ok()?;
    let compiled = rec.CompileConstraintsAsync().ok()?.join().ok()?;
    if compiled.Status().ok()? != SpeechRecognitionResultStatus::Success {
        return None;
    }
    let session = rec.ContinuousRecognitionSession().ok()?;
    session
        .ResultGenerated(&TypedEventHandler::new(
            move |_, args: windows::core::Ref<SpeechContinuousRecognitionResultGeneratedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let r = a.Result()?;
                    let conf = r.Confidence()?;
                    if conf == SpeechRecognitionConfidence::High || conf == SpeechRecognitionConfidence::Medium {
                        let _ = tx.send(Cmd::Listen);
                    }
                }
                Ok(())
            },
        ))
        .ok()?;
    session.StartAsync().ok()?.join().ok()?;
    Some(rec)
}

// ---- recording --------------------------------------------------------------

const RATE: u32 = 16000;
const WHDR_DONE: u32 = 1;

/// Records one spoken question. Starts right away, stops after a short
/// silence once you spoke, gives up if nothing is said.
fn record() -> Option<Vec<u8>> {
    unsafe {
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut h = HWAVEIN::default();
        if waveInOpen(Some(&mut h), WAVE_MAPPER, &fmt, None, None, CALLBACK_NULL) != 0 {
            return None;
        }
        // 100 ms buffers
        let n = (RATE / 10) as usize;
        let mut bufs: Vec<Vec<i16>> = (0..4).map(|_| vec![0i16; n]).collect();
        let mut hdrs: Vec<WAVEHDR> = bufs
            .iter_mut()
            .map(|b| WAVEHDR { lpData: windows::core::PSTR(b.as_mut_ptr() as *mut u8), dwBufferLength: (n * 2) as u32, ..Default::default() })
            .collect();
        let hs = std::mem::size_of::<WAVEHDR>() as u32;
        for hd in hdrs.iter_mut() {
            waveInPrepareHeader(h, hd, hs);
            waveInAddBuffer(h, hd, hs);
        }
        waveInStart(h);
        set(VState::Listening(0.0));

        let mut pcm: Vec<i16> = Vec::new();
        let start = Instant::now();
        let mut floor = 0f32;
        let mut floor_n = 0;
        let mut spoke = false;
        let mut quiet = 0u32;
        let mut done = false;
        while !done {
            for i in 0..hdrs.len() {
                if hdrs[i].dwFlags & WHDR_DONE == 0 {
                    continue;
                }
                let got = hdrs[i].dwBytesRecorded as usize / 2;
                let chunk = &bufs[i][..got];
                let rms = (chunk.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / got.max(1) as f32).sqrt();
                pcm.extend_from_slice(chunk);
                // learn the room's noise for the first 300 ms
                if floor_n < 3 {
                    floor = (floor * floor_n as f32 + rms) / (floor_n + 1) as f32;
                    floor_n += 1;
                }
                let thr = (floor * 2.8).max(450.0);
                if rms > thr {
                    spoke = true;
                    quiet = 0;
                } else if spoke {
                    quiet += 1;
                }
                set(VState::Listening((rms / 6000.0).min(1.0)));
                let secs = start.elapsed().as_secs_f32();
                if (spoke && quiet >= 11) || secs > 14.0 || (!spoke && secs > 6.0) {
                    done = true;
                }
                hdrs[i].dwFlags &= !WHDR_DONE;
                waveInAddBuffer(h, &mut hdrs[i], hs);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        waveInReset(h);
        for hd in hdrs.iter_mut() {
            waveInUnprepareHeader(h, hd, hs);
        }
        waveInClose(h);
        if !spoke {
            return None;
        }
        Some(wav(&pcm))
    }
}

fn wav(pcm: &[i16]) -> Vec<u8> {
    let data = pcm.len() as u32 * 2;
    let mut o = Vec::with_capacity(44 + data as usize);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + data).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&RATE.to_le_bytes());
    o.extend_from_slice(&(RATE * 2).to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        o.extend_from_slice(&s.to_le_bytes());
    }
    o
}

pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

// ---- speaking ---------------------------------------------------------------

/// Turkish voice if installed, else the system default.
fn say(text: &str) -> Option<MediaPlayer> {
    let synth = SpeechSynthesizer::new().ok()?;
    if let Ok(all) = SpeechSynthesizer::AllVoices() {
        if let Some(v) = all.into_iter().find(|v| v.Language().is_ok_and(|l| l.to_string().starts_with(if crate::i18n::en() { "en" } else { "tr" }))) {
            let _ = synth.SetVoice(&v);
        }
    }
    // emoji and bullets read badly
    let clean: String = text.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace() || ".,;:!?'\"%-()".contains(*c)).collect();
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(clean)).ok()?.join().ok()?;
    let player = MediaPlayer::new().ok()?;
    // keep it out of the media controls, or we would show it as a song
    let _ = player.CommandManager().and_then(|c| c.SetIsEnabled(false));
    let ct = stream.ContentType().ok()?;
    let src = MediaSource::CreateFromStream(&stream, &ct).ok()?;
    player.SetSource(&src).ok()?;
    player.Play().ok()?;
    std::thread::sleep(Duration::from_millis(300));
    Some(player)
}
