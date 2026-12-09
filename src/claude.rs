//! Claude Code status, fed by Claude Code hooks.
//!
//! Each hook runs `tepe.exe hook` asynchronously: that short-lived
//! process reads the event JSON from stdin, keeps only the few fields the
//! island needs, and hands them to the running Tepe via WM_COPYDATA.
//! Nothing is ever written back to Claude Code, so it is never blocked or
//! influenced.

use std::ffi::c_void;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MAGIC: usize = 0x5EB1_C1A0;

#[derive(Clone, Copy, PartialEq)]
pub enum CState {
    Idle,
    Working,
    Permission,
    Done,
}

#[derive(Clone)]
pub struct Session {
    pub id: String,
    pub project: String,
    pub state: CState,
    pub detail: String,
    /// when `state` last changed
    pub since: Instant,
    pub updated: Instant,
    /// the request being worked on, and when it was sent
    pub prompt: String,
    pub prompt_at: Instant,
    /// 0 reading, 1 editing, 2 testing, 3 done
    pub phase: u8,
    /// last few actions, newest last
    pub recent: Vec<String>,
    /// the latest file change, for the live diff on the Claude tab
    pub diff: Option<Diff>,
}

/// A few lines of the last edit: the file, how many lines went and came,
/// and a handful of them (true: added).
#[derive(Clone, Default)]
pub struct Diff {
    pub file: String,
    pub plus: usize,
    pub minus: usize,
    pub lines: Vec<(bool, String)>,
}

/// Lines removed and added between two texts, with the common start and end cut off.
fn diff_of(old: &str, new: &str) -> (usize, usize, Vec<(bool, String)>) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (gone, came) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let cut = |l: &str| l.trim_end().chars().take(90).collect::<String>();
    let mut lines: Vec<(bool, String)> = gone.iter().filter(|l| !l.trim().is_empty()).take(2).map(|l| (false, cut(l))).collect();
    lines.extend(came.iter().filter(|l| !l.trim().is_empty()).take(4 - lines.len().min(2)).map(|l| (true, cut(l))));
    (came.len(), gone.len(), lines)
}

/// The diff part of a hook message for an edit, if this tool is one.
fn diff_json(tool: &str, input: &Value) -> Value {
    let (old, new) = match tool {
        "Edit" => (s(input, "old_string").to_string(), s(input, "new_string").to_string()),
        "MultiEdit" => {
            let e = input.get("edits").and_then(|e| e.get(0)).unwrap_or(&Value::Null);
            (s(e, "old_string").to_string(), s(e, "new_string").to_string())
        }
        "Write" => (String::new(), s(input, "content").to_string()),
        _ => return Value::Null,
    };
    let (plus, minus, lines) = diff_of(&old, &new);
    json!({
        "f": base(s(input, "file_path")),
        "p": plus,
        "m": minus,
        "l": lines.iter().map(|(add, t)| json!([add, t])).collect::<Vec<_>>(),
    })
}

/// Claude Code turns finished today: (local day, count), kept across restarts.
static JOBS: Mutex<Option<(i64, u32)>> = Mutex::new(None);

pub fn jobs_today() -> u32 {
    let today = crate::extras::today().0;
    let mut j = JOBS.lock().unwrap();
    let (d, n) = *j.get_or_insert_with(|| {
        let d = crate::state::reg_dword(crate::state::KEY, w!("JobsDay")).unwrap_or(0) as i64;
        (d, crate::state::reg_dword(crate::state::KEY, w!("Jobs")).unwrap_or(0))
    });
    if d == today { n } else { 0 }
}

fn count_job() {
    let today = crate::extras::today().0;
    let n = jobs_today() + 1;
    *JOBS.lock().unwrap() = Some((today, n));
    crate::state::set_reg_dword(crate::state::KEY, w!("JobsDay"), today as u32);
    crate::state::set_reg_dword(crate::state::KEY, w!("Jobs"), n);
}

fn phase_of(tool: &str) -> Option<u8> {
    match tool {
        "Read" | "Grep" | "Glob" | "WebFetch" | "WebSearch" | "Agent" | "Task" => Some(0),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Some(1),
        "Bash" | "PowerShell" => Some(2),
        _ => None,
    }
}

static SESSIONS: Mutex<Vec<Session>> = Mutex::new(Vec::new());

// ---- hook process -----------------------------------------------------------

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn short(t: &str, n: usize) -> String {
    let one = t.split(['\r', '\n']).map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = one.chars().take(n).collect();
    if one.chars().count() > n {
        out.push('…');
    }
    out
}

fn base(p: &str) -> &str {
    p.rsplit(['/', '\\']).find(|x| !x.is_empty()).unwrap_or(p)
}

