//! Controls the pages share.

use super::Ctx;
use crate::draw::Color;
use crate::press::Event;
use crate::settings::Value;
use crate::state::State;
use adw::prelude::*;
use gtk::cairo::Context;
use gtk::glib;

pub fn soft(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        // Only the width it asks for, so that panels fit side by side.
        .max_width_chars(40)
        .css_classes(["dim-label"])
        .build()
}

/// Lets the page scroll when the mouse is over a control, instead of changing
/// its value.
pub fn ignore_scroll(widget: &impl IsA<gtk::Widget>) {
    let controllers = widget.observe_controllers();
    let all: Vec<_> = (0..controllers.n_items())
        .filter_map(|i| {
            controllers
                .item(i)
                .and_downcast::<gtk::EventControllerScroll>()
        })
        .collect();
    all.iter().for_each(|c| widget.remove_controller(c));
}

pub fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .max_width_chars(18)
        .css_classes(["heading"])
        .build()
}

pub fn column(spacing: i32, children: &[&gtk::Widget]) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    children.iter().for_each(|c| column.append(*c));
    column
}

/// Something few people need, under a title that opens it.
pub fn folded(title: &str, child: &gtk::Box, is_open: bool) -> gtk::Widget {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    line.append(&gtk::Image::from_icon_name("pan-end-symbolic"));
    line.append(&gtk::Label::new(Some(title)));
    let button = gtk::ToggleButton::builder()
        .child(&line)
        .active(is_open)
        .css_classes(["flat", "fold"])
        .build();
    child.set_margin_top(10);
    let inside = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .transition_duration(250)
        .reveal_child(is_open)
        .child(child)
        .build();
    let tell = |button: &gtk::ToggleButton| {
        let is_open = button.is_active();
        button.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    };
    tell(&button);
    button.connect_toggled(tell);
    button
        .bind_property("active", &inside, "reveal-child")
        .build();
    column(0, &[button.upcast_ref(), inside.upcast_ref()]).upcast()
}

/// A list of things to open, each a title, a text and an icon.
pub fn entries<const N: usize>(
    entries: [(&str, &str, &str); N],
) -> (gtk::ListBox, [adw::ActionRow; N]) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let rows = entries.map(|(title, text, icon)| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(text)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name(icon));
        list.append(&row);
        row
    });
    (list, rows)
}

pub fn panel(children: &[&gtk::Widget]) -> gtk::Widget {
    let panel = column(14, children);
    panel.add_css_class("card");
    panel.add_css_class("panel");
    panel.upcast()
}

/// Panels side by side, or below each other when the window is narrow.
pub fn panels(children: Vec<gtk::Widget>) -> gtk::Widget {
    let flow = gtk::FlowBox::builder()
        .homogeneous(true)
        .max_children_per_line(2)
        .column_spacing(12)
        .row_spacing(12)
        .selection_mode(gtk::SelectionMode::None)
        .build();
    for child in children {
        // A natural width that lets two fit in the default window.
        child.set_size_request(320, -1);
        let slot = gtk::FlowBoxChild::builder()
            .child(&child)
            .focusable(false)
            .build();
        flow.append(&slot);
    }
    flow.upcast()
}

/// A page: its title, whom it applies to, and its content.
pub fn page(
    ctx: &Ctx,
    title: &str,
    text: &str,
    key: &'static str,
    children: &[&gtk::Widget],
) -> gtk::Widget {
    let page = column(12, &[]);
    page.add_css_class("page");
    let title = gtk::Label::builder()
        .label(title)
        .xalign(0.)
        .css_classes(["title-2"])
        .build();
    let reach = soft("");
    let top = column(
        2,
        &[
            title.upcast_ref(),
            soft(text).upcast_ref(),
            reach.upcast_ref(),
        ],
    );
    page.append(&top);
    children.iter().for_each(|c| page.append(*c));
    ctx.on_sync(move |s| {
        let text = s.reach_text(key);
        reach.set_visible(text.is_some());
        reach.set_label(&text.unwrap_or_default());
    });
    page.upcast()
}

