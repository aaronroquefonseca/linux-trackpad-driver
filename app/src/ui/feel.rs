//! Pressing: how hard, and how it buzzes.

use super::widgets::*;
use super::Ctx;
use crate::actions::action_name;
use crate::draw::{line, stage, Color};
use crate::press::{Event, Feel};
use crate::settings::{Value, STRAIGHT};
use crate::state::State;
use crate::trackpad::Pressure;
use adw::prelude::*;
use gtk::cairo::Context;

pub fn page(ctx: &Ctx) -> gtk::Widget {
    if_on(ctx, |ctx| {
        let (pressure, switch) = ctx.read(|s| (s.pad().pressure, s.feel().switch));
        match pressure {
            Pressure::Magic => magic(ctx),
            Pressure::Own { max, unit, default } if !switch => own(ctx, max, unit, default),
            _ => switch_only(ctx, pressure != Pressure::None),
        }
    })
}

/// Between the settings of one panel.
const GAP: i32 = 18;

fn try_it() -> &'static str {
    tr!("Press the pad to try your settings. Everything you change works right away.")
}

/// The picture follows the real trackpad.
fn is_live(s: &State) -> bool {
    !s.is_demo() && s.is_on(s.pad()) && s.pad().native.is_none()
}

fn magic(ctx: &Ctx) -> gtk::Widget {
    let presets = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    presets.append(&soft(tr!("Quick start")));
    let quick = [
        (tr!("Light and quiet"), Some((30, 2, true))),
        (tr!("Firm and crisp"), Some((64, 5, false))),
        (tr!("Silent"), Some((30, 0, true))),
    ];
    presets.append(&segments(ctx, &quick, preset, |ctx, preset| {
        let Some((press, buzz, soft)) = preset else {
            return;
        };
        ctx.set_many(&[
            ("click.sensitivity", Value::Int(press)),
            ("haptics.haptic", Value::Int(buzz)),
            ("haptics.quiet_click", Value::Bool(soft)),
            ("haptics.force_haptic", Value::Int(buzz * 2)),
            ("haptics.force_quiet_click", Value::Bool(soft)),
        ]);
    }));

    let p = presets.clone();
    ctx.on_sync(move |s| p.set_orientation(super::across(s.narrow)));

    let mut press = Slider::new(
        "click.sensitivity",
        tr!("How hard to press"),
        (1, 253),
        (tr!("Lightest"), tr!("Hardest")),
        |_, v| {
            match v {
                ..18 => tr!("So light that a resting finger may click by accident."),
                86.. => tr!("You need to push on purpose."),
                _ => tr!("Lower if clicks tire your finger, higher if they happen by accident."),
            }
            .into()
        },
    );
    (press.class, press.part) = ("click", "click");
    let mut buzz = Slider::new(
        "haptics.haptic",
        tr!("Buzz strength"),
        (0, 255),
        (tr!("Off|buzz"), tr!("Strongest")),
        |_, v| match v {
            0 => tr!("Off. Clicks still work, but you will not feel them.").into(),
            v => tr!(
                "{strength}. The bump you feel in a click.",
                strength = strength(v)
            ),
        },
    );
    (buzz.class, buzz.part, buzz.play) = ("click", "click-buzz", Some(Event::Click));
    let click = panel(&[
        &part_title("click", tr!("Click"), tr!("A normal press."), None),
        column(
            GAP,
            &[
                &press.build(ctx),
                &buzz.build(ctx),
                &style(ctx, "haptics.quiet_click", "click-buzz", Event::Click),
            ],
        )
        .upcast_ref(),
    ]);

    let force_on = gtk::Switch::new();
    label(&force_on, tr!("Force click"));
    turns_on(ctx, &force_on, "force.force_offset", 130);
    let mut deeper = Slider::new(
        "force.force_offset",
        tr!("How much harder than a click"),
        (1, 223),
        (tr!("A little"), tr!("A lot")),
        |s, v| {
            let needs = s.settings.int(s.pad(), "click.sensitivity") + v;
            match v {
                _ if needs > 253 => {
                    tr!(
                        "Too deep to reach. The pad can feel up to 253 and this needs {needs}.",
                        needs = needs
                    )
                }
                ..25 => tr!("Very close to a click, so it may happen by accident.").into(),
                _ => tr!("Lower if they are hard to reach, higher if they happen by accident.")
                    .into(),
            }
        },
    );
    (deeper.class, deeper.part) = ("force", "force");
    deeper.reset = Some(vec![("force.force_offset", Value::Int(130))]);
    let mut buzz = Slider::new(
        "haptics.force_haptic",
        tr!("Buzz strength"),
        (0, 255),
        (tr!("Off|buzz"), tr!("Strongest")),
        |_, v| match v {
            0 => tr!("Off. Force clicks still work.").into(),
            v => tr!("{strength}. A second bump.", strength = strength(v)),
        },
    );
    (buzz.class, buzz.part, buzz.play) = ("force", "force-buzz", Some(Event::Force));
    buzz.get = Box::new(|s| {
        let key = if follows_click(s) {
            "haptics.haptic"
        } else {
            "haptics.force_haptic"
        };
        s.settings.int(s.pad(), key)
    });
    let same = gtk::CheckButton::with_label(tr!("Same as click"));
    same.add_css_class("aside");
    let c = ctx.clone();
    same.connect_toggled(move |same| {
        if c.syncing.get() {
            return;
        }
        let now = c.read(|s| s.settings.int(s.pad(), "haptics.haptic"));
        let value = if same.is_active() {
            Value::text("click")
        } else {
            Value::Int(now)
        };
        c.set("haptics.force_haptic", value);
    });
    buzz.aside = Some(same.clone().upcast());
    let more = column(
        GAP,
        &[
            &deeper.build(ctx),
            &buzz.build(ctx),
            &style(ctx, "haptics.force_quiet_click", "force-buzz", Event::Force),
        ],
    );
    // Newer than the app's oldest driver.
    if ctx.read(|s| s.pad().supports("force.direct_rise")) {
        more.append(&straight(ctx));
    }
    let title = tr!("Push deeper for a second action.");
    let force = panel(&[
        &part_title(
            "force",
            tr!("Force click"),
            title,
            Some(force_on.upcast_ref()),
        ),
        more.upcast_ref(),
    ]);

    let mut margin = Slider::new(
        "click.margin",
        tr!("When a click lets go"),
        (0, 60),
        (tr!("Right away"), tr!("Well below")),
        |s, _| {
            let feel = s.feel();
            tr!(
                "A click starts at {start} and ends at {end}. Raise it if clicks repeat, or if you drop things while dragging.",
                start = feel.click, end = feel.release
            )
        },
    );
    margin.part = "release";
    let after = release_buzz(ctx);
    ctx.on_sync({
        let after = after.clone();
        move |s| {
            let on = s.settings.int(s.pad(), "force.force_offset") > 0;
            show_on(&force_on, on);
            more.set_visible(on);
            after.set_visible(on);
            same.set_active(follows_click(s));
        }
    });
    let letting_go = letting_go(ctx, &margin.build(ctx), Some(&after));
    self::page_with(
        ctx,
        try_it(),
        "click.sensitivity",
        &[
            presets.upcast_ref(),
            &picture(ctx),
            &panels(vec![click, force]),
            &letting_go,
        ],
    )
}

