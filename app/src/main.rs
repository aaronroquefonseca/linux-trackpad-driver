//! Desktop app for linux-trackpad-driver: see `README.md`.

mod actions;
mod demo;
mod draw;
mod driver;
mod file;
mod press;
mod session;
mod settings;
mod state;
mod trackpad;
mod ui;

use adw::prelude::*;

fn main() -> gtk::glib::ExitCode {
    let demo = std::env::args().any(|a| a == "--demo");
    let app = adw::Application::builder()
        .application_id("io.github.aaronroquefonseca.LinuxTrackpadDriver")
        // Otherwise it would only show the window of one that runs already.
        .flags(match demo {
            true => gtk::gio::ApplicationFlags::NON_UNIQUE,
            false => Default::default(),
        })
        .build();
    app.connect_activate(move |app| match app.active_window() {
        Some(window) => window.present(),
        None => ui::window(app, demo),
    });
    app.run_with_args::<&str>(&[])
}
