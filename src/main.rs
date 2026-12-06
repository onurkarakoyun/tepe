#![windows_subsystem = "windows"]

mod battery;
mod canvas;
mod claude;
mod hid;
mod media;
mod overlay;
mod settings_win;
mod state;
mod tray;

fn main() {
    // `seritbar.exe hook` is what Claude Code's hooks run: forward and exit
    if std::env::args().nth(1).as_deref() == Some("hook") {
        claude::run_hook();
        return;
    }
    overlay::run();
}