/// Turning it on brings back the last value, or `start`.
fn turns_on(ctx: &Ctx, switch: &gtk::Switch, key: &'static str, start: i64) {
    let c = ctx.clone();
    switch.connect_active_notify(move |switch| {
        if c.syncing.get() {
            return;
        }
        let (id, now) = c.read(|s| (s.pad().id.clone(), s.settings.int(s.pad(), key)));
        let mut lasts = c.last_on.borrow_mut();
        let last = lasts.entry((id, key)).or_insert(start);
        if now > 0 {
            *last = now;
        }
        let value = if switch.is_active() { *last } else { 0 };
        drop(lasts);
        c.set(key, Value::Int(value));
    });
}

/// Force clicks without the click before them. Closed, so that only those who
/// want to try it get to see it.
fn straight(ctx: &Ctx) -> gtk::Widget {
    let on = gtk::Switch::builder().valign(gtk::Align::Center).build();
    label(&on, tr!("Straight to a force click"));
    turns_on(ctx, &on, "force.direct_rise", STRAIGHT);
    let title = heading(tr!("Straight to a force click"));
    title.set_hexpand(true);
    let top = gtk::Box::builder().spacing(12).build();
    top.append(&title);
    top.append(&on);
    let text = soft(tr!("A fast press does only the force click, not the click before it. This is still being tested: some clicks come a little later, and it may change or go away."));
    let mut rise = Slider::new(
        "force.direct_rise",
        tr!("How fast to press"),
        (1, 100),
        (tr!("A little faster"), tr!("Much faster")),
        |_, _| {
            tr!("Lower if fast presses still click first, higher if normal clicks come late.")
                .into()
        },
    );
    rise.class = "force";
    // While it is off: what turning it on brings.
    let c = ctx.clone();
    rise.get = Box::new(
        move |s| match s.settings.int(s.pad(), "force.direct_rise") {
            0 => {
                let lasts = c.last_on.borrow();
                let last = lasts.get(&(s.pad().id.clone(), "force.direct_rise"));
                last.copied().unwrap_or(STRAIGHT)
            }
            rise => rise,
        },
    );
    rise.reset = Some(vec![("force.direct_rise", Value::Int(STRAIGHT))]);
    let mut deep = Slider::new(
        "force.direct_offset",
        tr!("How deep to press"),
        (1, 223),
        (tr!("A little"), tr!("A lot")),
        |s, v| {
            let int = |key| s.settings.int(s.pad(), key);
            let (click, force) = (int("click.sensitivity"), int("force.force_offset"));
            tr!(
                "A fast press does the force click at {fast}, others at {slow}.",
                fast = click + v.min(force),
                slow = click + force
            )
        },
    );
    deep.class = "force";
    // Always there, so that turning it on moves nothing.
    let more = column(GAP, &[&rise.build(ctx), &deep.build(ctx)]);
    let what = column(6, &[top.upcast_ref(), text.upcast_ref()]);
    let all = column(GAP, &[what.upcast_ref(), more.upcast_ref()]);
    let is_on = |s: &State| s.settings.int(s.pad(), "force.direct_rise") > 0;
    let section = folded(tr!("Experimental"), &all, ctx.read(is_on));
    ctx.on_sync(move |s| {
        show_on(&on, is_on(s));
        more.set_sensitive(is_on(s));
    });
    section
}

