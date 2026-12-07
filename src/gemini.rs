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

use crate::state::KEY;
/// Tried in order: when one is busy, missing or slow, the next one answers.
const MODELS: [&str; 3] = ["gemini-3.5-flash", "gemini-flash-lite-latest", "gemini-flash-latest"];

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
        if CryptProtectData(&blob(k.as_bytes()), w!("Tepe"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok() {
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

fn history(c: &Chat) -> Vec<Value> {
    let skip = c.turns.len().saturating_sub(12);
    c.turns
        .iter()
        .skip(skip)
        .map(|(user, t)| json!({"role": if *user { "user" } else { "model" }, "parts": [{"text": t}]}))
        .collect()
}

/// A typed question.
pub fn ask(q: &str) {
    let q = q.trim().to_string();
    if q.is_empty() {
        return;
    }
    let contents = {
        let mut c = CHAT.lock().unwrap();
        if c.status == Status::Waiting {
            return;
        }
        c.turns.push((true, q));
        c.status = Status::Waiting;
        history(&c)
    };
    state::post(state::WM_APP_GEMINI);
    std::thread::spawn(move || {
        let r = call(contents, None).map(|t| plain(&t));
        finish(r.map(|a| (None, a)), false);
    });
}

/// A spoken question (WAV bytes). Gemini writes down what it heard and
/// answers; the answer is read aloud if that is turned on.
pub fn ask_audio(wav: Vec<u8>) {
    let mut contents = {
        let mut c = CHAT.lock().unwrap();
        if c.status == Status::Waiting {
            return;
        }
        c.status = Status::Waiting;
        history(&c)
    };
    state::post(state::WM_APP_GEMINI);
    contents.push(json!({"role": "user", "parts": [
        {"inline_data": {"mime_type": "audio/wav", "data": crate::voice::base64(&wav)}},
        {"text": "Bu kayıt kullanıcının sesli sorusu. 'soru' alanına duyduğunu aynen yaz, \
                  'cevap' alanına sesli okunacak kısa bir cevap ver (emoji, liste ve Markdown kullanma). \
                  Kayıtta anlaşılır bir soru yoksa soru alanını boş bırak."}
    ]}));
    let gen = json!({
        "responseMimeType": "application/json",
        "responseSchema": {
            "type": "OBJECT",
            "properties": {"soru": {"type": "STRING"}, "cevap": {"type": "STRING"}},
            "required": ["soru", "cevap"]
        }
    });
    std::thread::spawn(move || {
        let r = call(contents, Some(gen)).and_then(|t| {
            let v: Value = serde_json::from_str(t.trim()).map_err(|_| "Cevap anlaşılamadı".to_string())?;
            let q = v["soru"].as_str().unwrap_or("").trim().to_string();
            let a = plain(v["cevap"].as_str().unwrap_or(""));
            if q.is_empty() {
                return Err("Sesini anlayamadım, bir daha dener misin?".into());
            }
            Ok((Some(q), a))
        });
        finish(r, true);
    });
}

fn finish(r: Result<(Option<String>, String), String>, spoken: bool) {
    let mut c = CHAT.lock().unwrap();
    let mut say = None;
    match r {
        Ok((q, a)) => {
            if let Some(q) = q {
                c.turns.push((true, q));
            }
            if spoken && state::settings().speak {
                say = Some(a.clone());
            }
            c.turns.push((false, a));
            c.status = Status::Idle;
        }
        Err(e) => {
            if spoken && state::settings().speak {
                say = Some(e.clone());
            }
            c.status = Status::Error(e);
        }
    }
    drop(c);
    match say {
        Some(t) => crate::voice::speak(&t),
        None if spoken => crate::voice::stop_speaking(),
        None => {}
    }
    state::post(state::WM_APP_GEMINI);
}

fn call(contents: Vec<Value>, gen: Option<Value>) -> Result<String, String> {
    let key = get_key().ok_or("Önce Ayarlar'dan Gemini API anahtarını ekle")?;
    let mut body = json!({
        "system_instruction": {"parts": [{"text": format!(
            "Senin adın Nova; Tepe uygulamasının içindeki kişisel asistansın ve ekranın üstündeki küçük bir panelde iki parlayan gözle görünüyorsun. \
             Kısa ve net cevap ver, gerekmedikçe birkaç cümleyi geçme. Kullanıcının dilinde yaz (genelde Türkçe). \
             Başlık ve tablo kullanma. Şu an: {}.{}", now_text(), if crate::i18n::en() { " Always answer in English." } else { "" })}]},
        "contents": contents,
    });
    if let Some(g) = gen {
        body["generationConfig"] = g;
    }
    let body = body.to_string();
    let headers = format!("Content-Type: application/json\r\nx-goog-api-key: {key}\r\n");
    let mut last = String::new();
    for model in MODELS {
        let path = format!("/v1beta/models/{model}:generateContent");
        let (status, resp) = match http::request("POST", "generativelanguage.googleapis.com", &path, &headers, body.as_bytes()) {
            Ok(r) => r,
            Err(e) => {
                // a timeout on a busy model: try the next one
                last = e;
                continue;
            }
        };
        let v: Value = serde_json::from_str(&resp).unwrap_or(Value::Null);
        if status == 200 {
            add_usage(v["usageMetadata"]["totalTokenCount"].as_u64().unwrap_or(0));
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
            return Ok(text);
        }
        let msg = v["error"]["message"].as_str().unwrap_or("").to_string();
        last = match status {
            400 if msg.contains("API key") => "API anahtarı geçersiz".into(),
            401 | 403 => "API anahtarı reddedildi".into(),
            429 => "Gemini kotası doldu, biraz sonra dene".into(),
            500 | 503 | 504 => "Gemini şu an çok yoğun, birazdan tekrar dene".into(),
            _ => format!("Gemini hatası ({status})"),
        };
        if !matches!(status, 404 | 500 | 503 | 504) {
            break;
        }
    }
    Err(last)
}
// ---- AI actions on copied text --------------------------------------------------

/// (button, instruction)
pub const ACTIONS: [(&str, &str); 6] = [
    ("Çevir", "Aşağıdaki metni çevir: Türkçeyse İngilizceye, başka bir dildeyse Türkçeye. Yalnızca çeviriyi yaz."),
    ("Özetle", "Aşağıdaki metni Türkçe olarak en fazla üç cümleyle özetle. Yalnızca özeti yaz."),
    ("Düzelt", "Aşağıdaki metnin yazım, noktalama ve dil bilgisi hatalarını düzelt; dilini, anlamını ve biçimini koru. Yalnızca düzeltilmiş metni yaz."),
    ("Resmî yap", "Aşağıdaki metni aynı dilde, kibar ve resmî bir üslupla yeniden yaz. Yalnızca yeni metni yaz."),
    ("Kısalt", "Aşağıdaki metni anlamını koruyarak aynı dilde yaklaşık yarı uzunluğa indir. Yalnızca yeni metni yaz."),
    ("Açıkla", "Aşağıdaki metni (kod, terim ya da paragraf olabilir) Türkçe, sade ve kısa açıkla."),
];

pub struct Job {
    pub action: usize,
    pub status: Status,
    pub out: String,
}

pub static JOB: Mutex<Option<Job>> = Mutex::new(None);

/// Runs one of ACTIONS on the text; the answer is copied to the clipboard.
pub fn transform(action: usize, text: String) {
    let text = text.trim().to_string();
    if text.is_empty() || action >= ACTIONS.len() {
        return;
    }
    {
        let mut j = JOB.lock().unwrap();
        if j.as_ref().is_some_and(|j| j.status == Status::Waiting) {
            return;
        }
        *j = Some(Job { action, status: Status::Waiting, out: String::new() });
    }
    state::post(state::WM_APP_GEMINI);
    std::thread::spawn(move || {
        let src: String = text.chars().take(12_000).collect();
        let contents = vec![json!({"role": "user", "parts": [{"text": format!("{}\n\n---\n{}", crate::i18n::t(ACTIONS[action].1), src)}]})];
        let r = call(contents, None).map(|t| plain(&t));
        let mut j = JOB.lock().unwrap();
        let Some(job) = j.as_mut() else { return };
        match r {
            Ok(out) => {
                let h = state::overlay();
                crate::extras::copy(h, &out);
                crate::tray::balloon(h, &format!("{} · panoya kopyalandı", ACTIONS[action].0), &out.chars().take(120).collect::<String>());
                job.out = out;
                job.status = Status::Idle;
            }
            Err(e) => job.status = Status::Error(e),
        }
        drop(j);
        state::post(state::WM_APP_GEMINI);
    });
}

// ---- usage --------------------------------------------------------------------------

fn reg_dword(name: PCWSTR) -> u32 {
    let mut v = 0u32;
    let mut n = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut n));
    }
    v
}

fn set_dword(name: PCWSTR, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_DWORD.0, Some(&v as *const u32 as *const c_void), 4);
    }
}

/// Today's Gemini requests and tokens: (requests, tokens). Kept across restarts.
pub fn usage() -> (u32, u32) {
    if reg_dword(w!("AiDay")) as i64 != crate::extras::today().0 {
        return (0, 0);
    }
    (reg_dword(w!("AiReq")), reg_dword(w!("AiTok")))
}

fn add_usage(tokens: u64) {
    let today = crate::extras::today().0 as u32;
    let (req, tok) = if reg_dword(w!("AiDay")) == today { (reg_dword(w!("AiReq")), reg_dword(w!("AiTok"))) } else { (0, 0) };
    set_dword(w!("AiDay"), today);
    set_dword(w!("AiReq"), req + 1);
    set_dword(w!("AiTok"), tok.saturating_add(tokens as u32));
}