/// Shown instead of a page while Linux handles the trackpad by itself.
pub fn if_on(ctx: &Ctx, page: fn(&Ctx) -> gtk::Widget) -> gtk::Widget {
    let (on, trackpad) = ctx.read(|s| (s.is_on(s.pad()), s.pad().clone()));
    if on {
        return page(ctx);
    }
    let status = adw::StatusPage::builder()
        .icon_name("input-touchpad-symbolic")
        .title(glib::markup_escape_text(&tr!(
            "Linux Handles {trackpad}",
            trackpad = trackpad.title()
        )))
        .vexpand(true)
        .build();
    if let Some(native) = trackpad.native.filter(|n| n.unsupported) {
        let text = tr!(
            "The driver cannot use this touchpad. {reason}",
            reason = native.detail
        );
        status.set_description(Some(&glib::markup_escape_text(&text)));
        return status.upcast();
    }
    let button = gtk::Button::builder()
        .label(tr!("Turn On"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let c = ctx.clone();
    button.connect_clicked(move |_| turn_on(&c, true));
    // One switch for all of them. If it is on, only this touchpad is off.
    let is_shared = !ctx.read(|s| s.settings.bool(s.pad(), "enhanced_clicks"));
    status.set_description(Some(if is_shared {
        tr!("Turn it on to use your clicks, actions and pointer settings. This turns on all your Magic Trackpads.")
    } else {
        tr!("Turn it on to use your clicks, actions and pointer settings on it.")
    }));
    status.set_child(Some(&button));
    status.upcast()
}

pub fn turn_on(ctx: &Ctx, on: bool) {
    let pad = ctx.read(|s| s.pad().clone());
    ctx.change(|s| {
        let mut values = vec![];
        if pad.model.is_magic() || on {
            values.push(("enhanced_clicks", Value::Bool(on)));
        }
        if !pad.model.is_magic() {
            let name = if on { &pad.kernel_name } else { "" };
            values.push(("touchpad.device", Value::text(name)));
        }
        // Valid in every driver, so there is no problem to show.
        let _ = s.set(&values);
    });
}

/// Buttons joined together, one of them on.
pub fn segments<T: Copy + PartialEq + 'static>(
    ctx: &Ctx,
    options: &[(&str, T)],
    get: impl Fn(&State) -> T + 'static,
    set: impl Fn(&Ctx, T) + Clone + 'static,
) -> gtk::Box {
    let row = gtk::Box::builder()
        .css_classes(["linked", "segments"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .build();
    let mut buttons: Vec<(gtk::ToggleButton, T)> = vec![];
    for (name, value) in options {
        let button = gtk::ToggleButton::with_label(name);
        button.set_group(buttons.first().map(|b| &b.0));
        let (c, set, value) = (ctx.clone(), set.clone(), *value);
        button.connect_toggled(move |b| {
            if b.is_active() && !c.syncing.get() {
                set(&c, value);
            }
        });
        row.append(&button);
        buttons.push((button, value));
    }
    ctx.on_sync(move |s| {
        let now = get(s);
        buttons.iter().for_each(|(b, v)| b.set_active(*v == now));
    });
    row
}

/// Reports which part of the picture a control is about.
pub fn points_at(ctx: &Ctx, widget: &impl IsA<gtk::Widget>, part: &'static str) {
    if part.is_empty() {
        return;
    }
    let hover = gtk::EventControllerMotion::new();
    let c = ctx.clone();
    hover.connect_enter(move |_, _, _| c.highlight(part));
    let c = ctx.clone();
    hover.connect_leave(move |_| c.highlight(""));
    widget.add_controller(hover);
    let focus = gtk::EventControllerFocus::new();
    let c = ctx.clone();
    focus.connect_enter(move |_| c.highlight(part));
    let c = ctx.clone();
    focus.connect_leave(move |_| c.highlight(""));
    widget.add_controller(focus);
}

/// "Only here" when the trackpad has its own value, and a way back to the default.
fn origin(ctx: &Ctx, keys: Vec<&'static str>, reset: Vec<(&'static str, Value)>) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    let own = gtk::Button::builder()
        .label(tr!("Only here"))
        .tooltip_text(tr!(
            "This trackpad has its own value. Press to use the shared one."
        ))
        .valign(gtk::Align::Center)
        .css_classes(["flat", "own"])
        .build();
    let (c, k) = (ctx.clone(), keys.clone());
    own.connect_clicked(move |_| {
        c.change(|s| {
            let pad = s.pad().clone();
            k.iter()
                .for_each(|key| s.settings.drop_own(&pad, Some(key)));
        })
    });
    row.append(&own);
    let back = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(tr!("Reset to the default"))
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular", "small"])
        .build();
    let (c, values) = (ctx.clone(), reset.clone());
    back.connect_clicked(move |_| c.set_many(&values));
    row.append(&back);
    ctx.on_sync(move |s| {
        let is_own = keys.iter().any(|k| s.settings.is_own(s.pad(), k));
        own.set_visible(is_own);
        // Two panels only fit side by side with one of them.
        back.set_visible(!is_own);
        let changed = reset.iter().any(|(k, v)| s.settings.get(s.pad(), k) != v);
        // Keeps its space, so the row does not jump.
        back.set_opacity(if changed { 1. } else { 0. });
        back.set_sensitive(changed);
    });
    row
}

/// Shows `on` on a switch. Only when it differs: setting one that slides to
/// where it was would stop it halfway, and lose the click.
pub fn show_on(switch: &impl IsA<gtk::glib::Object>, on: bool) {
    if switch.property::<bool>("active") != on {
        switch.set_property("active", on);
    }
}

/// How a slider spreads its values.
#[derive(Clone, Copy)]
pub enum Curve {
    Even,
    /// More room for small values.
    Low,
    /// Equal steps multiply.
    Times,
}

impl Curve {
    fn place(self, v: f64, (a, b): (f64, f64)) -> f64 {
        match self {
            Curve::Even => (v - a) / (b - a),
            Curve::Low => ((v - a) / (b - a)).max(0.).sqrt(),
            Curve::Times => (v / a).ln() / (b / a).ln(),
        }
        .clamp(0., 1.)
    }
    fn value(self, f: f64, (a, b): (f64, f64)) -> i64 {
        let v = match self {
            Curve::Even => a + f * (b - a),
            Curve::Low => a + f * f * (b - a),
            Curve::Times => a * (b / a).powf(f),
        };
        v.round() as i64
    }
}

type Help = Box<dyn Fn(&State, i64) -> String>;
type Get = Box<dyn Fn(&State) -> i64>;
type Put = Box<dyn Fn(&State, i64) -> Vec<(&'static str, Value)>>;

pub struct Slider {
    pub key: &'static str,
    pub title: &'static str,
    pub range: (i64, i64),
    pub curve: Curve,
    pub ends: (&'static str, &'static str),
    pub unit: &'static str,
    pub class: &'static str,
    /// The part of the picture it is about.
    pub part: &'static str,
    pub play: Option<Event>,
    pub help: Help,
    /// Beside the help.
    pub aside: Option<gtk::Widget>,
    /// Where the value comes from and goes, when it is not just `key`.
    pub get: Get,
    pub put: Put,
    pub reset: Option<Vec<(&'static str, Value)>>,
}

impl Slider {
    pub fn new(
        key: &'static str,
        title: &'static str,
        range: (i64, i64),
        ends: (&'static str, &'static str),
        help: impl Fn(&State, i64) -> String + 'static,
    ) -> Self {
        Slider {
            key,
            title,
            range,
            curve: Curve::Low,
            ends,
            unit: "",
            class: "",
            part: "",
            play: None,
            help: Box::new(help),
            aside: None,
            get: Box::new(move |s| s.settings.int(s.pad(), key)),
            put: Box::new(move |_, v| vec![(key, Value::Int(v))]),
            reset: None,
        }
    }

    pub fn build(self, ctx: &Ctx) -> gtk::Widget {
        let range = (self.range.0 as f64, self.range.1 as f64);
        let curve = self.curve;
        let title = heading(self.title);
        title.set_hexpand(true);
        let top = gtk::Box::builder().spacing(6).build();
        top.append(&title);
        let default = ctx.read(|s| s.settings.catalog.specs[self.key].default.clone());
        let reset = self.reset.unwrap_or(vec![(self.key, default)]);
        // A start that fits most people.
        let start = reset.iter().find_map(|(key, value)| match value {
            Value::Int(v @ 1..) if *key == self.key => Some(*v as f64),
            _ => None,
        });
        top.append(&origin(ctx, vec![self.key], reset));
        let exact = gtk::SpinButton::with_range(range.0, range.1, 1.);
        exact.set_valign(gtk::Align::Center);
        exact.set_width_chars(4);
        exact.add_css_class("exact");
        let name = tr!("{setting}, exact value", setting = self.title);
        exact.update_property(&[gtk::accessible::Property::Label(&name)]);
        top.append(&exact);
        if !self.unit.is_empty() {
            top.append(&soft(self.unit));
        }
        if let Some(event) = self.play {
            let play = gtk::Button::builder()
                .label(tr!("Feel It"))
                .valign(gtk::Align::Center)
                .build();
            let c = ctx.clone();
            play.connect_clicked(move |_| c.buzz(event));
            top.append(&play);
        }
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 1000., 1.);
        scale.set_draw_value(false);
        if let Some(start) = start {
            scale.add_mark(
                curve.place(start, range) * 1000.,
                gtk::PositionType::Bottom,
                None,
            );
        }
        ignore_scroll(&scale);
        ignore_scroll(&exact);
        scale.set_hexpand(true);
        scale.update_property(&[gtk::accessible::Property::Label(self.title)]);
        if !self.class.is_empty() {
            scale.add_css_class(self.class);
        }
        let end = |text| {
            let end = soft(text);
            end.add_css_class("caption");
            end
        };
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let ends = [self.ends.0, self.ends.1].map(end);
        ends.iter().for_each(|end| end.set_wrap(false));
        line.append(&ends[0]);
        line.append(&scale);
        line.append(&ends[1]);
        let help = end("");
        help.set_hexpand(true);
        let below = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        below.append(&help);
        if let Some(aside) = &self.aside {
            below.append(aside);
        }
        let out = column(
            2,
            &[top.upcast_ref(), line.upcast_ref(), below.upcast_ref()],
        );
        points_at(ctx, &out, self.part);

        let put = std::rc::Rc::new(self.put);
        let (c, p, play) = (ctx.clone(), put.clone(), self.play);
        scale.connect_value_changed(move |scale| {
            if c.syncing.get() {
                return;
            }
            let v = curve.value(scale.value() / 1000., range);
            let values = c.read(|s| p(s, v));
            c.set_many(&values);
            if let Some(event) = play {
                c.buzz(event);
            }
        });
        let c = ctx.clone();
        exact.connect_value_changed(move |exact| {
            if !c.syncing.get() {
                let values = c.read(|s| put(s, exact.value_as_int() as i64));
                c.set_many(&values);
            }
        });
        let (get, text) = (self.get, self.help);
        ctx.on_sync(move |s| {
            let v = get(s);
            // The slider stays where the user holds it, between two values.
            if curve.value(scale.value() / 1000., range) != v {
                scale.set_value(curve.place(v as f64, range) * 1000.);
            }
            exact.set_value(v as f64);
            help.set_label(&text(s, v));
        });
        out.upcast()
    }
}

pub type Picture = fn(&Context, f64, f64, Color);

pub struct Choice {
    /// What it sets. It is on when all of them apply.
    pub values: Vec<(&'static str, Value)>,
    pub title: &'static str,
    /// Empty for all of them = shown in one line.
    pub text: &'static str,
    pub picture: Option<Picture>,
}

/// Two or more explained options.
pub fn choices(
    ctx: &Ctx,
    title: &str,
    part: &'static str,
    play: Option<Event>,
    options: Vec<Choice>,
) -> gtk::Widget {
    let name = heading(title);
    name.set_hexpand(true);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    top.append(&name);
    let mut keys: Vec<_> = options
        .iter()
        .flat_map(|o| &o.values)
        .map(|v| v.0)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let default = |s: &State| {
        let of = |key: &&'static str| (*key, s.settings.catalog.specs[*key].default.clone());
        keys.iter().map(of).collect()
    };
    let reset = ctx.read(default);
    top.append(&origin(ctx, keys, reset));
    let row = gtk::Box::builder().spacing(8).homogeneous(true).build();
    let mut buttons: Vec<(gtk::ToggleButton, Vec<(&str, Value)>)> = vec![];
    // Short ones fit beside the title.
    let short = options.iter().all(|o| o.text.is_empty());
    for option in options {
        let content = if short {
            gtk::Box::new(gtk::Orientation::Horizontal, 8)
        } else {
            column(2, &[])
        };
        if let Some(picture) = option.picture {
            let area = gtk::DrawingArea::builder()
                .content_height(if short { 18 } else { 26 })
                .content_width(34)
                .build();
            area.set_draw_func(move |area, cr, w, h| {
                let c = area.color();
                let c = Color(c.red() as f64, c.green() as f64, c.blue() as f64, 1.);
                picture(cr, w as f64, h as f64, c);
            });
            content.append(&area);
        }
        content.append(&heading(option.title));
        if !short {
            let text = soft(option.text);
            text.add_css_class("caption");
            text.set_max_width_chars(16);
            content.append(&text);
        }
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["choice"])
            .build();
        button.set_group(buttons.first().map(|b| &b.0));
        let (c, values) = (ctx.clone(), option.values.clone());
        button.connect_toggled(move |b| {
            if b.is_active() && !c.syncing.get() {
                c.set_many(&values);
                if let Some(event) = play {
                    c.buzz(event);
                }
            }
        });
        row.append(&button);
        buttons.push((button, option.values));
    }
    ctx.on_sync(move |s| {
        let applies = |v: &(&str, Value)| s.settings.get(s.pad(), v.0) == &v.1;
        buttons
            .iter()
            .for_each(|(b, values)| b.set_active(values.iter().all(applies)));
    });
    let out = column(6, &[top.upcast_ref()]);
    if short {
        top.append(&row);
    } else {
        out.append(&row);
    }
    points_at(ctx, &out, part);
    out.upcast()
}

/// A title with a coloured dot and a line of explanation, like the picture's.
pub fn part_title(class: &str, title: &str, text: &str, end: Option<&gtk::Widget>) -> gtk::Widget {
    let dot = gtk::Box::builder()
        .css_classes(["dot", class])
        .valign(gtk::Align::Center)
        .build();
    let name = gtk::Label::builder()
        .label(title)
        .css_classes(["title-4"])
        .build();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&dot);
    line.append(&name);
    let words = column(2, &[line.upcast_ref(), soft(text).upcast_ref()]);
    words.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&words);
    if let Some(end) = end {
        end.set_valign(gtk::Align::Center);
        row.append(end);
    }
    row.upcast()
}