/// A touchpad with its own pressure units.
fn own(ctx: &Ctx, max: i64, unit: &'static str, default: (i64, i64)) -> gtk::Widget {
    let mut press = Slider::new(
        "touchpad.press_pressure",
        tr!("How hard to press"),
        (2, max),
        (tr!("Lightest"), tr!("Hardest")),
        |_, _| {
            tr!("Every touchpad measures pressure its own way. Set this a bit deeper than a resting finger gets.").into()
        },
    );
    (press.class, press.part, press.unit) = ("click", "click", unit);
    press.get = Box::new(|s| s.feel().click as i64);
    press.put = Box::new(move |s, v| {
        // Keeps the same distance to where it lets go, and force above it.
        let feel = s.feel();
        let release = (v - (feel.click - feel.release) as i64).clamp(1, v - 1);
        let mut values = thresholds(v, release);
        if feel.force.is_some_and(|f| f as i64 <= v) {
            values.push((
                "touchpad.force_pressure",
                Value::Int((v + max / 10).min(max)),
            ));
        }
        values
    });
    press.reset = Some(if default.0 > 0 {
        thresholds(0, 0)
    } else {
        suggested(max)
    });
    let title = part_title("click", tr!("Click"), tr!("A normal press."), None);
    let click_panel = column(14, &[&title, &press.build(ctx)]);
    if ctx.read(|s| s.pad().buzz) {
        let mut buzz = Slider::new(
            "touchpad.haptic_strength",
            tr!("Buzz strength"),
            (0, 100),
            (tr!("Off|buzz"), tr!("Strongest")),
            |_, v| match v {
                0 => tr!("Off. Clicks still work, but you will not feel them.").into(),
                _ => tr!("The bump you feel when a click happens. Force clicks use it too.").into(),
            },
        );
        (buzz.class, buzz.part, buzz.unit) = ("click", "click-buzz", "%");
        (buzz.curve, buzz.play) = (Curve::Even, Some(Event::Click));
        click_panel.append(&buzz.build(ctx));
    }
    if default.0 == 0 {
        click_panel.append(&by_pressure(ctx, max));
    }
    let click = panel(&[click_panel.upcast_ref()]);

    let force_on = gtk::Switch::new();
    label(&force_on, tr!("Force click"));
    let c = ctx.clone();
    force_on.connect_active_notify(move |switch| {
        if c.syncing.get() {
            return;
        }
        let feel = c.read(State::feel);
        let force = if switch.is_active() {
            (feel.click * 1.9).min((feel.click + feel.max) / 2.) as i64
        } else {
            0
        };
        // Force needs a click pressure that is set, not the pad's default.
        let mut values = thresholds(feel.click as i64, feel.release as i64);
        values.push(("touchpad.force_pressure", Value::Int(force)));
        c.set_many(&values);
    });
    let mut deep = Slider::new(
        "touchpad.force_pressure",
        tr!("How hard to push"),
        (3, max),
        (tr!("Just past a click"), tr!("Hardest")),
        |_, _| {
            tr!("Lower it if force clicks are hard to reach. Raise it if they happen by accident.")
                .into()
        },
    );
    (deep.class, deep.part, deep.unit) = ("force", "force", unit);
    deep.put = Box::new(|s, v| {
        let v = v.max(s.feel().click as i64 + 1);
        vec![("touchpad.force_pressure", Value::Int(v))]
    });
    let deep = deep.build(ctx);
    let text = tr!("Push deeper for a second action.");
    let force = panel(&[
        &part_title(
            "force",
            tr!("Force click"),
            text,
            Some(force_on.upcast_ref()),
        ),
        &deep,
    ]);

    let mut release = Slider::new(
        "touchpad.release_pressure",
        tr!("When a click lets go"),
        (1, max),
        (tr!("Almost lifted"), tr!("Right away")),
        |s, v| {
            tr!("A click starts at {start} and ends at {end}. Lower it if clicks repeat, or if you drop things while dragging.", start = s.feel().click, end = v)
        },
    );
    (release.part, release.unit) = ("release", unit);
    release.get = Box::new(|s| s.feel().release as i64);
    release.put = Box::new(|s, v| {
        let click = s.feel().click as i64;
        thresholds(click, v.min(click - 1))
    });
    release.reset = Some(if default.0 > 0 {
        thresholds(0, 0)
    } else {
        suggested(max)
    });
    let (buzz, mode) = ctx.read(|s| (s.pad().buzz, s.pad().supports("force.release_mode")));
    let after = match (buzz, mode) {
        (true, _) => Some(release_buzz(ctx)),
        (_, true) => Some(force_end(ctx)),
        _ => None,
    };
    let letting_go = letting_go(ctx, &release.build(ctx), after.as_ref());
    ctx.on_sync(move |s| {
        let on = s.feel().force.is_some();
        after.iter().for_each(|after| after.set_visible(on));
        show_on(&force_on, on);
        deep.set_visible(on);
    });
    page_with(
        ctx,
        try_it(),
        "touchpad.press_pressure",
        &[&picture(ctx), &panels(vec![click, force]), &letting_go],
    )
}

