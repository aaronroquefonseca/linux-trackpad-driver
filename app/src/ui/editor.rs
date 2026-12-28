//! Choosing an action: a common one, or any keys on a picture of a keyboard.

use super::actions::fingers_icon;
use super::widgets::*;
use super::Ctx;
use crate::actions::{
    action_name, finger_name, join, key_for_code, key_name, level_name, split, toggle, BUTTONS,
    COMMON, KEYBOARD, MODIFIERS,
};
use crate::lang::tr;
use crate::settings::Value;
use crate::state::State;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The setting that holds the action. Another one when the finger count Linux
/// sees decides, which can change while the editor is open.
type Key = Rc<dyn Fn(&State) -> String>;

/// Edits an action. `fingers` is set for touches, not for gestures.
pub fn open(ctx: &Ctx, level: &'static str, fingers: Option<u8>) {
    let key: Key = Rc::new(move |s| match fingers {
        Some(n) => format!("{level}.{level}_{}", s.spoofed(level, n).0),
        None => format!("gesture.{level}"),
    });
    let name = level_name(level).to_lowercase();
    let title = tr!(
        "{fingers}, {touch}",
        fingers = finger_name(fingers.unwrap_or(5)),
        touch = name
    );
    ctx.dialog(&title, |ctx, dialog| {
        dialog.set_content_width(700);
        let ways = gtk::Stack::builder().vhomogeneous(false).build();
        let shown = common(ctx, level, &key);
        ways.add_titled(&shown, Some("common"), tr!("Common Actions"));
        let shown = own_keys(ctx, dialog, &key);
        ways.add_titled(&shown, Some("own"), tr!("Your Own Shortcut"));
        let keys = ctx.read(|s| action(s, &key).0);
        let is_common = COMMON.iter().any(|(_, all)| all.contains(&keys.as_str()));
        if !is_common && !split(&keys).is_empty() {
            ways.set_visible_child_name("own");
        }
        let switcher = gtk::StackSwitcher::builder().stack(&ways).build();
        let page = column(12, &[]);
        page.add_css_class("page");
        page.append(&current(ctx, &key));
        if let Some(n) = fingers.filter(|_| level == "force") {
            page.append(&force_transition(ctx, n));
        }
        page.append(&switcher);
        page.append(&ways);
        page.append(&pause(ctx, &key, level, fingers));
        if let Some(n) = fingers {
            page.append(&seen_fingers(ctx, level, n));
        }
        page.upcast()
    });
}

fn action(s: &State, key: &Key) -> (String, Option<i64>) {
    match s.settings.get(s.pad(), &key(s)) {
        Value::Action(keys, pause) => (keys.clone(), *pause),
        _ => ("none".into(), None),
    }
}

fn set_keys(ctx: &Ctx, key: &Key, keys: String) {
    let pause = ctx.read(|s| action(s, key).1);
    set_action(ctx, key, keys, pause);
}

fn set_action(ctx: &Ctx, key: &Key, keys: String, pause: Option<i64>) {
    let key = ctx.read(|s| key(s));
    ctx.set(&key, Value::Action(keys, pause));
}

/// The action now, and the keys it presses.
fn current(ctx: &Ctx, key: &Key) -> gtk::Widget {
    let name = gtk::Label::builder()
        .css_classes(["title-3"])
        .wrap(true)
        .xalign(0.)
        .hexpand(true)
        .build();
    let caps = gtk::Box::builder()
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.append(&name);
    row.append(&caps);
    // Keeps its height without keys.
    row.set_size_request(-1, 34);
    let (k, shown) = (key.clone(), RefCell::new(String::new()));
    ctx.on_sync(move |s| {
        let (keys, _) = action(s, &k);
        if shown.replace(keys.clone()) == keys {
            return;
        }
        name.set_label(&action_name(&keys));
        while let Some(old) = caps.first_child() {
            caps.remove(&old);
        }
        for (i, part) in split(&keys).iter().enumerate() {
            if i > 0 {
                caps.append(&soft("+"));
            }
            let cap = gtk::Box::builder().spacing(6).css_classes(["cap"]).build();
            if BUTTONS.contains(&part.as_str()) {
                cap.append(&gtk::Image::from_icon_name("input-mouse-symbolic"));
            }
            cap.append(&gtk::Label::new(Some(&key_name(part))));
            caps.append(&cap);
        }
    });
    panel(&[row.upcast_ref()])
}