pub(crate) fn tool_target(tool: &str, input: &Value) -> String {
    let g = |k: &str| s(input, k);
    let t = match tool {
        "Read" | "Edit" | "Write" | "MultiEdit" => base(g("file_path")).to_string(),
        "NotebookEdit" => base(g("notebook_path")).to_string(),
        "Bash" | "PowerShell" => {
            if g("description").is_empty() { g("command").to_string() } else { g("description").to_string() }
        }
        "Grep" | "Glob" => g("pattern").to_string(),
        "WebFetch" => g("url").split('/').nth(2).unwrap_or("").to_string(),
        "WebSearch" => g("query").to_string(),
        "Agent" | "Task" => g("description").to_string(),
        _ => String::new(),
    };
    short(&t, 60)
}

/// Entry point for `tepe.exe hook`.
pub fn run_hook() {
    let mut raw = String::new();
    let _ = std::io::stdin().take(16 << 20).read_to_string(&mut raw);
    let log = |what: &str| {
        if let Some(p) = std::env::var_os("TEPE_HOOK_LOG") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{what}");
            }
        }
    };
    let v = match serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            log(&format!("bad json ({e}): {:?}", raw.chars().take(200).collect::<String>()));
            return;
        }
    };
    let ev = s(&v, "hook_event_name");
    let tool = s(&v, "tool_name");
    let text = match ev {
        "UserPromptSubmit" => short(s(&v, "prompt"), 120),
        "Stop" => short(s(&v, "last_assistant_message"), 120),
        "Notification" => short(s(&v, "message"), 120),
        _ => String::new(),
    };
    let msg = json!({
        "e": ev,
        "s": s(&v, "session_id"),
        "cwd": s(&v, "cwd"),
        "t": tool,
        "x": tool_target(tool, v.get("tool_input").unwrap_or(&Value::Null)),
        "m": text,
        "n": s(&v, "notification_type"),
        "d": if ev == "PreToolUse" { diff_json(tool, v.get("tool_input").unwrap_or(&Value::Null)) } else { Value::Null },
    })
    .to_string();
    log(&format!("in={} out={msg}", raw.len()));
    unsafe {
        let Ok(h) = FindWindowW(w!("TepeWindow"), PCWSTR::null()) else {
            log("no window");
            return;
        };
        let cds = COPYDATASTRUCT { dwData: MAGIC, cbData: msg.len() as u32, lpData: msg.as_ptr() as *mut c_void };
        let r = SendMessageTimeoutW(
            h,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
        log(&format!("sent: {}", r.0));
    }
}

/// `tepe.exe statusline`: Claude Code hands its status line command the
/// plan's real limits (`rate_limits`). They are kept in
/// %APPDATA%\Tepe\limitler.json for the island, and a short line is printed.
pub fn run_statusline() {
    let mut raw = String::new();
    let _ = std::io::stdin().take(4 << 20).read_to_string(&mut raw);
    let v = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    let rl = &v["rate_limits"];
    let pct = |k: &str| rl[k]["used_percentage"].as_f64();
    let at = |k: &str| {
        let r = &rl[k]["resets_at"];
        r.as_i64().or_else(|| r.as_f64().map(|f| f as i64))
    };
    let (five, week) = (pct("five_hour"), pct("seven_day"));
    if five.is_some() || week.is_some() {
        if let Some(path) = crate::usage::limits_path() {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let out = json!({
                "five": five, "five_reset": at("five_hour"),
                "week": week, "week_reset": at("seven_day"),
                "at": crate::usage::now_unix(),
            });
            let _ = std::fs::write(&path, out.to_string());
            unsafe {
                if let Ok(h) = FindWindowW(w!("TepeWindow"), PCWSTR::null()) {
                    let _ = PostMessageW(Some(h), crate::state::WM_APP_UPDATE, WPARAM(1), LPARAM(0));
                }
            }
        }
    }
    let model = v["model"]["display_name"].as_str().unwrap_or("Claude");
    let mut line = model.to_string();
    if let Some(f) = five {
        line += &format!(" · 5 saat %{f:.0}");
    }
    if let Some(w) = week {
        line += &format!(" · hafta %{w:.0}");
    }
    println!("{line}");
}

// ---- state in the running app -----------------------------------------------

pub fn label(tool: &str, target: &str) -> String {
    let verb = match tool {
        "Read" => "Okuyor",
        "Edit" | "MultiEdit" | "NotebookEdit" => "Düzenliyor",
        "Write" => "Yazıyor",
        "Bash" | "PowerShell" => "Komut",
        "Grep" | "Glob" => "Arıyor",
        "WebFetch" | "WebSearch" => "Web",
        "Agent" | "Task" => "Alt ajan",
        "TodoWrite" => "Plan",
        t if t.starts_with("mcp__") => t.rsplit("__").next().unwrap_or(t),
        t => t,
    };
    if target.is_empty() { verb.to_string() } else { format!("{verb} · {target}") }
}

