//! What the app is, and where to say something about it.

use super::widgets::{column, entries, soft};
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
        .pixel_size(112)
        .build();
    let name = gtk::Label::builder()
        .label("Trackpad Studio")
        .css_classes(["title-1"])
        .build();
    let version = soft(env!("CARGO_PKG_VERSION"));
    let about = soft(tr!("Free, open source and open to your ideas."));
    let star = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("starred-symbolic")
                .label(tr!("Star on GitHub"))
                .build(),
        )
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();
    let why = soft(tr!("If you like it, a star helps others find it."));
    // Their width is the window's here.
    for text in [&version, &about, &why] {
        text.set_xalign(0.5);
        text.set_justify(gtk::Justification::Center);
    }
    let (list, [website, discuss, report]) = entries(
        [
            (
                tr!("Website"),
                tr!("What the driver can do, with things to try."),
            ),
            (
                tr!("Share Your Thoughts"),
                tr!("Questions, ideas, or how it works for you."),
            ),
            (
                tr!("Report a Problem"),
                tr!("Or ask for a feature that is missing."),
            ),
        ],
        "adw-external-link-symbolic",
    );
    let who = column(6, &[name.upcast_ref(), version.upcast_ref()]);
    let praise = column(8, &[star.upcast_ref(), why.upcast_ref()]);
    let page = column(
        20,
        &[
            icon.upcast_ref(),
            who.upcast_ref(),
            about.upcast_ref(),
            praise.upcast_ref(),
            list.upcast_ref(),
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
    let to_star = go(PROJECT.into());
    star.connect_clicked(move |_| to_star());
    for (row, link) in [
        (website, WEBSITE.into()),
        (discuss, format!("{PROJECT}/discussions")),
        (report, format!("{PROJECT}/issues/new/choose")),
    ] {
        let visit = go(link);
        row.connect_activated(move |_| visit());
    }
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
