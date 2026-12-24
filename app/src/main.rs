//! Desktop app for linux-trackpad-driver. For now it runs on a simulated
//! driver: see `README.md`.

mod actions;
mod demo;
mod draw;
mod press;
mod settings;
mod state;
mod trackpad;
mod ui;

use adw::prelude::*;

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.github.aaronroquefonseca.LinuxTrackpadDriver")
        .build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => ui::window(app),
    });
    app.run()
}
