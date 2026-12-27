//! What each number of fingers does.

use super::widgets::*;
use super::{across, editor, Ctx};
use crate::actions::{action_name, finger_name, level_name, shortcut_hint, LEVELS};
use crate::draw::{dot, pad, round_rect, Color, Rect, Text};
use crate::settings::Value;
use crate::state::State;
use crate::trackpad::Pressure;
use adw::prelude::*;
use gtk::cairo::Context;
use std::f64::consts::{PI, TAU};

const GESTURES: [&str; 3] = ["tap_5", "pinch_in_5", "pinch_out_5"];

pub fn page(ctx: &Ctx) -> gtk::Widget {
    if_on(ctx, build)
}

/// A small trackpad with this many fingers on it.
pub fn fingers_icon(n: u8, width: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(width)
        .content_height(width * 64 / 100)
        .halign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        let c = Color(
            c.red() as f64,
            c.green() as f64,
            c.blue() as f64,
            c.alpha() as f64,
        );
        let (w, h) = (w as f64, h as f64);
        let r = Rect {
            x: 1.,
            y: 1.,
            w: w - 2.,
            h: h - 2.,
        };
        round_rect(cr, r, w * 0.09);
        c.alpha(0.55).set(cr);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
        for (x, y) in pad::hand(n) {
            let s = w / 160.;
            dot(cr, w / 2. + x * s, h / 2. + (y + 3.) * s, 9.5 * s, c);
        }
    });
    area
}

