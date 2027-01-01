//! What the app is, and where to say something about it.

use super::widgets::chooser;
use super::Ctx;
use adw::prelude::*;
use gtk::gio;

const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");

pub fn open(ctx: &Ctx) {
    if ctx.window.visible_dialog().is_some() {
        return;
    }
    let links = [
        (
            tr!("Star on GitHub"),
            tr!("Shows that you like it, and helps others find it."),
            "",
        ),
        (
            tr!("Share Your Thoughts"),
            tr!("Questions, ideas, or how it works for you."),
            "/discussions",
        ),
        (
            tr!("Report a Problem"),
            tr!("Or ask for a feature that is missing."),
            "/issues/new/choose",
        ),
    ];
    let (dialog, rows) = chooser(
        tr!("About and Feedback"),
        &tr!(
            "Trackpad Studio {version} is free and open source. Your feedback helps to improve it.",
            version = env!("CARGO_PKG_VERSION")
        ),
        links.map(|(title, text, _)| (title, text)),
        "adw-external-link-symbolic",
    );
    for (row, (_, _, path)) in rows.into_iter().zip(links) {
        let (c, d) = (ctx.clone(), dialog.clone());
        row.connect_activated(move |_| {
            d.close();
            let (c, link) = (c.clone(), format!("{PROJECT}{path}"));
            gtk::UriLauncher::new(&link).launch(
                Some(&c.window.clone()),
                gio::Cancellable::NONE,
                move |result| {
                    if result.is_err() {
                        c.say(&tr!("Could not open {link}", link = link));
                    }
                },
            );
        });
    }
    dialog.present(Some(&ctx.window));
}