/// A button that is on while `is` holds.
fn chip(
    ctx: &Ctx,
    text: &str,
    class: &str,
    is: impl Fn(&State) -> bool + 'static,
    set: impl Fn(&Ctx) + 'static,
) -> gtk::ToggleButton {
    let chip = gtk::ToggleButton::builder()
        .label(text)
        .css_classes([class])
        .build();
    // Five long names in a row are wider than the window in some languages.
    let label = chip.child().and_downcast::<gtk::Label>();
    if let Some(label) = label.filter(|_| class == "chip") {
        label.set_wrap(true);
        label.set_justify(gtk::Justification::Center);
    }
    let c = ctx.clone();
    chip.connect_toggled(move |_| {
        if !c.syncing.get() {
            set(&c);
            // Pressing the chosen one again changes nothing, so show it as on.
            c.sync();
        }
    });
    let b = chip.clone();
    ctx.on_sync(move |s| b.set_active(is(s)));
    chip
}

fn columns(ctx: &Ctx) -> usize {
    if ctx.read(|s| s.narrow) {
        2
    } else {
        5
    }
}

fn chips(columns: usize, places: impl IntoIterator<Item = gtk::Widget>) -> gtk::Grid {
    let grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .column_spacing(6)
        .row_spacing(6)
        .build();
    for (i, place) in places.into_iter().enumerate() {
        place.set_hexpand(true);
        grid.attach(&place, (i % columns) as i32, (i / columns) as i32, 1, 1);
    }
    grid
}

fn common(ctx: &Ctx, level: &str, key: &Key) -> gtk::Widget {
    let columns = columns(ctx);
    let mut always = vec!["none"];
    if level == "click" || level == "force" {
        always.push("empty");
    }
    let all = std::iter::once((tr!("No action"), always.as_slice())).chain(COMMON);
    let out = column(14, &[]);
    for (name, actions) in all {
        let mut places: Vec<gtk::Widget> = vec![];
        for i in 0..actions.len().max(columns) {
            // An empty place keeps the columns of all groups in line.
            let place: gtk::Widget = match actions.get(i).map(|a| a.to_string()) {
                Some(keys) => {
                    let (k, k2, now) = (key.clone(), key.clone(), keys.clone());
                    let is = move |s: &State| action(s, &k).0 == now;
                    let text = action_name(&keys);
                    let set = move |c: &Ctx| set_keys(c, &k2, keys.clone());
                    chip(ctx, &text, "chip", is, set).upcast()
                }
                None => gtk::Box::default().upcast(),
            };
            places.push(place);
        }
        let grid = chips(columns, places);
        let name = soft(tr(name));
        name.add_css_class("caption-heading");
        out.append(&column(6, &[name.upcast_ref(), grid.upcast_ref()]));
    }
    panel(&[out.upcast_ref()])
}

