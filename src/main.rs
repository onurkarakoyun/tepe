#![windows_subsystem = "windows"]

mod audio;
mod battery;
mod canvas;
mod extras;
mod claude;
mod crash;
mod football;
mod games;
mod hid;
mod http;
mod i18n;
mod input;
mod install;
mod lyrics;
mod media;
mod glass;
mod modes;
mod notifs;
mod overlay;
mod settings_win;
mod shelf;
mod state;
mod sysmon;
mod taskbar;
mod todo;
mod update;
mod tools;
mod tray;
mod usage;
mod permit;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("hook") {
        claude::run_hook();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("permit") {
        permit::run_permit();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("statusline") {
        claude::run_statusline();
        return;
    }
    overlay::run();
}