fn build(ctx: &Ctx) -> gtk::Widget {
    let trackpad = ctx.read(|s| s.pad().clone());
    let chooser = gtk::Box::builder().spacing(8).homogeneous(true).build();
    let mut buttons: Vec<gtk::ToggleButton> = vec![];
    let force = trackpad.pressure != Pressure::None;
    let levels: Vec<&'static str> = LEVELS
        .into_iter()
        .filter(|l| *l != "force" || force)
        .collect();
    for n in 1..=5u8 {
        let content = column(4, &[fingers_icon(n, 58).upcast_ref()]);
        content.append(&gtk::Label::new(Some(&n.to_string())));
        let pips = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::Center)
            .build();
        content.append(&pips);
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["card", "finger", "choice"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(finger_name(n))]);
        button.set_group(buttons.first());
        button.set_sensitive(n <= trackpad.fingers);
        let c = ctx.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                c.change(|s| s.fingers = n);
            }
        });
        let dots: Vec<_> = levels
            .iter()
            .map(|level| {
                let dot = gtk::Box::builder().css_classes(["dot", *level]).build();
                pips.append(&dot);
                (*level, dot)
            })
            .collect();
        ctx.on_sync(move |s| {
            for (level, dot) in &dots {
                let on =
                    s.action(level, n) != "none" && (*level != "force" || s.feel().force.is_some());
                dot.set_opacity(if on { 1. } else { 0.2 });
            }
        });
        chooser.append(&button);
        buttons.push(button);
    }
    ctx.on_sync(move |s| {
        for (i, b) in buttons.iter().enumerate() {
            b.set_active(s.fingers == i as u8 + 1);
        }
    });

    let area = gtk::DrawingArea::builder()
        .content_width(290)
        .content_height(225)
        .build();
    let name = tr!("Trackpad to press. Hold Space, and use the arrow keys to push harder.");
    area.update_property(&[gtk::accessible::Property::Label(name)]);
    area.set_cursor_from_name(Some("pointer"));
    let c = ctx.clone();
    area.set_draw_func(move |area, cr, w, h| {
        let t = area
            .frame_clock()
            .map_or(0., |f| f.frame_time() as f64 / 1000.);
        c.read(|s| draw_pad(cr, s, &c, w as f64, h as f64, t));
    });
    pressable(ctx, &area, 1.6);
    // One finger also moves the pointer, so it only counts on the picture.
    let click = gtk::GestureClick::new();
    let c = ctx.clone();
    click.connect_pressed(move |_, _, _, _| {
        if c.read(|s| s.press.touching) == 1 {
            c.show_fingers(1);
        }
    });
    area.add_controller(click);
    let hint = soft("");
    hint.set_justify(gtk::Justification::Center);
    hint.set_xalign(0.5);
    hint.set_yalign(0.);
    // As wide as the picture and three lines high, so that no text moves it.
    hint.set_max_width_chars(1);
    hint.set_height_request(58);
    let left = column(6, &[area.upcast_ref(), hint.upcast_ref()]);
    left.set_valign(gtk::Align::Center);
    left.set_halign(gtk::Align::Center);

    let rows = column(2, &[]);
    rows.set_hexpand(true);
    rows.set_valign(gtk::Align::Center);
    for level in &levels {
        rows.append(&level_row(ctx, level));
    }
    if !force {
        let none = soft(tr!(
            "This touchpad does not say how hard you press, so it has no force click."
        ));
        none.set_margin_start(30);
        none.set_margin_top(6);
        rows.append(&none);
    }
    if trackpad.supports("gesture.tap_time_ms") {
        let five = column(2, &[]);
        for gesture in GESTURES {
            five.append(&gesture_row(ctx, gesture));
        }
        // Keeps the room for them, so that nothing moves with other fingers.
        let stack = gtk::Stack::new();
        let empty = gtk::Box::default();
        stack.add_child(&empty);
        stack.add_child(&five);
        rows.append(&stack);
        ctx.on_sync(move |s| {
            stack.set_vhomogeneous(!s.narrow);
            match s.fingers {
                5 => stack.set_visible_child(&five),
                _ => stack.set_visible_child(&empty),
            }
        });
    }
    let both = gtk::Box::builder().spacing(16).build();
    both.append(&left);
    both.append(&rows);
    let b = both.clone();
    ctx.on_sync(move |s| b.set_orientation(across(s.narrow)));
    let main = panel(&[both.upcast_ref()]);

    let gestures = trackpad.supports("gesture.tap_time_ms").then(|| {
        let mut pinch = Slider::new(
            "gesture.pinch_distance_mm",
            tr!("How far to pinch"),
            (3, 30),
            (tr!("Tiny move"), tr!("Big move")),
            |_, _| {
                tr!("How far your fingers travel before a pinch counts. The picture is drawn to scale.")
                    .into()
            },
        );
        (pinch.curve, pinch.unit, pinch.part) = (Curve::Even, "mm", "pinch_in_5");
        let mut tap = Slider::new(
            "gesture.tap_time_ms",
            tr!("How quick a tap must be"),
            (100, 1000),
            (tr!("Very quick"), tr!("Slow is fine")),
            |_, _| {
                tr!("Raise it if your taps are missed. Lower it if resting your hand counts as a tap.")
                    .into()
            },
        );
        (tap.curve, tap.unit, tap.part) = (Curve::Even, "ms", "tap_5");
        panels(vec![panel(&[&pinch.build(ctx)]), panel(&[&tap.build(ctx)])])
    });

    let mut pause = Slider::new(
        "force.combo_stagger_ms",
        tr!("Pause between key and click"),
        (0, 500),
        (tr!("None|pause"), tr!("Half a second")),
        |_, _| {
            tr!("For actions that hold a key and then click, like Move window. Raise it if your desktop misses the key.").into()
        },
    );
    (pause.curve, pause.unit) = (Curve::Even, "ms");
    let mut every = vec![panel(&[&pause.build(ctx)])];
    if force {
        let replace: Picture = |cr, w, _, _| bars(cr, w, true);
        let add: Picture = |cr, w, _, _| bars(cr, w, false);
        let options = vec![
            Choice {
                values: vec![("force.transition_mode", Value::text("cut"))],
                title: tr!("Replace the click"),
                text: tr!("Let go of the click, then start the force action"),
                picture: Some(replace),
            },
            Choice {
                values: vec![("force.transition_mode", Value::text("continuous"))],
                title: tr!("Add to the click"),
                text: tr!("Keep the click held and add the force action"),
                picture: Some(add),
            },
        ];
        let title = tr!("When a click becomes a force click");
        every.insert(0, panel(&[&choices(ctx, title, "", None, options)]));
    }
    let every_title = heading(tr!("For every action"));
    let every = panels(every);

    let shown = gestures.clone();
    let update = move |s: &State| {
        area.queue_draw();
        let live = !s.is_demo() && s.pad().native.is_none();
        hint.set_label(match s.highlight {
            "tap_5" if s.fingers == 5 => tr!("Lift before the ring closes. Shown at half speed."),
            h if s.fingers == 5 && GESTURES.contains(&h) => {
                tr!("It counts when your fingers reach the blue ring.")
            }
            _ if s.press.pressure > 0. => match (s.press.level.force, s.press.level.click) {
                (true, _) => tr!("Force click"),
                (_, true) => tr!("Click"),
                _ => tr!("Resting"),
            },
            _ if live => tr!("Press your trackpad to see what it does."),
            _ => tr!("Hold to try. Slide down to push harder."),
        });
    };
    ctx.on_frame(update.clone());
    ctx.on_sync(move |s| {
        update(s);
        shown.iter().for_each(|g| g.set_visible(s.fingers == 5));
    });

    let text = if ctx.read(State::is_demo) {
        tr!("Pick how many fingers, then choose what each kind of touch does.")
    } else {
        tr!("Press the trackpad with some fingers or pick how many, then choose what each kind of touch does.")
    };
    let mut children: Vec<&gtk::Widget> = vec![chooser.upcast_ref(), &main];
    children.extend(gestures.as_ref());
    children.extend([every_title.upcast_ref::<gtk::Widget>(), &every]);
    super::widgets::page(
        ctx,
        tr!("What your fingers do"),
        text,
        "click.click_1",
        &children,
    )
}

