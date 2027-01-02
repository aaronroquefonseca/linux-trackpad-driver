//! What the app is, and where to say something about it.

use super::widgets::{column, entries, heading, soft};
use super::Ctx;
use adw::prelude::*;
use gtk::gio;

const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");
const WEBSITE: &str = env!("CARGO_PKG_HOMEPAGE");

pub fn open(ctx: &Ctx) {
    if ctx.window.visible_dialog().is_some() {
        return;
    }
    let icon = gtk::Image::builder()
        .icon_name(crate::APP_ID)
        .pixel_size(96)
        .build();
    let name = gtk::Label::builder()
        .label("Trackpad Studio")
        .css_classes(["title-1"])
        .build();
    let app = env!("CARGO_PKG_VERSION");
    let driver = ctx.link.version.borrow();
    let versions = soft(&match driver.as_str() {
        "" => tr!("App {app} · Driver not connected", app = app),
        driver => tr!("App {app} · Driver {driver}", app = app, driver = driver),
    });
    let free = soft(tr!("Free and open source."));
    for text in [&versions, &free] {
        text.set_xalign(0.5);
        text.set_justify(gtk::Justification::Center);
    }
    const LINK: &str = "adw-external-link-symbolic";
    let (links, [website, project, news]) = entries([
        (
            tr!("Website"),
            tr!("What the driver can do, with things to try."),
            LINK,
        ),
        (
            "GitHub",
            tr!("The source code. If you like it, leave a star."),
            LINK,
        ),
        (tr!("What’s New"), tr!("The changes in each version."), LINK),
    ]);
    let (feedback, [discuss, report, tests]) = entries([
        (
            tr!("Share Your Thoughts"),
            tr!("Questions, ideas, or how it works for you."),
            LINK,
        ),
        (
            tr!("Report a Problem"),
            tr!("Or ask for a feature that is missing."),
            LINK,
        ),
        (
            tr!("Tests"),
            tr!("Record how you press, to help improve the driver."),
            "go-next-symbolic",
        ),
    ]);
    let who = column(
        4,
        &[name.upcast_ref(), versions.upcast_ref(), free.upcast_ref()],
    );
    let feedback = column(
        8,
        &[heading(tr!("Feedback")).upcast_ref(), feedback.upcast_ref()],
    );
    let page = column(
        18,
        &[
            icon.upcast_ref(),
            who.upcast_ref(),
            links.upcast_ref(),
            feedback.upcast_ref(),
        ],
    );
    page.add_css_class("page");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&page)
        .build();
    view.set_content(Some(&scrolled));
    let dialog = adw::Dialog::builder()
        .title(tr!("About and Feedback"))
        .content_width(400)
        .child(&view)
        .build();

    let go = |path: String| {
        let (c, d) = (ctx.clone(), dialog.clone());
        move || {
            d.close();
            visit(&c, &path);
        }
    };
    for (row, link) in [
        (website, WEBSITE.into()),
        (project, PROJECT.into()),
        (news, format!("{PROJECT}/blob/main/CHANGELOG.md")),
        (discuss, format!("{PROJECT}/discussions")),
        (report, format!("{PROJECT}/issues/new/choose")),
    ] {
        let visit = go(link);
        row.connect_activated(move |_| visit());
    }
    let (c, d) = (ctx.clone(), dialog.clone());
    tests.connect_activated(move |_| {
        // Only one can be open.
        let c = c.clone();
        d.connect_closed(move |_| super::test::choose(&c));
        d.close();
    });
    dialog.present(Some(&ctx.window));
}

fn visit(ctx: &Ctx, link: &str) {
    let (c, link) = (ctx.clone(), link.to_string());
    let launcher = gtk::UriLauncher::new(&link);
    launcher.launch(Some(&ctx.window), gio::Cancellable::NONE, move |result| {
        if result.is_err() {
            c.say(&tr!("Could not open {link}", link = link));
        }
    });
}
