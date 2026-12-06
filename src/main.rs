#![windows_subsystem = "windows"]

mod battery;
mod canvas;
mod claude;
mod gemini;
mod hid;
mod http;
mod input;
mod lyrics;
mod media;
mod overlay;
mod settings_win;
mod state;
mod tray;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("hook") {
        claude::run_hook();
        return;
    }
    overlay::run();
}
