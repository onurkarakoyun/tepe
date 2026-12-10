//! Updates from GitHub Releases: check the latest release, download its
//! tepe.exe and run it; the new exe's own installer (install.rs) closes this
//! one and takes its place, keeping every setting.
//!
//! The public API is tried first. While the repository is private it answers
//! 404; then the GitHub CLI (`gh`), if it is installed and signed in, is used.

use std::sync::Mutex;
use std::time::Duration;

use crate::state;

const REPO: &str = "onurkarakoyun/tepe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    /// a newer version: its tag ("v0.7.3")
    Available(String),
    Downloading(String),
    Error(String),
}

pub static STATUS: Mutex<Status> = Mutex::new(Status::Idle);

#[derive(Clone)]
struct Release {
    tag: String,
    /// direct download link (public API), or None when gh has to fetch it
    url: Option<String>,
}

fn set(s: Status) {
    *STATUS.lock().unwrap() = s;
    state::post(state::WM_APP_UPDATE);
}

pub fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

/// "v0.10.2" -> (0, 10, 2)
fn parse(v: &str) -> (u32, u32, u32) {
    let mut p = v.trim_start_matches('v').split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// "v0.11.18" as one number (for the registry)
fn encode(tag: &str) -> u32 {
    let (a, b, c) = parse(tag);
    a << 20 | b << 10 | c
}

fn newer(tag: &str) -> bool {
    parse(tag) > parse(VERSION)
}

fn gh(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("gh")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn from_json(v: &serde_json::Value, direct: bool) -> Option<Release> {
    let tag = v["tag_name"].as_str()?.to_string();
    let url = v["assets"].as_array()?.iter().find(|a| a["name"] == "tepe.exe")?["browser_download_url"].as_str()?.to_string();
    Some(Release { tag, url: direct.then_some(url) })
}

fn latest() -> Result<Release, String> {
    let path = format!("/repos/{REPO}/releases/latest");
    let hdr = "Accept: application/vnd.github+json\r\n";
    match crate::http::request("GET", "api.github.com", &path, hdr, &[]) {
        Ok((200, body)) => {
            let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "GitHub yanıtı okunamadı".to_string())?;
            return from_json(&v, true).ok_or_else(|| "Son sürümde tepe.exe yok".to_string());
        }
        Ok((404, _)) => {}
        Ok((code, _)) => return Err(format!("GitHub {code} döndü")),
        Err(e) => return Err(e),
    }
    // private repository: ask the signed-in GitHub CLI
    let body = gh(&["api", &path]).ok_or_else(|| "Depo gizli; GitHub CLI (gh) kurulu ve giriş yapılmış olmalı".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "GitHub yanıtı okunamadı".to_string())?;
    from_json(&v, false).ok_or_else(|| "Son sürümde tepe.exe yok".to_string())
}

/// Looks for a newer version on a thread; `quiet` only tells when there is one.
pub fn check(quiet: bool) {
    if matches!(status(), Status::Checking | Status::Downloading(_)) {
        return;
    }
    // a quiet check that fails keeps a Güncelle button already shown
    let before = status();
    set(Status::Checking);
    std::thread::spawn(move || match latest() {
        Ok(r) if newer(&r.tag) => {
            let tag = r.tag.clone();
            set(Status::Available(tag.clone()));
            // said once per version, not at every start
            let code = encode(&tag);
            let told = state::reg_dword(state::KEY, windows::core::w!("UpdateSeen")) == Some(code);
            state::set_reg_dword(state::KEY, windows::core::w!("UpdateSeen"), code);
            if quiet && !told {
                crate::tray::notify_with(state::overlay(), &format!("Tepe {tag} çıktı"), "Adanın üstündeki Güncelle'ye bas", crate::notifs::Icon::Update, Some("update:".into()));
            }
        }
        Ok(_) => set(Status::UpToDate),
        Err(e) => set(match before {
            Status::Available(t) if quiet => Status::Available(t),
            _ if quiet => Status::Idle,
            _ => Status::Error(e),
        }),
    });
}

/// Downloads the latest tepe.exe and runs it; this Tepe is then closed by it.
pub fn install() {
    if matches!(status(), Status::Checking | Status::Downloading(_)) {
        return;
    }
    std::thread::spawn(|| {
        let r = match latest() {
            Ok(r) => r,
            Err(e) => return set(Status::Error(e)),
        };
        set(Status::Downloading(r.tag.clone()));
        let dir = std::env::temp_dir().join("tepe-guncelleme");
        let _ = std::fs::remove_dir_all(&dir);
        if std::fs::create_dir_all(&dir).is_err() {
            return set(Status::Error("Geçici klasör açılamadı".into()));
        }
        let exe = dir.join("tepe.exe");
        let ok = match &r.url {
            Some(url) => download(url, &exe),
            None => gh(&["release", "download", &r.tag, "-R", REPO, "-p", "tepe.exe", "-D", &dir.to_string_lossy(), "--clobber"]).is_some(),
        };
        // a real exe is far bigger than an error page
        let size = std::fs::metadata(&exe).map(|m| m.len()).unwrap_or(0);
        if !ok || size < 200_000 {
            return set(Status::Error("İndirilemedi".into()));
        }
        if std::process::Command::new(&exe).current_dir(&dir).spawn().is_err() {
            return set(Status::Error("Yeni sürüm başlatılamadı".into()));
        }
        // the new exe closes this one; give it a moment before saying so
        std::thread::sleep(Duration::from_secs(20));
        set(Status::Error("Yeni sürüm açılmadı".into()));
    });
}

fn download(url: &str, to: &std::path::Path) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let Some((host, path)) = rest.split_once('/') else { return false };
    match crate::http::request_bytes("GET", host, &format!("/{path}"), "", &[]) {
        Ok((200, bytes)) => std::fs::write(to, bytes).is_ok(),
        _ => false,
    }
}

