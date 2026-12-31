//! The chosen trackpad: how it looks, what it can do, and what is its own.

use super::widgets::*;
use super::Ctx;
use crate::actions::{setting_name, value_name};
use crate::draw::{pad, Rect};
use crate::lang::tr;
use crate::press::Event;
use crate::trackpad::{Finish, Model, Pressure, Told, Trackpad};
use adw::prelude::*;
use gtk::glib;

/// One line about what a trackpad can do.
pub fn summary(pad: &Trackpad) -> &'static str {
    match (pad.pressure, pad.buzz) {
        (Pressure::None, _) => tr!("Clicks with its own switch"),
        (_, false) => tr!("Senses pressure"),
        (_, true) => tr!("Senses pressure and can buzz"),
    }
}

fn model_name(pad: &Trackpad) -> &'static str {
    match pad.model {
        Model::MagicUsbC => "Apple Magic Trackpad (USB-C)",
        Model::MagicLightning => "Apple Magic Trackpad 2 (Lightning)",
        Model::Laptop if pad.connection != "Built in" => tr!("External touchpad"),
        Model::Laptop => tr!("Built-in touchpad"),
    }
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let trackpad = ctx.read(|s| s.pad().clone());
    let area = gtk::DrawingArea::builder()
        .content_width(320)
        .content_height(240)
        .build();
    let (c, shown) = (ctx.clone(), trackpad.clone());
    area.set_draw_func(move |_, cr, w, h| {
        let finish = c.read(|s| s.finish(&shown.id));
        pad::flat(
            cr,
            &shown,
            finish,
            Rect {
                x: 4.,
                y: 4.,
                w: w as f64 - 8.,
                h: h as f64 - 8.,
            },
        );
    });
    let title = gtk::Label::builder()
        .label(trackpad.title())
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["title-2"])
        .build();
    let (w, h) = trackpad.size_mm;
    let about = soft(&format!(
        "{} · {} · {w:.0} × {h:.0} mm",
        model_name(&trackpad),
        tr(trackpad.connection)
    ));
    about.set_justify(gtk::Justification::Center);
    about.set_xalign(0.5);
    let top = column(
        8,
        &[area.upcast_ref(), title.upcast_ref(), about.upcast_ref()],
    );
    top.set_halign(gtk::Align::Center);

    let finishes = trackpad.model.finishes();
    if !finishes.is_empty() {
        let row = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::Center)
            .build();
        let mut buttons: Vec<gtk::ToggleButton> = vec![];
        for finish in finishes {
            let (finish, sample) = (*finish, trackpad.clone());
            let swatch = gtk::DrawingArea::builder()
                .content_width(36)
                .content_height(27)
                .build();
            swatch.set_draw_func(move |_, cr, w, h| {
                pad::flat(
                    cr,
                    &sample,
                    finish,
                    Rect {
                        x: 0.,
                        y: 0.,
                        w: w as f64,
                        h: h as f64,
                    },
                );
            });
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&swatch);
            content.append(&gtk::Label::new(Some(tr(finish.name()))));
            let button = gtk::ToggleButton::builder()
                .child(&content)
                .css_classes(["flat", "swatch"])
                .build();
            button.set_group(buttons.first());
            let c = ctx.clone();
            button.connect_toggled(move |b| {
                if b.is_active() && !c.syncing.get() {
                    c.change(|s| s.set_finish(s.pad().id.clone(), finish));
                    c.save_finishes();
                }
            });
            row.append(&button);
            buttons.push(button);
        }
        top.append(&row);
        let why = soft("");
        why.set_xalign(0.5);
        why.add_css_class("caption");
        top.append(&why);
        ctx.on_sync(move |s| {
            let now = s.finish(&s.pad().id);
            finishes
                .iter()
                .zip(&buttons)
                .for_each(|(f, b)| b.set_active(*f == now));
            why.set_label(&color_text(s.pad().color, now));
            area.queue_draw();
        });
    }

    let main = adw::PreferencesGroup::new();
    let magic = trackpad.model.is_magic();
    let on = adw::SwitchRow::builder()
        .title(if magic { tr!("Use trackpad features") } else { tr!("Use your settings on this touchpad") })
        .subtitle(if magic {
            tr!("Off means Linux handles every trackpad by itself, without your clicks, buzz and actions. Your settings are kept.")
        } else {
            tr!("Off means Linux handles it by itself. Only one touchpad can be on.")
        })
        .build();
    let c = ctx.clone();
    on.connect_active_notify(move |row| {
        if !c.syncing.get() {
            turn_on(&c, row.is_active());
        }
    });
    on.set_sensitive(!trackpad.is_unsupported());
    main.add(&on);
    if trackpad.buzz {
        let find = adw::ActionRow::builder()
            .title(tr!("Find this trackpad"))
            .build();
        let button = gtk::Button::builder()
            .label(tr!("Buzz It"))
            .valign(gtk::Align::Center)
            .build();
        let c = ctx.clone();
        let thumb = area_shaker(&top);
        button.connect_clicked(move |_| {
            c.buzz(Event::Click);
            let id = c.read(|s| s.pad().id.clone());
            for later in [300, 600] {
                let (c, id) = (c.clone(), id.clone());
                let wait = std::time::Duration::from_millis(later);
                glib::timeout_add_local_once(wait, move || {
                    // Not on another one picked meanwhile.
                    if c.read(|s| !s.pads.is_empty() && s.pad().id == id) {
                        c.buzz(Event::Click);
                    }
                });
            }
            thumb();
        });
        let (f, b) = (find.clone(), button.clone());
        ctx.on_sync(move |s| {
            let ready = s.is_demo() || (s.is_on(s.pad()) && s.pad().native.is_none());
            let on = s.feel().click_buzz.is_some();
            b.set_sensitive(ready && on);
            f.set_subtitle(match (ready, on) {
                (false, _) => tr!("Works once the driver handles it"),
                (_, false) => tr!("The click buzz is off on the Feel page"),
                _ => tr!("Buzzes it three times"),
            });
        });
        find.add_suffix(&button);
        main.add(&find);
    }
    let o = on.clone();
    let waiting = adw::ActionRow::builder()
        .title(tr!("Not ready yet"))
        .use_markup(false)
        .build();
    main.add(&waiting);
    ctx.on_sync(move |s| {
        o.set_active(s.is_on(s.pad()));
        // The driver is still taking it over, or cannot.
        let native = s.pad().native.as_ref();
        let native = native.filter(|n| n.unsupported || s.is_on(s.pad()));
        waiting.set_visible(native.is_some());
        waiting.set_subtitle(match native {
            Some(n) if !n.detail.is_empty() => &n.detail,
            _ => tr!("The driver is getting it ready."),
        });
    });

    let can = adw::PreferencesGroup::builder()
        .title(tr!("What It Can Do"))
        .build();
    let force = tr!("A second action when you push harder");
    let abilities = [
        (
            tr!("Click pressure"),
            tr!("Choose how hard to press"),
            trackpad.pressure != Pressure::None,
        ),
        (
            tr!("Force click"),
            force,
            trackpad.pressure != Pressure::None,
        ),
        (
            tr!("Buzz"),
            tr!("Feel a bump when you click"),
            trackpad.buzz,
        ),
        (
            tr!("Five-finger gestures"),
            tr!("Tap, pinch and spread"),
            trackpad.fingers >= 5,
        ),
    ];
    for (title, subtitle, yes) in abilities {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .build();
        let mark = if yes {
            gtk::Image::from_icon_name("object-select-symbolic").upcast::<gtk::Widget>()
        } else {
            soft(tr!("Not on this trackpad")).upcast()
        };
        mark.set_valign(gtk::Align::Center);
        if yes {
            mark.update_property(&[gtk::accessible::Property::Label(tr!("Yes"))]);
        }
        row.add_suffix(&mark);
        can.add(&row);
    }

    let own = adw::PreferencesGroup::builder()
        .title(tr!("Only on This Trackpad"))
        .description(tr!("These differ from the settings your trackpads share."))
        .build();
    let share = gtk::Button::builder()
        .label(tr!("Share All Again"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    let c = ctx.clone();
    share.connect_clicked(move |_| {
        c.change(|s| {
            let pad = s.pad().clone();
            s.settings.drop_own(&pad, None);
        })
    });
    own.set_header_suffix(Some(&share));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    own.add(&list);
    let (c, group) = (ctx.clone(), own.clone());
    ctx.on_sync(move |s| {
        list.remove_all();
        let keys = s.settings.own_keys(s.pad());
        group.set_visible(!keys.is_empty());
        for key in keys {
            let value = value_name(&key, s.settings.get(s.pad(), &key));
            let row = adw::ActionRow::builder()
                .title(setting_name(&key))
                .subtitle(glib::markup_escape_text(&value))
                .build();
            let share = gtk::Button::builder()
                .label(tr!("Use Shared"))
                .valign(gtk::Align::Center)
                .build();
            let c = c.clone();
            share.connect_clicked(move |_| {
                c.change(|s| {
                    let pad = s.pad().clone();
                    s.settings.drop_own(&pad, Some(&key));
                })
            });
            row.add_suffix(&share);
            list.append(&row);
        }
    });

    let page = column(
        24,
        &[
            top.upcast_ref(),
            main.upcast_ref(),
            own.upcast_ref(),
            can.upcast_ref(),
        ],
    );
    page.add_css_class("page");
    adw::Clamp::builder()
        .maximum_size(620)
        .child(&page)
        .build()
        .upcast()
}

/// Shakes the picture, standing in for the trackpad's own buzz.
fn area_shaker(widget: &gtk::Box) -> impl Fn() + 'static {
    let target = adw::CallbackAnimationTarget::new(glib::clone!(
        #[weak]
        widget,
        move |t| {
            let shift = ((t * 3.).fract() * 40.).sin() * 5. * (1. - (t * 3.).fract());
            widget.set_margin_start((5. + shift) as i32 * 2);
        }
    ));
    let animation = adw::TimedAnimation::new(widget, 0., 1., 900, target);
    let widget = widget.downgrade();
    animation.connect_done(move |_| {
        if let Some(w) = widget.upgrade() {
            w.set_margin_start(0);
        }
    });
    move || {
        animation.reset();
        animation.play();
    }
}

fn color_text(told: Told, shown: Finish) -> String {
    match told {
        Told::Known(finish) if finish == shown => {
            tr!("Your trackpad reports this color. You can pick another.").into()
        }
        Told::Known(finish) => tr!(
            "You picked this color. Your trackpad reports {color}.",
            color = tr(finish.name()).to_lowercase()
        ),
        Told::Unknown(number) => tr!(
            "Your trackpad reports color number {number}, which this app does not know yet, so pick it here.",
            number = number
        ),
        Told::Nothing => tr!("Your trackpad did not say which color it has, so pick it here.").into(),
    }
}
