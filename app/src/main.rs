//! Desktop app for linux-trackpad-driver: see `README.md`.

// First, so that every other one has its `tr!`.
#[macro_use]
mod lang;

mod actions;
mod demo;
mod draw;
mod driver;
mod file;
mod press;
mod record;
mod session;
mod settings;
mod state;
mod trackpad;
mod ui;

use adw::prelude::*;

/// Also the name of its icon.
const APP_ID: &str = "io.github.aaronroquefonseca.LinuxTrackpadDriver";

fn main() -> gtk::glib::ExitCode {
    let demo = std::env::args().any(|a| a == "--demo");
    let app = adw::Application::builder()
        .application_id(APP_ID)
        // Otherwise it would only show the window of one that runs already.
        .flags(match demo {
            true => gtk::gio::ApplicationFlags::NON_UNIQUE,
            false => Default::default(),
        })
        .build();
    ui::start_language(&app);
    app.connect_activate(move |app| {
        // One that is closing is hidden until its last change is saved.
        match app.windows().iter().find(|w| w.is_visible()) {
            Some(window) => window.present(),
            None => ui::window(app, demo),
        }
    });
    app.run_with_args::<&str>(&[])
}