/// The pad's own switch clicks, so there is nothing to tune.
fn switch_only(ctx: &Ctx, pressure: bool) -> gtk::Widget {
    let text = if pressure {
        tr!("This touchpad clicks with its own switch. It also senses pressure, so it can click by pressure instead.")
    } else {
        tr!("This touchpad clicks with its own switch and does not say how hard you press. So there is no firmness, force click or buzz to set.")
    };
    let more = if pressure {
        let max = ctx.read(|s| s.feel().max.max(255.)) as i64;
        panel(&[&by_pressure(ctx, max)])
    } else {
        let what = column(2, &[
            heading(tr!("What you can change")).upcast_ref(),
            soft(tr!("What clicks, resting fingers and five-finger gestures do, and how the pointer moves.")).upcast_ref(),
        ]);
        what.set_hexpand(true);
        let go = gtk::Button::builder()
            .label(tr!("Open Actions"))
            .action_name("win.actions")
            .valign(gtk::Align::Center)
            .build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&what);
        row.append(&go);
        panel(&[row.upcast_ref()])
    };
    page_with(
        ctx,
        text,
        "touchpad.press_pressure",
        &[&picture(ctx), &more],
    )
}

fn by_pressure(ctx: &Ctx, max: i64) -> gtk::Widget {
    let words = column(2, &[
        heading(tr!("Click by pressure")).upcast_ref(),
        soft(tr!("Starts with a guess. Press the pad and move the lines in the picture until it feels right.")).upcast_ref(),
    ]);
    words.set_hexpand(true);
    let on = gtk::Switch::builder().valign(gtk::Align::Center).build();
    label(&on, tr!("Click by pressure"));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&words);
    row.append(&on);
    let c = ctx.clone();
    on.connect_active_notify(move |on| {
        let mut values = if on.is_active() {
            suggested(max)
        } else {
            thresholds(0, 0)
        };
        if !on.is_active() {
            values.push(("touchpad.force_pressure", Value::Int(0)));
        }
        c.set_many(&values);
    });
    ctx.on_sync(move |s| show_on(&on, !s.feel().switch));
    row.upcast()
}