pub enum Alert {
    None,
    Done { project: String, text: String },
    Permission { project: String, text: String },
}

/// Applies one event from a hook. Called on the UI thread.
pub fn apply(json: &str) -> Alert {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Alert::None };
    let (ev, sid) = (s(&v, "e"), s(&v, "s"));
    if sid.is_empty() {
        return Alert::None;
    }
    let mut list = SESSIONS.lock().unwrap();
    if ev == "SessionEnd" {
        list.retain(|x| x.id != sid);
        return Alert::None;
    }
    let now = Instant::now();
    let i = match list.iter().position(|x| x.id == sid) {
        Some(i) => i,
        None => {
            let cwd = s(&v, "cwd");
            list.push(Session {
                id: sid.to_string(),
                project: if cwd.is_empty() { "Claude".into() } else { base(cwd).to_string() },
                state: CState::Idle,
                detail: "Hazır".into(),
                since: now,
                updated: now,
                prompt: String::new(),
                prompt_at: now,
                phase: 0,
                recent: Vec::new(),
                diff: None,
            });
            list.len() - 1
        }
    };
    let se = &mut list[i];
    let old = se.state;
    let mut alert = Alert::None;
    let tool_label = || label(s(&v, "t"), s(&v, "x"));
    match ev {
        "SessionStart" => {
            se.state = CState::Idle;
            se.detail = "Hazır".into();
        }
        "UserPromptSubmit" => {
            se.state = CState::Working;
            se.detail = "Düşünüyor…".into();
            se.prompt = s(&v, "m").to_string();
            se.prompt_at = now;
            se.phase = 0;
            se.recent.clear();
            se.diff = None;
        }
        "PreToolUse" => {
            se.state = CState::Working;
            se.detail = tool_label();
            if let Some(p) = phase_of(s(&v, "t")) {
                se.phase = se.phase.max(p);
            }
            if let Some(d) = v.get("d").filter(|d| d.is_object()) {
                se.diff = Some(Diff {
                    file: s(d, "f").to_string(),
                    plus: d["p"].as_u64().unwrap_or(0) as usize,
                    minus: d["m"].as_u64().unwrap_or(0) as usize,
                    lines: d["l"]
                        .as_array()
                        .map(|a| a.iter().map(|x| (x[0].as_bool().unwrap_or(false), x[1].as_str().unwrap_or("").to_string())).collect())
                        .unwrap_or_default(),
                });
            }
            if se.recent.last() != Some(&se.detail) {
                se.recent.push(se.detail.clone());
                if se.recent.len() > 4 {
                    se.recent.remove(0);
                }
            }
        }
        "PostToolUse" => {
            if se.state == CState::Permission {
                se.state = CState::Working;
            }
        }
        "PermissionRequest" => {
            se.state = CState::Permission;
            se.detail = format!("İzin bekliyor · {}", tool_label());
            alert = Alert::Permission { project: se.project.clone(), text: tool_label() };
        }
        "Notification" => match s(&v, "n") {
            "permission_prompt" if se.state != CState::Permission => {
                se.state = CState::Permission;
                se.detail = "İzin bekliyor".into();
                alert = Alert::Permission { project: se.project.clone(), text: s(&v, "m").to_string() };
            }
            "idle_prompt" if se.state == CState::Working => {
                se.state = CState::Idle;
                se.detail = "Seni bekliyor".into();
            }
            _ => {}
        },
        "Stop" => {
            if se.state != CState::Done {
                count_job();
            }
            se.state = CState::Done;
            se.phase = 3;
            let m = s(&v, "m");
            se.detail = if m.is_empty() { "Tamamlandı".into() } else { m.to_string() };
            alert = Alert::Done { project: se.project.clone(), text: se.detail.clone() };
        }
        _ => {}
    }
    se.updated = now;
    if se.state != old {
        se.since = now;
    }
    alert
}

/// Live sessions, most urgent first. Stale ones age out.
pub fn snapshot() -> Vec<Session> {
    let mut list = SESSIONS.lock().unwrap();
    list.retain(|x| x.updated.elapsed() < Duration::from_secs(3 * 3600));
    for x in list.iter_mut() {
        // a turn that went silent for long was probably interrupted
        if x.state == CState::Working && x.updated.elapsed() > Duration::from_secs(15 * 60) {
            x.state = CState::Idle;
            x.detail = "Sessiz".into();
            x.since = x.updated;
        }
    }
    let rank = |c: CState| match c {
        CState::Permission => 0,
        CState::Working => 1,
        CState::Done => 2,
        CState::Idle => 3,
    };
    let mut out = list.clone();
    out.sort_by(|a, b| rank(a.state).cmp(&rank(b.state)).then(b.updated.cmp(&a.updated)));
    out
}