/// Makes a drawing a pad to press: hold, move down to push harder, or hold
/// Space and use the arrow keys.
pub fn pressable(ctx: &Ctx, area: &gtk::DrawingArea, per_pixel: f64) {
    use crate::draw::stage::{depth, pressure_at};
    const TOP: f64 = 116.;
    let push = move |c: &Ctx, from: f64, dy: f64| {
        let mut s = c.state.borrow_mut();
        if !s.press.held {
            return;
        }
        let max = s.feel().max;
        s.press.target = pressure_at(TOP + depth(from, max) + dy * per_pixel, max);
    };
    let hold = |c: &Ctx| {
        {
            let mut s = c.state.borrow_mut();
            let feel = s.feel();
            s.press.hold(&feel);
        }
        c.wake();
    };
    let release = |c: &Ctx| {
        c.state.borrow_mut().press.release();
        c.wake();
    };

    area.set_focusable(true);
    let drag = gtk::GestureDrag::new();
    let from = std::rc::Rc::new(std::cell::Cell::new(None::<f64>));
    let (c, a, f) = (ctx.clone(), area.clone(), from.clone());
    drag.connect_drag_begin(move |drag, x, y| {
        a.grab_focus();
        let handle = a.has_css_class("stage")
            && c.read(|s| {
                crate::draw::stage::handle_at(a.width() as f64, &s.feel(), x, y).is_some()
            });
        if handle {
            drag.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        hold(&c);
        f.set(Some(c.read(|s| s.press.target)));
    });
    let (c, f) = (ctx.clone(), from.clone());
    drag.connect_drag_update(move |_, _, dy| {
        if let Some(from) = f.get() {
            push(&c, from, dy);
        }
    });
    let c = ctx.clone();
    drag.connect_end(move |_, _| {
        if from.take().is_some() {
            release(&c);
        }
    });
    area.add_controller(drag);

    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let held = c.read(|s| s.press.held);
        match key {
            gtk::gdk::Key::space if !held => hold(&c),
            gtk::gdk::Key::space => {}
            gtk::gdk::Key::Down if held => push(&c, c.read(|s| s.press.target), 12. / per_pixel),
            gtk::gdk::Key::Up if held => push(&c, c.read(|s| s.press.target), -12. / per_pixel),
            _ => return gtk::glib::Propagation::Proceed,
        }
        gtk::glib::Propagation::Stop
    });
    let c = ctx.clone();
    keys.connect_key_released(move |_, key, _, _| {
        if key == gtk::gdk::Key::space {
            release(&c);
        }
    });
    area.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    let c = ctx.clone();
    focus.connect_leave(move |_| release(&c));
    area.add_controller(focus);
}
