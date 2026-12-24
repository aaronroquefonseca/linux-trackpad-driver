//! Choosing an action: common ones, a typed shortcut, or any key.

use super::actions::fingers_icon;
use super::widgets::*;
use super::Ctx;
use crate::actions::{
    action_name, finger_name, join, key_for_code, key_name, level_name, shortcut_hint, split,
    BUTTONS, COMMON, MODIFIERS,
};
use crate::settings::Value;
use crate::state::State;
use adw::prelude::*;
use std::cell::Cell;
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
    let title = format!("{}, {name}", finger_name(fingers.unwrap_or(5)));
    ctx.dialog(&title, |ctx, dialog| {
        let page = column(20, &[]);
        page.add_css_class("page");
        page.append(&current(ctx, dialog, &key));
        page.append(&common(ctx, level, &key));
        page.append(&own_keys(ctx, &key));
        page.append(&pause(ctx, &key));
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

/// The action now, and a button to type a new one.
fn current(ctx: &Ctx, dialog: &adw::Dialog, key: &Key) -> gtk::Widget {
    let name = gtk::Label::builder()
        .css_classes(["title-3"])
        .wrap(true)
        .xalign(0.)
        .build();
    let hint = gtk::Label::builder()
        .css_classes(["keys"])
        .valign(gtk::Align::Center)
        .build();
    let record = gtk::ToggleButton::builder()
        .label("Type a Shortcut")
        .halign(gtk::Align::End)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.append(&name);
    row.append(&hint);
    row.append(&record);
    let help = soft("If your desktop catches the keys first, build the shortcut below.");
    help.add_css_class("caption");
    help.set_visible(false);
    let k = key.clone();
    ctx.on_sync(move |s| {
        let (keys, _) = action(s, &k);
        name.set_label(&action_name(&keys));
        let keys = shortcut_hint(&keys);
        hint.set_visible(keys.is_some());
        hint.set_label(&keys.unwrap_or_default());
    });

    let (c, h) = (ctx.clone(), help.clone());
    record.connect_toggled(move |record| {
        let on = record.is_active();
        record.set_label(if on {
            "Press the Keys Now"
        } else {
            "Type a Shortcut"
        });
        h.set_visible(on);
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
    let (c, k, r) = (ctx.clone(), key.clone(), record.clone());
    keys.connect_key_pressed(move |_, _, code, held| {
        if !r.is_active() {
            return gtk::glib::Propagation::Proceed;
        }
        use gtk::gdk::ModifierType as M;
        // GTK counts keys from 8, the driver from 0.
        let pressed = c.read(|s| key_for_code(code.saturating_sub(8), &s.settings.catalog));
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
        }
        gtk::glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    dialog.connect_closed(move |_| record.set_active(false));
    column(4, &[row.upcast_ref(), help.upcast_ref()]).upcast()
}

fn chips() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(12)
        .column_spacing(6)
        .row_spacing(6)
        .hexpand(true)
        .build()
}

/// A button that is on while `is` holds.
fn chip(
    ctx: &Ctx,
    text: &str,
    is: impl Fn(&State) -> bool + 'static,
    set: impl Fn(&Ctx, bool) + 'static,
) -> gtk::Widget {
    let chip = gtk::ToggleButton::builder()
        .label(text)
        .css_classes(["chip"])
        .halign(gtk::Align::Start)
        .build();
    let c = ctx.clone();
    chip.connect_toggled(move |chip| {
        if !c.syncing.get() {
            set(&c, chip.is_active());
            // Pressing the chosen one again changes nothing, so show it as on.
            c.sync();
        }
    });
    let b = chip.clone();
    ctx.on_sync(move |s| b.set_active(is(s)));
    let slot = gtk::FlowBoxChild::builder()
        .child(&chip)
        .focusable(false)
        .build();
    slot.upcast()
}

fn common(ctx: &Ctx, level: &str, key: &Key) -> gtk::Widget {
    let choice = |text: &str, keys: &'static str| {
        let (k, k2) = (key.clone(), key.clone());
        chip(
            ctx,
            text,
            move |s| action(s, &k).0 == keys,
            move |c, _| set_keys(c, &k2, keys.into()),
        )
    };
    let out = column(10, &[]);
    let mut groups = vec![("", vec![choice("Nothing", "none")])];
    if level == "click" || level == "force" {
        groups[0].1.push(choice("Only a buzz", "empty"));
    }
    for (name, actions) in COMMON {
        groups.push((
            name,
            actions.iter().map(|a| choice(&action_name(a), a)).collect(),
        ));
    }
    for (name, items) in groups {
        let label = soft(name);
        label.set_width_chars(9);
        label.set_valign(gtk::Align::Start);
        label.set_margin_top(6);
        let flow = chips();
        items.iter().for_each(|i| flow.append(i));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&label);
        row.append(&flow);
        out.append(&row);
    }
    out.upcast()
}

fn own_keys(ctx: &Ctx, key: &Key) -> gtk::Widget {
    let part = |name: &'static str| {
        let (k, k2) = (key.clone(), key.clone());
        chip(
            ctx,
            &key_name(name),
            move |s| split(&action(s, &k).0).iter().any(|t| t == name),
            move |c, on| {
                let mut keys = c.read(|s| split(&action(s, &k2).0));
                keys.retain(|t| t != name);
                if on {
                    keys.push(name.into());
                }
                set_keys(c, &k2, join(keys));
            },
        )
    };
    let hold = chips();
    MODIFIERS.iter().for_each(|m| hold.append(&part(m)));
    let click = chips();
    BUTTONS.iter().for_each(|b| click.append(&part(b)));

    let is_main = |k: &str| !MODIFIERS.contains(&k) && !BUTTONS.contains(&k);
    let names: Rc<Vec<String>> = Rc::new(ctx.read(|s| {
        let all = s.settings.catalog.key_names.iter();
        all.filter(|k| is_main(k)).cloned().collect()
    }));
    let shown: Vec<String> = std::iter::once("No other key".to_string())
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
        let mut keys = c.read(|s| split(&action(s, &k).0));
        keys.retain(|t| !is_main(t));
        if let Some(name) = n.get((list.selected() as usize).wrapping_sub(1)) {
            keys.push(name.clone());
        }
        set_keys(&c, &k, join(keys));
    });
    let (l, k) = (list.clone(), key.clone());
    ctx.on_sync(move |s| {
        let keys = split(&action(s, &k).0);
        let at = names.iter().position(|n| keys.contains(n));
        l.set_selected(at.map_or(0, |i| i as u32 + 1));
    });

    let grid = gtk::Grid::builder()
        .row_spacing(10)
        .column_spacing(8)
        .margin_top(10)
        .build();
    let rows: [(&str, &gtk::Widget); 3] = [
        ("Hold", hold.upcast_ref()),
        ("Key", list.upcast_ref()),
        ("Mouse", click.upcast_ref()),
    ];
    for (i, (name, widget)) in rows.into_iter().enumerate() {
        let label = soft(name);
        label.set_width_chars(9);
        grid.attach(&label, 0, i as i32, 1, 1);
        grid.attach(widget, 1, i as i32, 1, 1);
    }
    gtk::Expander::builder()
        .label("Build your own from any key")
        .child(&grid)
        .build()
        .upcast()
}