/// A button to type the shortcut instead, and what to know meanwhile.
fn record(ctx: &Ctx, dialog: &adw::Dialog, key: &Key) -> (gtk::ToggleButton, gtk::Label) {
    let how = tr!("Click the keys to press together. Click one again to take it out.");
    let record = gtk::ToggleButton::builder()
        .label(tr!("Type It Instead"))
        .valign(gtk::Align::Center)
        .build();
    let help = soft(how);
    help.set_hexpand(true);
    let (c, h) = (ctx.clone(), help.clone());
    record.connect_toggled(move |record| {
        let on = record.is_active();
        record.set_label(if on { tr!("Cancel") } else { tr!("Type It Instead") });
        h.set_label(if on {
            tr!("Press the shortcut on your keyboard now. If your desktop reacts to it, cancel and click the keys.")
        } else {
            how
        });
        // Asks the desktop to let its own shortcuts through meanwhile.
        let top = c.window.surface().and_downcast::<gtk::gdk::Toplevel>();
        match top {
            Some(top) if on => top.inhibit_system_shortcuts(None::<&gtk::gdk::Event>),
            Some(top) => top.restore_system_shortcuts(),
            None => {}
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (c, k, r, h) = (ctx.clone(), key.clone(), record.clone(), help.clone());
    keys.connect_key_pressed(move |keys, _, code, held| {
        if !r.is_active() {
            return gtk::glib::Propagation::Proceed;
        }
        use gtk::gdk::ModifierType as M;
        // GTK counts keys from 8, the driver from 0.
        let pressed = c.read(|s| key_for_code(code.saturating_sub(8), &s.settings.catalog));
        let event = keys.current_event();
        let event = event.and_then(|e| e.downcast::<gtk::gdk::KeyEvent>().ok());
        if let Some(pressed) = pressed {
            let masks = [M::CONTROL_MASK, M::SUPER_MASK, M::ALT_MASK, M::SHIFT_MASK];
            let mut all: Vec<_> = MODIFIERS
                .iter()
                .zip(masks)
                .filter(|(_, mask)| held.contains(*mask))
                .map(|(name, _)| name.to_string())
                .collect();
            all.push(pressed);
            set_keys(&c, &k, join(all));
            r.set_active(false);
        } else if event.is_some_and(|e| !e.is_modifier()) {
            h.set_label(tr!("The driver cannot send that key. Try another one."));
        }
        gtk::glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    // On the other page or in a closed dialog, nobody expects it to listen.
    record.connect_unmap(|record| record.set_active(false));
    (record, help)
}

fn own_keys(ctx: &Ctx, dialog: &adw::Dialog, key: &Key) -> gtk::Widget {
    let part = |name: &'static str, text: &str, class: &str| {
        let (k, k2) = (key.clone(), key.clone());
        let is = move |s: &State| split(&action(s, &k).0).iter().any(|t| t == name);
        let button = chip(ctx, text, class, is, move |c| {
            let keys = c.read(|s| action(s, &k2).0);
            set_keys(c, &k2, toggle(&keys, name));
        });
        button.update_property(&[gtk::accessible::Property::Label(&key_name(name))]);
        button
    };
    let (record, help) = record(ctx, dialog, key);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    top.append(&help);
    top.append(&record);
    // Someone who typed it wants to see it, not to type into the next button.
    record.set_focus_on_click(false);

    let keyboard = gtk::Grid::builder().column_homogeneous(true).build();
    for (y, row) in KEYBOARD.iter().enumerate() {
        let mut x = 0;
        for (name, text, width) in *row {
            let text = tr(text);
            let place: gtk::Widget = if name.is_empty() {
                gtk::Box::builder()
                    .css_classes(["key"])
                    .tooltip_text(tr!("The driver cannot send this key"))
                    .build()
                    .upcast()
            } else {
                part(name, text, "key").upcast()
            };
            place.set_hexpand(true);
            keyboard.attach(&place, x, y as i32, *width, 1);
            x += width;
        }
    }
    // Too wide for a narrow window.
    let keyboard = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&keyboard)
        .build();

    let click = chips(
        columns(ctx),
        BUTTONS.map(|button| part(button, &key_name(button), "chip").upcast()),
    );
    let titled = |name: &str, widget: &gtk::Widget| {
        let name = soft(name);
        name.add_css_class("caption-heading");
        column(6, &[name.upcast_ref(), widget])
    };
    panel(&[
        top.upcast_ref(),
        keyboard.upcast_ref(),
        titled(tr!("Mouse button"), click.upcast_ref()).upcast_ref(),
        titled(tr!("More keys, like media keys"), &other_keys(ctx, key)).upcast_ref(),
    ])
}

fn other_keys(ctx: &Ctx, key: &Key) -> gtk::Widget {
    let is_shown = |k: &str| {
        let mut keys = KEYBOARD.iter().flat_map(|row| row.iter());
        BUTTONS.contains(&k) || keys.any(|(name, _, _)| *name == k)
    };
    let names: Rc<Vec<String>> = Rc::new(ctx.read(|s| {
        let all = s.settings.catalog.key_names.iter();
        all.filter(|k| !is_shown(k)).cloned().collect()
    }));
    let shown: Vec<String> = std::iter::once(tr!("None|key").to_string())
        .chain(names.iter().map(|k| key_name(k)))
        .collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    let list = gtk::DropDown::from_strings(&shown);
    list.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    list.set_enable_search(true);
    list.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
    list.set_halign(gtk::Align::Start);
    let (c, k, n) = (ctx.clone(), key.clone(), names.clone());
    list.connect_selected_notify(move |list| {
        if c.syncing.get() {
            return;
        }
        let keys = c.read(|s| action(s, &k).0);
        let chosen = n.get((list.selected() as usize).wrapping_sub(1));
        let old = split(&keys).into_iter().find(|t| n.contains(t));
        let keys = old.map_or(keys.clone(), |old| toggle(&keys, &old));
        set_keys(
            &c,
            &k,
            chosen.map_or(keys.clone(), |new| toggle(&keys, new)),
        );
    });
    let (l, k) = (list.clone(), key.clone());
    ctx.on_sync(move |s| {
        let keys = split(&action(s, &k).0);
        let at = names.iter().position(|n| keys.contains(n));
        l.set_selected(at.map_or(0, |i| i as u32 + 1));
    });
    list.upcast()
}

fn force_transition(ctx: &Ctx, fingers: u8) -> gtk::Widget {
    let title = tr!("When a click becomes a force click");
    let menu = gtk::DropDown::from_strings(&[
        tr!("Use default"),
        tr!("Replace the click"),
        tr!("Add to the click"),
    ]);
    menu.update_property(&[gtk::accessible::Property::Label(title)]);
    menu.set_halign(gtk::Align::Start);
    let content = column(6, &[heading(title).upcast_ref(), menu.upcast_ref()]);
    let out = panel(&[content.upcast_ref()]);
    let c = ctx.clone();
    menu.connect_selected_notify(move |menu| {
        if c.syncing.get() {
            return;
        }
        let mode = ["default", "cut", "continuous"].get(menu.selected() as usize);
        let key = c.read(|s| s.force_transition_key(fingers));
        if let (Some(key), Some(mode)) = (key, mode) {
            c.set(key, Value::text(mode));
        }
    });
    let panel = out.clone();
    ctx.on_sync(move |s| {
        let key = s.force_transition_key(fingers);
        panel.set_visible(key.is_some());
        if let Some(key) = key {
            menu.set_selected(match s.settings.keys(s.pad(), key) {
                "cut" => 1,
                "continuous" => 2,
                _ => 0,
            });
        }
    });
    out
}

/// Shown for actions with both a key and a mouse button.
fn pause(ctx: &Ctx, key: &Key, level: &'static str, fingers: Option<u8>) -> gtk::Widget {
    // What an action uses without a pause of its own.
    let shared = move |s: &State| match level {
        "click" => 0,
        "force" if fingers.is_some_and(|n| s.force_transition_mode(n) != "cut") => 0,
        _ => s.settings.int(s.pad(), "force.combo_stagger_ms"),
    };
    let title = heading(tr!("Pause between key and click"));
    title.set_hexpand(true);
    let back = gtk::Button::builder()
        .label(tr!("Use Shared"))
        .css_classes(["flat"])
        .build();
    let exact = gtk::SpinButton::with_range(0., 500., 5.);
    ignore_scroll(&exact);
    exact.update_property(&[gtk::accessible::Property::Label(tr!(
        "Pause in milliseconds"
    ))]);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for w in [
        title.upcast_ref::<gtk::Widget>(),
        back.upcast_ref(),
        exact.upcast_ref(),
        soft("ms").upcast_ref(),
    ] {
        top.append(w);
    }
    let text = soft("");
    let out = panel(&[column(4, &[top.upcast_ref(), text.upcast_ref()]).upcast_ref()]);
    let (c, k) = (ctx.clone(), key.clone());
    exact.connect_value_changed(move |exact| {
        if !c.syncing.get() {
            let keys = c.read(|s| action(s, &k).0);
            set_action(&c, &k, keys, Some(exact.value_as_int() as i64));
        }
    });
    let (c, k) = (ctx.clone(), key.clone());
    back.connect_clicked(move |_| {
        let keys = c.read(|s| action(s, &k).0);
        set_action(&c, &k, keys, None);
    });
    let (o, k) = (out.clone(), key.clone());
    ctx.on_sync(move |s| {
        let (keys, own) = action(s, &k);
        let (buttons, others): (Vec<_>, Vec<_>) = split(&keys)
            .into_iter()
            .partition(|t| BUTTONS.contains(&t.as_str()));
        o.set_visible(!buttons.is_empty() && !others.is_empty());
        back.set_visible(own.is_some());
        exact.set_value(own.unwrap_or_else(|| shared(s)) as f64);
        text.set_label(if own.is_some() {
            tr!("Only for this action.")
        } else {
            tr!("The pause from the Actions page. Change it here for this action only.")
        });
    });
    out.upcast()
}

fn seen_fingers(ctx: &Ctx, level: &'static str, n: u8) -> gtk::Widget {
    let key = format!("spoof.{level}.{n}");
    let row = gtk::Box::builder().spacing(8).homogeneous(true).build();
    let mut buttons: Vec<gtk::ToggleButton> = vec![];
    for seen in 1..=5u8 {
        let text = if seen == n {
            tr!("As it is").to_string()
        } else {
            seen.to_string()
        };
        let content = column(3, &[fingers_icon(seen, 46).upcast_ref()]);
        content.append(
            &gtk::Label::builder()
                .label(text)
                .wrap(true)
                .justify(gtk::Justification::Center)
                .css_classes(["caption"])
                .build(),
        );
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["choice", "finger"])
            .build();
        button.set_group(buttons.first());
        let (c, k) = (ctx.clone(), key.clone());
        button.connect_toggled(move |b| {
            if b.is_active() && !c.syncing.get() {
                c.set(&k, Value::Int(if seen == n { 0 } else { seen as i64 }));
            }
        });
        row.append(&button);
        buttons.push(button);
    }
    let text = gtk::Label::builder()
        .label(tr!("Also use the action of that number of fingers"))
        .wrap(true)
        .xalign(0.)
        .build();
    let follow = gtk::CheckButton::builder().child(&text).build();
    let note = soft(tr!("Applies to every action. Off is best for most people."));
    note.add_css_class("caption");
    let c = ctx.clone();
    follow.connect_toggled(move |f| {
        if !c.syncing.get() {
            c.set("spoof.actions_follow_spoof", Value::Bool(f.is_active()));
        }
    });
    let content = column(8, &[
        soft(tr!("Your desktop has its own gestures. Pretend to use a different number of fingers to trigger them, or to avoid them.")).upcast_ref(),
        row.upcast_ref(),
        follow.upcast_ref(),
        note.upcast_ref(),
    ]);
    content.add_css_class("panel");
    // Few need it, so it only opens by itself when it is in use.
    let out = adw::ExpanderRow::builder()
        .title(tr!("How many fingers should Linux see?"))
        .expanded(ctx.read(|s| s.settings.int(s.pad(), &key) != 0))
        .build();
    out.add_row(
        &gtk::ListBoxRow::builder()
            .child(&content)
            .activatable(false)
            .focusable(false)
            .build(),
    );
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&out);
    let before = Cell::new(false);
    ctx.on_sync(move |s| {
        let seen = match s.settings.int(s.pad(), &key) {
            0 => n as i64,
            v => v,
        };
        buttons
            .iter()
            .enumerate()
            .for_each(|(i, b)| b.set_active(i as i64 + 1 == seen));
        out.set_subtitle(&if seen == n as i64 {
            tr!("{count}, as it is", count = seen)
        } else {
            tr!("{count} instead of {real}", count = seen, real = n)
        });
        let on = s.settings.bool(s.pad(), "spoof.actions_follow_spoof");
        follow.set_active(on);
        // Stays once shown, so that it can be turned off again.
        before.set(before.get() || on || seen != n as i64);
        follow.set_visible(before.get());
        note.set_visible(before.get());
    });
    list.upcast()
}