// ---- installing the hooks ---------------------------------------------------

const EVENTS: [(&str, bool); 8] = [
    ("SessionStart", false),
    ("UserPromptSubmit", false),
    ("PreToolUse", true),
    ("PostToolUse", true),
    ("PermissionRequest", true),
    ("Notification", false),
    ("Stop", false),
    ("SessionEnd", false),
];

fn settings_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join(".claude").join("settings.json")
}

fn is_ours(group: &Value) -> bool {
    group
        .get("hooks")
        .and_then(|h| h.as_array())
        .is_some_and(|a| {
            a.iter().any(|h| {
                let c = s(h, "command").to_lowercase();
                c.ends_with("seritbar.exe") || c.ends_with("tepe.exe")
            })
        })
}

/// After the exe moved or was renamed, points our hooks at the new path.
pub fn refresh_hook_path() {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let Ok(text) = std::fs::read_to_string(settings_path()) else { return };
    let Ok(root) = serde_json::from_str::<Value>(&text) else { return };
    let stale = root
        .get("hooks")
        .and_then(|h| h.as_object())
        .is_some_and(|h| {
            h.values().filter_map(|a| a.as_array()).flatten().filter(|g| is_ours(g)).any(|g| {
                g["hooks"].as_array().is_some_and(|a| a.iter().any(|x| s(x, "command") != exe))
            })
        });
    // older versions set no status line; or it points at an old path
    let line = root.get("statusLine").map(|v| s(v, "command").to_string());
    let line_stale = match &line {
        None => true,
        Some(c) => c.to_lowercase().contains("tepe.exe") && !c.contains(&exe),
    };
    // older versions had no hook that waits for the island's answer
    let no_permit = !text.contains("\"permit\"");
    if stale || ((line_stale || no_permit) && hooks_installed()) {
        let _ = install(true);
    }
}

pub fn hooks_installed() -> bool {
    let Ok(text) = std::fs::read_to_string(settings_path()) else { return false };
    let Ok(root) = serde_json::from_str::<Value>(&text) else { return false };
    root.get("hooks")
        .and_then(|h| h.as_object())
        .is_some_and(|h| h.values().filter_map(|a| a.as_array()).flatten().any(is_ours))
}

/// Adds (or removes) Tepe's async hooks in ~/.claude/settings.json,
/// leaving every other setting and hook as it was.
pub fn install(on: bool) -> Result<(), String> {
    let path = settings_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => "{}".to_string(),
    };
    let mut root: Value = serde_json::from_str(if text.trim().is_empty() { "{}" } else { &text })
        .map_err(|e| format!("settings.json okunamadı: {e}"))?;
    let Some(obj) = root.as_object_mut() else { return Err("settings.json beklenen biçimde değil".into()) };

    let backup = path.with_extension("json.tepe-yedek");
    if path.exists() && !backup.exists() {
        std::fs::copy(&path, &backup).map_err(|e| format!("yedek alınamadı: {e}"))?;
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    let hooks = obj.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else { return Err("\"hooks\" beklenen biçimde değil".into()) };
    for (event, tool_event) in EVENTS {
        let arr = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        let Some(arr) = arr.as_array_mut() else { continue };
        arr.retain(|g| !is_ours(g));
        if on {
            let mut group = Map::new();
            if tool_event {
                group.insert("matcher".into(), json!("*"));
            }
            group.insert(
                "hooks".into(),
                json!([{ "type": "command", "command": exe, "args": ["hook"], "async": true }]),
            );
            arr.push(Value::Object(group));
            if event == "PermissionRequest" {
                // the one that waits: the prompt can be answered from the island
                let wait = crate::permit::WAIT_SECS + 10;
                arr.push(json!({ "matcher": "*", "hooks": [{ "type": "command", "command": exe, "args": ["permit"], "timeout": wait }] }));
            }
        }
    }
    hooks.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
    if hooks.is_empty() {
        obj.remove("hooks");
    }
    // the status line brings the plan's real limits; one the user set is kept
    let ours = |v: &Value| s(v, "command").to_lowercase().ends_with("statusline") && s(v, "command").to_lowercase().contains("tepe.exe");
    let theirs = obj.get("statusLine").is_some_and(|v| !ours(v));
    if !theirs {
        if on {
            obj.insert("statusLine".into(), json!({ "type": "command", "command": format!("\"{exe}\" statusline") }));
        } else {
            obj.remove("statusLine");
        }
    }

    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let out = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    std::fs::write(&path, out + "\n").map_err(|e| format!("settings.json yazılamadı: {e}"))
}