/// Shown for actions with both a key and a mouse button.
fn pause(ctx: &Ctx, key: &Key) -> gtk::Widget {
    // What an action uses without a pause of its own.
    fn shared(s: &State, key: &str) -> i64 {
        let cut = s.settings.keys(s.pad(), "force.transition_mode") == "cut";
        if key.starts_with("click") || (key.starts_with("force") && !cut) {
            0
        } else {
            s.settings.int(s.pad(), "force.combo_stagger_ms")
        }
    }
    let title = heading("Pause between key and click");
    title.set_hexpand(true);
    let back = gtk::Button::builder()
        .label("Use Shared")
        .css_classes(["flat"])
        .build();
    let exact = gtk::SpinButton::with_range(0., 500., 5.);
    ignore_scroll(&exact);
    exact.update_property(&[gtk::accessible::Property::Label("Pause in milliseconds")]);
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
    let out = column(4, &[top.upcast_ref(), text.upcast_ref()]);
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
        exact.set_value(own.unwrap_or_else(|| shared(s, &k(s))) as f64);
        text.set_label(if own.is_some() {
            "Only for this action."
        } else {
            "The pause from the Actions page. Change it here for this action only."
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
            "As it is".to_string()
        } else {
            seen.to_string()
        };
        let content = column(3, &[fingers_icon(seen, 46).upcast_ref()]);
        content.append(
            &gtk::Label::builder()
                .label(text)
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
    let follow = gtk::CheckButton::with_label("Also use the action of that number of fingers");
    let note = soft("Applies to every action. Off is best for most people.");
    note.add_css_class("caption");
    let c = ctx.clone();
    follow.connect_toggled(move |f| {
        if !c.syncing.get() {
            c.set("spoof.actions_follow_spoof", Value::Bool(f.is_active()));
        }
    });
    let out = column(8, &[
        heading("How many fingers should Linux see?").upcast_ref(),
        soft("Your desktop has its own gestures. Pretend to use a different number of fingers to trigger them, or to avoid them.").upcast_ref(),
        row.upcast_ref(),
        follow.upcast_ref(),
        note.upcast_ref(),
    ]);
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
        let on = s.settings.bool(s.pad(), "spoof.actions_follow_spoof");
        follow.set_active(on);
        // Stays once shown, so that it can be turned off again.
        before.set(before.get() || on || seen != n as i64);
        follow.set_visible(before.get());
        note.set_visible(before.get());
    });
    out.upcast()
}
