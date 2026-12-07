//! Game library: the games Steam and Epic have installed, launched through
//! their own launchers. Read once when the list is first opened.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::state;

#[derive(Clone)]
pub struct Game {
    pub name: String,
    /// "Steam" or "Epic"
    pub store: &'static str,
    pub url: String,
}

/// None until the first scan has finished.
pub static GAMES: Mutex<Option<Vec<Game>>> = Mutex::new(None);

pub fn scan() {
    std::thread::spawn(|| {
        let mut list = steam();
        list.extend(epic());
        list.sort_by_key(|g| g.name.to_lowercase());
        list.dedup_by(|a, b| a.name == b.name);
        *GAMES.lock().unwrap() = Some(list);
        state::post(state::WM_APP_UPDATE);
    });
}

pub fn launch(i: usize) {
    let url = GAMES.lock().unwrap().as_ref().and_then(|g| g.get(i)).map(|g| g.url.clone());
    if let Some(u) = url {
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(u), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

fn reg_str(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

/// The quoted values of every `"key" "value"` line with this key (Valve's KeyValues format).
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let want = format!("\"{key}\"");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix(&want)?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(v.replace("\\\\", "\\"))
        })
        .collect()
}

fn steam() -> Vec<Game> {
    let Some(root) = reg_str(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath")) else { return Vec::new() };
    let root = PathBuf::from(root.replace('/', "\\"));
    let mut libs = vec![root.clone()];
    if let Ok(t) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
        for p in vdf_values(&t, "path") {
            let p = PathBuf::from(p);
            if !libs.contains(&p) {
                libs.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for lib in libs {
        let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
        for e in rd.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if !(f.starts_with("appmanifest_") && f.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let (Some(id), Some(name)) = (vdf_values(&t, "appid").into_iter().next(), vdf_values(&t, "name").into_iter().next()) else { continue };
            if is_tool(&name) || id == "228980" {
                continue;
            }
            out.push(Game { name, store: "Steam", url: format!("steam://rungameid/{id}") });
        }
    }
    out
}

fn is_tool(name: &str) -> bool {
    let n = name.to_lowercase();
    ["redistributable", "proton", "steamworks", "steam linux runtime", "dedicated server", "soundtrack", "sdk"].iter().any(|k| n.contains(k))
}

fn epic() -> Vec<Game> {
    let dir = Path::new("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        if e.path().extension().is_none_or(|x| x != "item") {
            continue;
        }
        let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let (name, ns, item, app) = (s("DisplayName"), s("CatalogNamespace"), s("CatalogItemId"), s("AppName"));
        if name.is_empty() || app.is_empty() || is_tool(&name) || v["bIsIncompleteInstall"].as_bool() == Some(true) {
            continue;
        }
        out.push(Game { name, store: "Epic", url: format!("com.epicgames.launcher://apps/{ns}%3A{item}%3A{app}?action=launch&silent=true") });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn vdf() {
        let t = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(super::vdf_values(t, "path"), vec!["D:\\SteamLibrary".to_string()]);
    }
}