fn thresholds(press: i64, release: i64) -> Vec<(&'static str, Value)> {
    vec![
        ("touchpad.press_pressure", Value::Int(press)),
        ("touchpad.release_pressure", Value::Int(release)),
    ]
}

/// A start for a pad whose pressures nobody measured yet.
fn suggested(max: i64) -> Vec<(&'static str, Value)> {
    thresholds(max * 35 / 100, max * 27 / 100)
}

fn preset(s: &State) -> Option<(i64, i64, bool)> {
    let pad = s.pad();
    let int = |key| s.settings.int(pad, key);
    let soft = s.settings.bool(pad, "haptics.quiet_click");
    Some((int("click.sensitivity"), int("haptics.haptic"), soft))
}

fn follows_click(s: &State) -> bool {
    matches!(
        s.settings.get(s.pad(), "haptics.force_haptic"),
        Value::Text(_)
    )
}

fn strength(v: i64) -> &'static str {
    match v {
        ..4 => tr!("Gentle"),
        4..10 => tr!("Medium"),
        10..45 => tr!("Strong"),
        _ => tr!("Very strong"),
    }
}

fn label(widget: &impl IsA<gtk::Accessible>, text: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(text)]);
}

fn page_with(ctx: &Ctx, text: &str, key: &'static str, children: &[&gtk::Widget]) -> gtk::Widget {
    super::widgets::page(ctx, tr!("Pressing and buzz"), text, key, children)
}

fn wave(cr: &Context, w: f64, h: f64, c: Color, soft: bool) {
    let steps = if soft { 48 } else { 14 };
    let points: Vec<_> = (0..=steps)
        .map(|i| {
            let f = i as f64 / steps as f64;
            let y = if soft {
                (-f * 2.8).exp() * (f * 13.7).sin()
            } else {
                (-f * 4.).exp() * [0., 1., 0., -1.][i % 4]
            };
            (2. + f * (w - 4.), h / 2. - y * h * 0.48)
        })
        .collect();
    line(cr, &points, 1.5, c);
}

fn style(ctx: &Ctx, key: &'static str, part: &'static str, event: Event) -> gtk::Widget {
    let option = |value, title, picture: Picture| Choice {
        values: vec![(key, Value::Bool(value))],
        title,
        text: "",
        picture: Some(picture),
    };
    let options = vec![
        option(true, tr!("Soft"), |cr, w, h, c| wave(cr, w, h, c, true)),
        option(false, tr!("Crisp"), |cr, w, h, c| wave(cr, w, h, c, false)),
    ];
    choices(ctx, tr!("Buzz style"), part, Some(event), options)
}

/// Below the other two and as wide as both, so its halves line up with them.
fn letting_go(ctx: &Ctx, margin: &gtk::Widget, after: Option<&gtk::Widget>) -> gtk::Widget {
    let halves = gtk::Box::builder().spacing(44).homogeneous(true).build();
    halves.append(margin);
    after.iter().for_each(|after| halves.append(*after));
    let h = halves.clone();
    ctx.on_sync(move |s| {
        h.set_orientation(super::across(s.narrow));
        h.set_homogeneous(!s.narrow);
        h.set_spacing(if s.narrow { GAP } else { 44 });
    });
    let text = tr!("What happens as you lift your finger.");
    let title = part_title("", tr!("Letting go"), text, None);
    panel(&[&title, halves.upcast_ref()])
}

/// For a pad without a buzz.
fn force_end(ctx: &Ctx) -> gtk::Widget {
    let option = |mode, title, text| Choice {
        values: vec![("force.release_mode", Value::text(mode))],
        title,
        text,
        picture: None,
    };
    let options = vec![
        option(
            "step",
            tr!("Back to the click"),
            tr!("It stays held until you lift"),
        ),
        option(
            "all",
            tr!("End the click too"),
            tr!("Everything lets go at once"),
        ),
    ];
    choices(ctx, tr!("When a force click ends"), "", None, options)
}

