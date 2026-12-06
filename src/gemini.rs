//! Gemini chat for the island. The API key is the user's own; it is kept in
//! HKCU encrypted with DPAPI, so only this Windows account can read it.

use std::ffi::c_void;
use std::sync::Mutex;

use serde_json::{json, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::{http, state};

const KEY: PCWSTR = w!("Software\\Seritbar");
const MODELS: [&str; 2] = ["gemini-flash-latest", "gemini-3.6-flash"];

#[derive(Clone, PartialEq)]
pub enum Status {
    Idle,
    Waiting,
    Error(String),
}

pub struct Chat {
    /// (from the user?, text)
    pub turns: Vec<(bool, String)>,
    pub status: Status,
}

pub static CHAT: Mutex<Chat> = Mutex::new(Chat { turns: Vec::new(), status: Status::Idle });

// ---- key storage ------------------------------------------------------------

fn blob(v: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: v.len() as u32, pbData: v.as_ptr() as *mut u8 }
}

pub fn set_key(k: &str) {
    let k = k.trim();
    unsafe {
        if k.is_empty() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, w!("GeminiKey"));
            return;
        }
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&blob(k.as_bytes()), w!("Seritbar"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok() {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                w!("GeminiKey"),
                REG_BINARY.0,
                Some(out.pbData as *const c_void),
                out.cbData,
            );
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        }
    }
}

pub fn get_key() -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, KEY, w!("GeminiKey"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            w!("GeminiKey"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&blob(&buf[..size as usize]), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let k = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).into_owned();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        (!k.is_empty()).then_some(k)
    }
}

pub fn has_key() -> bool {
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, KEY, w!("GeminiKey"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) == ERROR_SUCCESS
    }
}

// ---- chat -------------------------------------------------------------------

pub fn clear() {
    let mut c = CHAT.lock().unwrap();
    if c.status != Status::Waiting {
        c.turns.clear();
        c.status = Status::Idle;
    }
}

/// Gemini answers in Markdown; the island shows plain text.
fn plain(s: &str) -> String {
    let mut out = Vec::new();
    for line in s.lines() {
        let mut l = line.trim_end().replace("**", "").replace("__", "").replace('`', "");
        let t = l.trim_start();
        if let Some(h) = t.strip_prefix("### ").or(t.strip_prefix("## ")).or(t.strip_prefix("# ")) {
            l = h.to_string();
        } else if let Some(b) = t.strip_prefix("* ").or(t.strip_prefix("- ")) {
            l = format!("• {b}");
        }
        out.push(l);
    }
    let mut s = out.join("\n");
    while s.contains("\n\n\n") {
        s = s.replace("\n\n\n", "\n\n");
    }
    s.trim().to_string()
}

fn now_text() -> String {
    let t = unsafe { GetLocalTime() };
    let days = ["Pazar", "Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi"];
    format!(
        "{:02}.{:02}.{} {}, saat {:02}:{:02}",
        t.wDay,
        t.wMonth,
        t.wYear,
        days[t.wDayOfWeek as usize % 7],
        t.wHour,
        t.wMinute
    )
}

pub fn ask(q: &str) {
    let q = q.trim().to_string();
    if q.is_empty() {
        return;
    }
    let contents: Vec<Value> = {
        let mut c = CHAT.lock().unwrap();
        if c.status == Status::Waiting {
            return;
        }
        c.turns.push((true, q));
        c.status = Status::Waiting;
        let skip = c.turns.len().saturating_sub(12);
        c.turns
            .iter()
            .skip(skip)
            .map(|(user, t)| json!({"role": if *user { "user" } else { "model" }, "parts": [{"text": t}]}))
            .collect()
    };
    state::post(state::WM_APP_UPDATE);
    std::thread::spawn(move || {
        let r = call(contents);
        let mut c = CHAT.lock().unwrap();
        match r {
            Ok(a) => {
                c.turns.push((false, a));
                c.status = Status::Idle;
            }
            Err(e) => c.status = Status::Error(e),
        }
        drop(c);
        state::post(state::WM_APP_GEMINI);
    });
}

fn call(contents: Vec<Value>) -> Result<String, String> {
    let key = get_key().ok_or("Önce Ayarlar'dan Gemini API anahtarını ekle")?;
    let body = json!({
        "system_instruction": {"parts": [{"text": format!(
            "Sen Seritbar'ın içindeki kişisel asistansın; ekranın üstündeki küçük bir panelde görünüyorsun. \
             Kısa ve net cevap ver, gerekmedikçe birkaç cümleyi geçme. Kullanıcının dilinde yaz (genelde Türkçe). \
             Başlık ve tablo kullanma. Şu an: {}.", now_text())}]},
        "contents": contents,
    })
    .to_string();
    let headers = format!("Content-Type: application/json\r\nx-goog-api-key: {key}\r\n");
    let mut last = String::new();
    for model in MODELS {
        let path = format!("/v1beta/models/{model}:generateContent");
        let (status, resp) = http::request("POST", "generativelanguage.googleapis.com", &path, &headers, body.as_bytes())?;
        let v: Value = serde_json::from_str(&resp).unwrap_or(Value::Null);
        if status == 200 {
            let text: String = v["candidates"][0]["content"]["parts"]
                .as_array()
                .map(|ps| {
                    ps.iter()
                        .filter(|p| !p["thought"].as_bool().unwrap_or(false))
                        .filter_map(|p| p["text"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            if text.trim().is_empty() {
                return Err("Gemini boş cevap döndü".into());
            }
            return Ok(plain(&text));
        }
        let msg = v["error"]["message"].as_str().unwrap_or("").to_string();
        last = match status {
            400 if msg.contains("API key") => "API anahtarı geçersiz".into(),
            401 | 403 => "API anahtarı reddedildi".into(),
            429 => "Gemini kotası doldu, biraz sonra dene".into(),
            _ => format!("Gemini hatası ({status})"),
        };
        if status != 404 {
            break;
        }
    }
    Err(last)
}
