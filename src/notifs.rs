//! The Bildirimler tab: everything Tepe told you about, newest first, so a
//! goal or a finished Claude run is still there when you look later.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::state;

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Goal,
    Red,
    Match,
    Lineup,
    Claude,
    Battery,
    Timer,
    Todo,
    Update,
}

#[derive(Clone)]
pub struct Notif {
    /// unix seconds
    pub at: i64,
    pub icon: Icon,
    pub title: String,
    pub body: String,
    /// what a click opens: "match:<id>" or "lineup:<id>"
    pub link: Option<String>,
}

const KEEP: usize = 80;

pub static NOTIFS: Mutex<VecDeque<Notif>> = Mutex::new(VecDeque::new());
/// how many came since the tab was last looked at
pub static UNREAD: AtomicUsize = AtomicUsize::new(0);

pub fn push(icon: Icon, title: &str, body: &str, link: Option<String>) {
    let mut n = NOTIFS.lock().unwrap();
    n.push_front(Notif { at: crate::usage::now_unix(), icon, title: title.to_string(), body: body.to_string(), link });
    n.truncate(KEEP);
    UNREAD.fetch_add(1, Ordering::Relaxed);
    state::post(state::WM_APP_UPDATE);
}

pub fn clear() {
    NOTIFS.lock().unwrap().clear();
    UNREAD.store(0, Ordering::Relaxed);
}

pub fn seen() {
    UNREAD.store(0, Ordering::Relaxed);
}