fn release_buzz(ctx: &Ctx) -> gtk::Widget {
    // Drivers up to 0.1.7 only have the first of these.
    let (single, mode) = ("haptics.single_release_haptic", "force.release_mode");
    let (has_mode, has_time) = ctx.read(|s| {
        let has = |key| s.pad().supports(key);
        (has(mode), has("haptics.single_release_ms"))
    });
    let option = |once, title, text| {
        let mut values = vec![(single, Value::Bool(once))];
        values.extend(has_mode.then(|| (mode, Value::text("step"))));
        Choice {
            values,
            title,
            text,
            picture: None,
        }
    };
    let mut options = vec![
        option(
            true,
            tr!("Once if quick"),
            tr!("Twice only if you pause before you lift"),
        ),
        option(
            false,
            tr!("Always twice"),
            tr!("When the force click ends, and when you lift"),
        ),
    ];
    if has_mode {
        let always = Choice {
            values: vec![(mode, Value::text("all"))],
            title: tr!("Always once"),
            text: tr!("The click ends together with the force click"),
            picture: None,
        };
        options.insert(1, always);
    }
    let title = tr!("Buzz after a force click");
    let out = column(GAP, &[&choices(ctx, title, "release-buzz", None, options)]);
    if has_time {
        let mut quick = Slider::new(
            "haptics.single_release_ms",
            tr!("Time to lift"),
            (50, 1000),
            (tr!("Quick"), tr!("Slow|time")),
            |_, v| {
                tr!("Lift within {time} ms after the force click ends to feel one buzz. Raise it if you feel two by accident.", time = v)
            },
        );
        (quick.unit, quick.part) = ("ms", "release-buzz");
        let quick = quick.build(ctx);
        out.append(&quick);
        ctx.on_sync(move |s| {
            let ends_click = s.settings.keys(s.pad(), mode) == "all";
            quick.set_visible(s.feel().one_release_ms.is_some() && !ends_click);
        });
    }
    out.upcast()
}

/// The press picture with its explanation, and lines to drag.
fn picture(ctx: &Ctx) -> gtk::Widget {
    let area = gtk::DrawingArea::builder()
        .content_height(stage::HEIGHT as i32)
        .content_width(290)
        .css_classes(["stage"])
        .build();
    label(
        &area,
        tr!("Trackpad to press. Hold Space, and use the arrow keys to push harder."),
    );
    let c = ctx.clone();
    area.set_draw_func(move |_, cr, w, _| {
        c.read(|s| {
            let feel = s.feel();
            let name = |level| match (feel.switch, action_name(s.action(level, 1))) {
                (true, _) => tr!("The pad's own switch").to_string(),
                (false, name) => name,
            };
            stage::Stage {
                pal: c.palette(),
                pad: s.pad(),
                finish: s.finish(&s.pad().id),
                feel: &feel,
                press: &s.press,
                highlight: s.highlight,
                names: [name("click"), name("force")],
                buzz: c.shake(),
                still: c.still(),
            }
            .draw(cr, w as f64)
        })
    });
    drag_lines(ctx, &area);
    pressable(ctx, &area, 1.);

    let says = gtk::Label::builder()
        .xalign(0.)
        .wrap(true)
        .hexpand(true)
        .use_markup(true)
        .build();
    let play = gtk::Button::builder().valign(gtk::Align::Center).build();
    let c = ctx.clone();
    play.connect_clicked(move |_| {
        c.state.borrow_mut().press.play();
        c.wake();
    });
    let row = gtk::Box::builder().spacing(12).height_request(44).build();
    row.append(&says);
    row.append(&play);
    let out = panel(&[area.upcast_ref(), row.upcast_ref()]);
    let update = move |s: &State| {
        area.queue_draw();
        says.set_markup(&describe(s, &s.feel()));
        // On a real one, the click on this button would be the last press.
        play.set_visible(!is_live(s) || !s.press.mine);
        play.set_label(if s.press.mine {
            tr!("Replay My Press")
        } else {
            tr!("Play Example")
        });
    };
    ctx.on_sync(update.clone());
    ctx.on_frame(update);
    out
}