/// The first start after an update says so, so it's clear the update took.
fn announce_updated() {
    let now = encode(VERSION);
    let before = state::reg_dword(state::KEY, windows::core::w!("LastVersion"));
    if before == Some(now) {
        return;
    }
    state::set_reg_dword(state::KEY, windows::core::w!("LastVersion"), now);
    // versions before this one kept no LastVersion: saved settings mean Tepe ran
    // here before, so it's an update; a first install has none, and going back
    // a version isn't news
    let updated = match before {
        Some(b) => b < now,
        None => state::reg_dword(state::KEY, windows::core::w!("Style")).is_some(),
    };
    if updated {
        std::thread::spawn(|| {
            // let the tray icon come up first
            std::thread::sleep(Duration::from_secs(4));
            crate::tray::notify_with(
                state::overlay(),
                &format!("Tepe v{VERSION} kuruldu"),
                "Güncelleme tamam; ayarların yerinde",
                crate::notifs::Icon::Update,
                None,
            );
        });
    }
}

/// Checks a few seconds after start, then twice a day.
pub fn spawn() {
    announce_updated();
    // TEPE_FAKE_UPDATE=v9.9.9 shows the Güncelle button without a real release (testing)
    if let Ok(tag) = std::env::var("TEPE_FAKE_UPDATE") {
        return set(Status::Available(tag));
    }
    // a newer version found before: its button is there at once, before
    // the check below confirms it
    if let Some(seen) = state::reg_dword(state::KEY, windows::core::w!("UpdateSeen")) {
        if seen > encode(VERSION) {
            set(Status::Available(format!("v{}.{}.{}", seen >> 20, (seen >> 10) & 1023, seen & 1023)));
        }
    }
    std::thread::spawn(|| {
        // a few seconds: the window and the tray icon come up first
        std::thread::sleep(Duration::from_secs(5));
        loop {
            if !state::paused() {
                check(true);
            }
            if crate::http::offline() {
                // the check never got out: look again once the internet is back
                while crate::http::offline() {
                    std::thread::sleep(Duration::from_secs(30));
                }
                continue;
            }
            std::thread::sleep(Duration::from_secs(12 * 3600));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::parse("v0.10.0") > super::parse("0.9.9"));
        assert!(super::parse("v1.0.0") > super::parse("0.7.2"));
        assert_eq!(super::parse("v0.7.2"), (0, 7, 2));
    }
}