fn bars(cr: &Context, w: f64, replace: bool) {
    let bar = |x: f64, y: f64, w: f64, c: u32| {
        round_rect(cr, Rect { x, y, w, h: 9. }, 3.);
        crate::draw::hex(c).set(cr);
        let _ = cr.fill();
    };
    bar(2., 2., if replace { w * 0.44 } else { w - 4. }, 0xd9634a);
    bar(w * 0.46, 14., w * 0.54 - 2., 0xa8486a);
}

struct Row {
    button: gtk::Button,
    sub: gtk::Label,
    own: gtk::Label,
    action: gtk::Label,
    keys: gtk::Label,
}

fn row(class: &str, title: &str) -> Row {
    let dot = gtk::Box::builder()
        .css_classes(["dot", class])
        .valign(gtk::Align::Center)
        .build();
    let sub = soft("");
    sub.add_css_class("caption");
    sub.set_yalign(0.);
    // Wraps before it takes the room of the action's name.
    let narrow = adw::Clamp::builder()
        .maximum_size(230)
        .tightening_threshold(230)
        .halign(gtk::Align::Start)
        .child(&sub)
        .build();
    let words = column(1, &[heading(title).upcast_ref(), narrow.upcast_ref()]);
    words.set_valign(gtk::Align::Center);
    words.set_hexpand(true);
    let own = gtk::Label::builder()
        .label(tr!("Only here"))
        .css_classes(["own"])
        .valign(gtk::Align::Center)
        .build();
    let action = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .halign(gtk::Align::End)
        .build();
    let keys = gtk::Label::builder()
        .css_classes(["keys"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::Center)
        .build();
    let does = column(4, &[action.upcast_ref(), keys.upcast_ref()]);
    does.set_valign(gtk::Align::Center);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    for w in [
        dot.upcast_ref::<gtk::Widget>(),
        words.upcast_ref(),
        own.upcast_ref(),
        does.upcast_ref(),
    ] {
        content.append(w);
    }
    let button = gtk::Button::builder()
        .child(&content)
        .css_classes(["flat", "action-row"])
        .build();
    Row {
        button,
        sub,
        own,
        action,
        keys,
    }
}

impl Row {
    fn show(&self, s: &State, key: &str, sub: &str) {
        let keys = s.settings.keys(s.pad(), key);
        self.sub.set_label(sub);
        self.own.set_visible(s.settings.is_own(s.pad(), key));
        self.action.set_label(&action_name(keys));
        self.action
            .set_css_classes(if keys == "none" { &["dim-label"] } else { &[] });
        let hint = shortcut_hint(keys);
        self.keys.set_visible(hint.is_some());
        self.keys.set_label(&hint.unwrap_or_default());
    }
}

fn level_row(ctx: &Ctx, level: &'static str) -> gtk::Widget {
    let row = row(level, level_name(level));
    let c = ctx.clone();
    row.button.connect_clicked(move |_| {
        editor::open(&c, level, Some(c.read(|s| s.fingers)));
    });
    let button = row.button.clone();
    let active = move |s: &State| {
        let now = &s.press.level;
        let cut = s.settings.keys(s.pad(), "force.transition_mode") == "cut";
        let on = s.press.pressure > 0.
            && [0, s.fingers].contains(&s.press.touching)
            && match level {
                "slide" => !now.click,
                "click" => now.click && !(now.force && cut),
                _ => now.force,
            };
        if on {
            button.add_css_class("on");
        } else {
            button.remove_css_class("on");
        }
    };
    ctx.on_frame(active.clone());
    let out = row.button.clone();
    ctx.on_sync(move |s| {
        let (runs, seen) = s.spoofed(level, s.fingers);
        let sub = match level {
            "slide" => tr!("On the pad, without pressing"),
            "click" if s.feel().switch => tr!("Press until the pad clicks"),
            "click" => tr!("Press until you feel the click"),
            _ if s.feel().force.is_none() => tr!("Turned off on the Feel page"),
            _ => tr!("Push harder, past the click"),
        };
        let mut sub = sub.to_string();
        if seen != s.fingers {
            sub = match seen {
                1 => tr!("{text}. Linux sees 1 finger", text = sub),
                n => tr!("{text}. Linux sees {count} fingers", text = sub, count = n),
            };
        }
        row.show(s, &format!("{level}.{level}_{runs}"), &sub);
        active(s);
    });
    out.upcast()
}

fn gesture_row(ctx: &Ctx, gesture: &'static str) -> gtk::Widget {
    let row = row("gesture", level_name(gesture));
    let c = ctx.clone();
    row.button
        .connect_clicked(move |_| editor::open(&c, gesture, None));
    points_at(ctx, &row.button, gesture);
    let out = row.button.clone();
    ctx.on_sync(move |s| {
        let sub = match gesture {
            "tap_5" => tr!("Touch with all five and lift"),
            "pinch_in_5" => tr!("Bring all five together"),
            _ => tr!("Move all five apart"),
        };
        row.show(s, &format!("gesture.{gesture}"), sub);
    });
    out.upcast()
}

fn draw_pad(cr: &Context, s: &State, ctx: &Ctx, w: f64, h: f64, t: f64) {
    let finish = s.finish(&s.pad().id);
    let glass = pad::flat(
        cr,
        s.pad(),
        finish,
        Rect {
            x: 2.,
            y: 2.,
            w: w - 4.,
            h: h - 4.,
        },
    );
    if s.fingers == 5 && GESTURES.contains(&s.highlight) {
        return gesture(cr, s, ctx, &glass, finish, t);
    }
    let pal = ctx.palette();
    let level = &s.press.level;
    let color = match (level.force, level.click) {
        (true, _) => Some(pal.force),
        (_, true) => Some(pal.click),
        _ => None,
    };
    let press = (s.press.pressure / s.feel().max).sqrt();
    let k = pad::hand_scale(s.pad());
    let fingers = match s.press.touching {
        0 => s.fingers,
        real => real,
    };
    for (x, y) in pad::hand(fingers) {
        pad::finger(cr, glass, finish, (x * k, y * k), press, color);
    }
    let shake = ctx.shake().filter(|_| !ctx.still());
    if let Some(shake) = shake.filter(|_| level.click) {
        let r = glass.r;
        round_rect(cr, r, 8. * glass.mm);
        pal.click.alpha(0.7 * (1. - shake.age / 320.)).set(cr);
        cr.set_line_width(3.);
        let _ = cr.stroke();
    }
}

/// Shows how a five-finger gesture is made, to scale.
fn gesture(
    cr: &Context,
    s: &State,
    ctx: &Ctx,
    glass: &pad::Glass,
    finish: crate::trackpad::Finish,
    t: f64,
) {
    let ink = pad::finger_color(glass, finish);
    let blue = if ink.0 > 0.5 {
        crate::draw::hex(0x7fb0ff)
    } else {
        crate::draw::hex(0x2f6fdb)
    };
    let (cx, cy, mm) = (
        glass.r.x + glass.r.w / 2.,
        glass.r.y + glass.r.h / 2.,
        glass.mm,
    );
    let k = pad::hand_scale(s.pad());
    let t = if ctx.still() { 1300. } else { t % 2600. };
    let ring = |r: f64, from: f64, to: f64, width: f64, c: Color| {
        cr.new_path();
        cr.arc(cx, cy, r * mm, from, to);
        c.set(cr);
        cr.set_line_width(width);
        let _ = cr.stroke();
    };
    let fingers = |r: f64, alpha: f64| {
        for deg in [152f64, 212., 256., 298., 342.] {
            let (sin, cos) = deg.to_radians().sin_cos();
            dot(
                cr,
                cx + cos * r * mm,
                cy + sin * r * mm,
                6.5 * mm * k,
                ink.alpha(alpha),
            );
        }
    };
    let say = |text: &str, c: Color| {
        Text::new((7. * mm).max(11.), c)
            .bold()
            .align(0.5)
            .draw(cr, cx, cy + 2.5 * mm, text)
    };
    if s.highlight == "tap_5" {
        let limit = s.settings.int(s.pad(), "gesture.tap_time_ms") as f64;
        let done = (t / 2. / limit).min(1.);
        let up = t / 2. > (limit * 0.6).min(500.);
        ring(50. * k, 0., TAU, 2.5, ink.alpha(0.15));
        ring(50. * k, -PI / 2., -PI / 2. + done * TAU, 2.5, blue);
        fingers(32. * k, if up { 0.2 } else { 0.92 });
        if up {
            say(tr!("Tap"), blue);
        }
        return;
    }
    let inward = s.highlight == "pinch_in_5";
    let way = s.settings.int(s.pad(), "gesture.pinch_distance_mm") as f64;
    let sign = if inward { -1. } else { 1. };
    let start = if inward { 42. * k } else { 18. * k };
    let f = ((t - 350.) / 900.).clamp(0., 1.);
    let r = start + sign * (way + 1.5) * f * f * (3. - 2. * f);
    let goal = start + sign * way;
    let hit = (r - start) * sign >= way;
    ring((start + goal) / 2., 0., TAU, way * mm, blue.alpha(0.2));
    ring(goal, 0., TAU, 1.5, blue);
    fingers(r, 0.92);
    if inward || hit {
        let text = if hit {
            level_name(s.highlight).to_string()
        } else {
            format!("{way} mm")
        };
        say(&text, if hit { blue } else { ink });
    }
}