fn describe(s: &State, feel: &Feel) -> String {
    let press = &s.press;
    let (title, text) = if press.replaying() {
        (
            tr!("Playing…"),
            tr!("Watch the line and the marks for each buzz.").to_string(),
        )
    } else if press.pressure > 0. {
        let held = |level| {
            tr!(
                "{action} is held.",
                action = action_name(s.action(level, 1))
            )
        };
        let (title, does) = if press.level.force {
            (tr!("Force click"), held("force"))
        } else if press.level.click {
            (tr!("Click"), held("click"))
        } else if press.level.ended {
            (
                tr!("Let go"),
                tr!("The click ended with the force click.").into(),
            )
        } else {
            (tr!("Resting"), tr!("Nothing is pressed yet.").into())
        };
        let text = if feel.switch {
            does
        } else {
            let unit = if feel.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", feel.unit)
            };
            let now = format!("{:.0}", press.pressure);
            let max = format!("{:.0}{unit}", feel.max);
            let how_hard = tr!("Pressure {now} of {max}.", now = now, max = max);
            tr!("{one} {two}", one = how_hard, two = does)
        };
        (title, text)
    } else if press.mine {
        let what = if feel.force.is_some_and(|f| press.peak >= f) {
            tr!("That was a force click.")
        } else if press.peak >= feel.click {
            tr!("That was a click.")
        } else {
            tr!("Too light to click.")
        };
        (
            tr!("Your press."),
            tr!(
                "{one} {two}",
                one = what,
                two = tr!("The line on the left shows it.")
            ),
        )
    } else {
        let text = tr!(
            "Slide down while holding to push harder. The line on the left shows an example press."
        );
        if is_live(s) {
            let text =
                tr!("The line on the left follows your finger. Now it shows an example press.");
            (tr!("Press your trackpad."), text.into())
        } else {
            (tr!("Hold the pad on the right."), text.into())
        }
    };
    format!("<b>{title}</b> {}", gtk::glib::markup_escape_text(&text))
}

/// Lets the click and force lines be dragged up and down.
fn drag_lines(ctx: &Ctx, area: &gtk::DrawingArea) {
    let drag = gtk::GestureDrag::new();
    let held = std::rc::Rc::new(std::cell::Cell::new(None::<(Event, f64)>));
    let (c, h) = (ctx.clone(), held.clone());
    drag.connect_drag_begin(move |drag, x, y| {
        let w = drag.widget().map_or(0., |w| w.width() as f64);
        let handle = c.read(|s| stage::handle_at(w, &s.feel(), x, y));
        h.set(handle.map(|e| (e, y)));
        if handle.is_none() {
            drag.set_state(gtk::EventSequenceState::Denied);
        }
    });
    let (c, h) = (ctx.clone(), held.clone());
    drag.connect_drag_update(move |_, _, dy| {
        let Some((event, y)) = h.get() else { return };
        let values = c.read(|s| {
            let feel = s.feel();
            let p = stage::pressure_at(y + dy, feel.max).round() as i64;
            let max = feel.max as i64;
            match (s.pad().pressure, event) {
                (Pressure::Magic, Event::Click) => {
                    vec![("click.sensitivity", Value::Int(p.clamp(1, max)))]
                }
                (Pressure::Magic, _) => {
                    let room = max - feel.click as i64;
                    let offset = (p - feel.click as i64).max(3).min(room);
                    vec![("force.force_offset", Value::Int(offset))]
                }
                (_, Event::Click) => {
                    let top = feel.force.map_or(max, |f| f as i64 - 1);
                    let p = p.min(top).max(2);
                    let release = (p - (feel.click - feel.release) as i64).clamp(1, p - 1);
                    thresholds(p, release)
                }
                _ => vec![(
                    "touchpad.force_pressure",
                    Value::Int(p.min(max).max(feel.click as i64 + 1)),
                )],
            }
        });
        c.set_many(&values);
        c.highlight(if event == Event::Click {
            "click"
        } else {
            "force"
        });
    });
    let c = ctx.clone();
    drag.connect_end(move |_, _| {
        if held.take().is_some() {
            c.highlight("");
        }
    });
    area.add_controller(drag);

    let motion = gtk::EventControllerMotion::new();
    let c = ctx.clone();
    motion.connect_motion(move |motion, x, y| {
        let Some(area) = motion.widget() else { return };
        let on_line = c.read(|s| stage::handle_at(area.width() as f64, &s.feel(), x, y).is_some());
        area.set_cursor_from_name(Some(if on_line { "ns-resize" } else { "pointer" }));
    });
    area.add_controller(motion);
}
