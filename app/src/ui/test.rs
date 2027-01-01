//! The interaction test: asks for clicks, force clicks and drags on ordinary
//! things, and records what the trackpad reports meanwhile.

use super::widgets::{column, panels, soft};
use super::Ctx;
use crate::driver::Live;
use crate::lang::tr;
use crate::record::{asks, Ask, Do, Press, Record, DAYS, FILES};
use crate::settings::{Rule, Value};
use crate::trackpad::{Pressure, Trackpad};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Until the desktop has told the window about the end of a press.
const SETTLE: Duration = Duration::from_millis(80);
/// Where the slider should go, and how close is close enough.
const MARK: f64 = 78.;
const MARK_WIDTH: f64 = 4.;
const FORCE_OFFSET: i64 = 130;
/// What must not start by accident: it could close the window, and the recording.
const OFF: [&str; 12] = [
    "click.click_4",
    "click.click_5",
    "force.force_4",
    "force.force_5",
    "slide.slide_1",
    "slide.slide_2",
    "slide.slide_3",
    "slide.slide_4",
    "slide.slide_5",
    "gesture.tap_5",
    "gesture.pinch_in_5",
    "gesture.pinch_out_5",
];

pub struct Test {
    ctx: Ctx,
    node: String,
    asks: Vec<Ask>,
    at: Cell<usize>,
    running: Cell<bool>,
    record: RefCell<Record>,
    /// What the last press in the window began on, when, and its number in a row.
    pressed: RefCell<Option<(String, u64, u32)>>,
    /// The force clicks of the presses in that row that ended.
    forces: Cell<u32>,
    /// What was dropped into the folder.
    dropped: RefCell<Option<String>>,
    /// The press that ended last. A drop comes after it.
    last: Cell<Option<Press>>,
    stack: gtk::Stack,
    skip: gtk::Button,
    progress: gtk::ProgressBar,
    title: gtk::Label,
    note: gtk::Label,
    end: adw::StatusPage,
    things: HashMap<&'static str, gtk::Widget>,
}

/// A test that is open, for what the driver sends.
pub trait Recorder {
    fn touched(self: Rc<Self>, live: &HashMap<String, Live>, lost: bool);
}

pub fn now() -> u64 {
    glib::monotonic_time() as u64
}

/// Lets `start` be clicked once the trackpad uses `wanted`. The driver changes
/// its settings only while nothing touches the trackpad, and a finger can stay
/// there for a whole round.
pub fn wait_until_used(
    ctx: &Ctx,
    pad: &Trackpad,
    wanted: Vec<(&'static str, Value)>,
    start: &gtk::Button,
    page: &gtk::Box,
) {
    let hint = soft(tr!("Lift your fingers off the trackpad for a moment."));
    hint.set_halign(gtk::Align::Center);
    hint.set_opacity(0.);
    page.append(&hint);
    start.set_sensitive(false);
    let (ctx, node, start) = (ctx.clone(), pad.node.clone(), start.downgrade());
    let mut checks = 0;
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let Some(start) = start.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let in_use = ctx.link.in_use.borrow();
        let is_used = in_use.get(&node).is_some_and(|used| {
            let is = |(key, value): &(&str, Value)| {
                let now = used.get(*key);
                now.and_then(|now| ctx.read(|s| s.settings.catalog.value(key, now)))
                    .as_ref()
                    == Some(value)
            };
            wanted.iter().all(is)
        });
        checks += 1;
        // Most of the time it is used at once.
        hint.set_opacity(if !is_used && checks > 7 { 1. } else { 0. });
        start.set_sensitive(is_used);
        match is_used {
            true => glib::ControlFlow::Break,
            false => glib::ControlFlow::Continue,
        }
    });
}

/// What the test changes: known clicks, force clicks that do nothing, and no
/// other actions.
pub fn test_settings(ctx: &Ctx, pad: &Trackpad) -> Vec<(&'static str, Value)> {
    let mut values = vec![
        ("click.click_1", Value::action("left")),
        ("click.click_2", Value::action("right")),
        ("click.click_3", Value::action("middle")),
        ("force.force_1", Value::action("empty")),
        ("force.force_2", Value::action("empty")),
        ("force.force_3", Value::action("empty")),
        // The click stays held, or a drag would end when it gets to the force click.
        ("force.transitions.1", Value::text("continuous")),
        ("force.transitions.2", Value::text("continuous")),
        ("force.transitions.3", Value::text("continuous")),
        // Or another finger count could choose the action.
        ("spoof.actions_follow_spoof", Value::Bool(false)),
    ];
    values.extend(OFF.map(|key| (key, Value::action("none"))));
    let is_off = ctx.read(|s| s.settings.int(pad, "force.force_offset")) == 0;
    if pad.pressure == Pressure::Magic && is_off {
        values.push(("force.force_offset", Value::Int(FORCE_OFFSET)));
    }
    values
}

/// Who made the recording cannot be told from it: no ids, names or shortcuts.
pub fn about(ctx: &Ctx, test: &str, pad: &Trackpad, changed: &[(&str, Value)]) -> Json {
    let settings: serde_json::Map<_, _> = ctx.read(|s| {
        let specs = s.settings.catalog.specs.iter();
        let kept = specs.filter(|(key, spec)| {
            pad.supports(key) && !matches!(spec.rule, Rule::Action | Rule::AnyText)
        });
        kept.map(|(key, _)| {
            let new = changed.iter().find(|c| c.0 == key).map(|c| &c.1);
            let value = match new.unwrap_or_else(|| s.settings.get(pad, key)) {
                Value::Bool(on) => json!(on),
                Value::Int(n) => json!(n),
                Value::Text(t) | Value::Action(t, _) => json!(t),
            };
            (key.clone(), value)
        })
        .collect()
    });
    json!({
        "test": test,
        "app": env!("CARGO_PKG_VERSION"),
        "driver": *ctx.link.version.borrow(),
        "desktop": std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        "trackpad": format!("{:?}", pad.model),
        "connection": pad.connection,
        "report_hz": pad.report_hz,
        "settings": settings,
    })
}

/// Why this trackpad cannot do the test, if so.
pub fn problem(ctx: &Ctx) -> Option<&'static str> {
    if ctx.demo {
        return Some(tr!("The test needs a real trackpad."));
    }
    ctx.read(|s| match s.pads.is_empty() {
        true => Some(tr!("The test needs the driver and a trackpad.")),
        false if !s.is_on(s.pad()) => Some(tr!("Turn this trackpad on first.")),
        false if s.pad().pressure == Pressure::None => {
            Some(tr!("The test needs a trackpad that measures pressure."))
        }
        false => None,
    })
}

/// What the first page of a test tells.
pub fn facts(all: &[(&str, &str)]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for (title, text) in all {
        let row = adw::ActionRow::builder().title(*title).subtitle(*text);
        list.append(&row.activatable(false).focusable(false).build());
    }
    list
}

// Keep these the same as what `Record` and `about` write.
pub fn in_file_fingers() -> (&'static str, &'static str) {
    (
        tr!("Your fingers"),
        tr!("Around 100 times a second while the test runs: how many touch the trackpad, how hard each one presses, and whether that counts as a click or a force click. Not where they are."),
    )
}
pub fn in_file_setup() -> (&'static str, &'static str) {
    (
        tr!("Your setup"),
        tr!("The trackpad’s model, USB or Bluetooth, how often it reports, the versions of the app and the driver, and which desktop you use, like GNOME."),
    )
}
pub fn in_file_settings() -> (&'static str, &'static str) {
    (
        tr!("Your settings"),
        tr!("The numbers and switches for the pointer, clicks, force clicks and buzz. Not the actions and shortcuts you chose."),
    )
}
pub fn not_in_file() -> (&'static str, &'static str) {
    (
        tr!("Not in it"),
        tr!("Your name, the trackpad’s name and serial number, keys, other apps, and anything from before or after the test. Only the file’s name has the date and time."),
    )
}

/// Tells in full what a recording has, for who wants to know before sharing it.
pub fn in_the_file(all: &[(&str, &str)]) -> adw::ExpanderRow {
    let more = adw::ExpanderRow::builder()
        .title(tr!("Exactly what is in the file"))
        .subtitle(tr!(
            "It is plain text: you can read it before you share it."
        ))
        .build();
    for (title, text) in all {
        let row = adw::ActionRow::builder().title(*title).subtitle(*text);
        more.add_row(&row.activatable(false).focusable(false).build());
    }
    more
}

/// One place for all tests.
pub fn choose(ctx: &Ctx) {
    if ctx.window.visible_dialog().is_some() {
        return;
    }
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let page = column(18, &[]);
    page.append(&soft(tr!(
        "They record how you press, to make the driver better. Nothing is sent."
    )));
    page.append(&list);
    page.add_css_class("page");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    let dialog = adw::Dialog::builder()
        .title(tr!("Tests"))
        .content_width(440)
        .child(&view)
        .build();
    let tests = [
        (
            tr!("Interaction Test"),
            tr!("Clicks, drags and selections on ordinary things. About three minutes."),
            open as fn(&Ctx),
        ),
        (
            tr!("Press Test"),
            tr!("Many quick clicks and force clicks, with a new way to force click that needs tuning. About four minutes."),
            super::press_test::open,
        ),
    ];
    for (title, text, open) in tests {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(text)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (c, d) = (ctx.clone(), dialog.clone());
        row.connect_activated(move |_| {
            // Only one can be open.
            let c = c.clone();
            d.connect_closed(move |_| open(&c));
            d.close();
        });
        list.append(&row);
    }
    dialog.present(Some(&ctx.window));
}

fn open(ctx: &Ctx) {
    if ctx.window.visible_dialog().is_some() {
        return;
    }
    if let Some(problem) = problem(ctx) {
        return ctx.say(problem);
    }
    let pad = ctx.read(|s| s.pad().clone());
    let changed = test_settings(ctx, &pad);
    let has_force = match pad.pressure {
        Pressure::Magic => true,
        _ => ctx.read(|s| s.feel().force.is_some()),
    };
    let about = about(ctx, "interaction", &pad, &changed);

    let label = |class: &str| {
        gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes([class])
            .build()
    };
    let (things, ground) = playground();
    let test = Rc::new(Test {
        ctx: ctx.clone(),
        node: pad.node.clone(),
        asks: asks(pad.fingers, has_force),
        at: Cell::new(0),
        running: Cell::new(false),
        record: RefCell::new(Record::new(0, about)),
        pressed: RefCell::default(),
        forces: Cell::default(),
        dropped: RefCell::default(),
        last: Cell::default(),
        stack: gtk::Stack::new(),
        skip: gtk::Button::builder()
            .label(tr!("Skip"))
            .visible(false)
            .build(),
        progress: gtk::ProgressBar::builder()
            .visible(false)
            .css_classes(["osd"])
            .build(),
        title: label("title-1"),
        note: label("dim-label"),
        end: adw::StatusPage::new(),
        things,
    });
    test.listen(&ground);

    let pill = |label: &str| {
        gtk::Button::builder()
            .label(label)
            .halign(gtk::Align::Center)
            .css_classes(["suggested-action", "pill"])
            .build()
    };
    let (start, save) = (pill(tr!("Start Test")), pill(tr!("Save Recording…")));
    let list = facts(&[
        (
            tr!("Force clicks"),
            tr!("Keep pressing until you feel a second click. They do nothing else during the test, and your settings come back after it."),
        ),
        (
            tr!("What it records"),
            tr!("How hard each finger presses, the pointer in this window, your trackpad model and your click settings."),
        ),
        (
            tr!("What stays private"),
            tr!("Keys, other apps, names, serial numbers and where your fingers are. Nothing is sent: you get a file, and decide who sees it."),
        ),
    ]);
    list.append(&in_the_file(&[
        in_file_fingers(),
        (
            tr!("The test"),
            tr!("What it asked for and when, what you pressed or dropped in its window, and where the pointer was in there."),
        ),
        in_file_setup(),
        in_file_settings(),
        not_in_file(),
    ]));
    let content = column(24, &[list.upcast_ref(), start.upcast_ref()]);
    let empty = vec![("force.force_1", Value::action("empty"))];
    wait_until_used(ctx, &pad, empty, &start, &content);
    let intro = adw::StatusPage::builder()
        .title(tr!("How Do You Use Your Trackpad?"))
        .description(tr!("Do everything the way you normally would. There is no right or wrong way, and no hurry. It takes about three minutes."))
        .child(&content)
        .build();
    let share = how_to_share();
    test.end.set_icon_name(Some("object-select-symbolic"));
    test.end.set_title(tr!("Done, Thank You!"));
    test.end
        .set_child(Some(&column(24, &[save.upcast_ref(), share.upcast_ref()])));
    ground.add_css_class("page");
    let ground = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&ground)
        .build();
    // The task stays in sight while the things scroll.
    test.note.set_margin_top(12);
    let labels = [test.note.upcast_ref(), test.title.upcast_ref()];
    let task = column(6, &labels);
    task.append(&ground);
    test.stack.add_named(&intro, Some("intro"));
    test.stack.add_named(&task, Some("task"));
    test.stack.add_named(&test.end, Some("end"));

    let header = adw::HeaderBar::new();
    header.pack_start(&test.skip);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.add_top_bar(&test.progress);
    view.set_content(Some(&test.stack));
    let dialog = adw::Dialog::builder()
        .title(tr!("Interaction Test"))
        .content_width(820)
        .content_height(580)
        // A sheet would take drags for itself.
        .presentation_mode(adw::DialogPresentationMode::Floating)
        .child(&view)
        .build();

    let t = Rc::downgrade(&test);
    start.connect_clicked(move |_| t.upgrade().iter().for_each(|t| t.start()));
    let t = Rc::downgrade(&test);
    test.skip.connect_clicked(move |_| {
        if let Some(t) = t.upgrade() {
            t.record.borrow_mut().add(now(), json!({ "skipped": true }));
            t.next();
        }
    });
    let t = Rc::downgrade(&test);
    save.connect_clicked(move |_| {
        if let Some(t) = t.upgrade() {
            save_recording(&t.ctx, "interaction-test", &t.record.borrow(), &t.end);
        }
    });

    let settings = ctx.read(|s| s.settings.with(&pad, &changed));
    ctx.link.test_settings.replace(Some(settings));
    ctx.link.test.replace(Some(test));
    ctx.push();
    let c = ctx.clone();
    dialog.connect_closed(move |_| {
        c.link.test.take();
        c.link.test_settings.take();
        c.push();
    });
    dialog.present(Some(&ctx.window));
}

/// The things to click on, by name.
fn playground() -> (HashMap<&'static str, gtk::Widget>, gtk::Widget) {
    let mut things = HashMap::new();
    let mut thing = |name: &'static str, widget: &gtk::Widget| {
        widget.set_widget_name(name);
        widget.add_css_class("thing");
        things.insert(name, widget.clone());
    };
    let tile = |name: &'static str, icon: &str| {
        let icon = gtk::Image::builder().icon_name(icon).pixel_size(32).build();
        let tile = column(6, &[icon.upcast_ref()]);
        icon.set_vexpand(true);
        icon.set_valign(gtk::Align::End);
        let name = gtk::Label::builder().label(tr(name)).vexpand(true);
        tile.append(&name.valign(gtk::Align::Start).build());
        tile.add_css_class("tile");
        tile
    };
    let tiles = gtk::Grid::builder()
        .row_spacing(12)
        .column_spacing(12)
        .column_homogeneous(true)
        .hexpand(true)
        .build();
    for (i, name) in FILES.into_iter().enumerate() {
        let tile = tile(name, "text-x-generic-symbolic");
        thing(name, tile.upcast_ref());
        let drag = gtk::DragSource::builder()
            .content(&gdk::ContentProvider::for_value(&name.to_value()))
            .build();
        let shown = tile.downgrade();
        drag.connect_drag_begin(move |drag, _| {
            if let Some(tile) = shown.upgrade() {
                drag.set_icon(Some(&gtk::WidgetPaintable::new(Some(&tile))), 40, 40);
            }
        });
        tile.add_controller(drag);
        tiles.attach(&tile, i as i32 % 3, i as i32 / 3, 1, 1);
    }
    let folder = tile(tr!("Folder"), "folder-symbolic");
    thing("Folder", folder.upcast_ref());
    tiles.attach(&folder, 0, 2, 3, 1);

    let days = column(0, &[]);
    days.add_css_class("card");
    days.set_vexpand(true);
    for name in DAYS {
        let day = gtk::Label::builder()
            .label(tr(name))
            .xalign(0.)
            .vexpand(true)
            .css_classes(["day"])
            .build();
        thing(name, day.upcast_ref());
        days.append(&day);
    }
    let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 100., 1.);
    slider.set_value(10.);
    slider.add_mark(MARK, gtk::PositionType::Bottom, None);
    thing("Slider", slider.upcast_ref());
    let sentence = gtk::Label::builder()
        .label(tr!("The quick brown fox jumps over the lazy dog."))
        .selectable(true)
        .wrap(true)
        .xalign(0.)
        .css_classes(["day"])
        .build();
    thing("Sentence", sentence.upcast_ref());
    let ok = gtk::Button::builder()
        .label(tr!("OK"))
        .halign(gtk::Align::Start)
        .build();
    thing("OK", ok.upcast_ref());
    let switch = gtk::Switch::builder()
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Center)
        .build();
    thing("Switch", switch.upcast_ref());
    let small = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    small.set_margin_start(10);
    small.append(&ok);
    small.append(&switch);
    let side = column(
        14,
        &[
            days.upcast_ref(),
            small.upcast_ref(),
            slider.upcast_ref(),
            sentence.upcast_ref(),
        ],
    );
    (things, panels(vec![tiles.upcast(), side.upcast()]))
}

impl Recorder for Test {
    fn touched(self: Rc<Self>, live: &HashMap<String, Live>, lost: bool) {
        self.take(live, lost);
    }
}

impl Test {
    /// Records presses and the pointer, and notices drops.
    fn listen(self: &Rc<Self>, ground: &gtk::Widget) {
        // Before the thing itself takes it.
        let press = gtk::GestureClick::builder()
            .button(0)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let t = Rc::downgrade(self);
        press.connect_pressed(move |press, _, x, y| {
            let (Some(t), Some(ground)) = (t.upgrade(), press.widget()) else {
                return;
            };
            if !t.running.get() {
                return;
            }
            let on = t.thing_at(&ground, x, y).unwrap_or_default();
            // The gesture's own count starts anew when something in the window
            // takes the press.
            let asked = t.asks.get(t.at.get()).map(|ask| ask.what);
            let limit = match asked {
                // Takes longer than two clicks.
                Some(Do::DoubleForce) => 1_000_000,
                _ => 1000 * ground.settings().gtk_double_click_time() as u64,
            };
            let (at, last) = (now(), t.pressed.take());
            let again = last.filter(|(last, then, _)| *last == on && at - then <= limit);
            let count = again.map_or(1, |(_, _, count)| count + 1);
            t.record.borrow_mut().add(
                at,
                json!({ "press": press.current_button(), "on": on, "count": count }),
            );
            if count == 1 {
                t.forces.set(0);
            }
            t.pressed.replace(Some((on, at, count)));
        });
        ground.add_controller(press);
        let t = Rc::downgrade(self);
        let moved = move |x: f64, y: f64| {
            if let Some(t) = t.upgrade().filter(|t| t.running.get()) {
                let at = json!({ "x": x.round(), "y": y.round() });
                t.record.borrow_mut().add(now(), at);
            }
        };
        // The first one gets nothing while something is dragged.
        let motion = gtk::EventControllerMotion::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let m = moved.clone();
        motion.connect_motion(move |_, x, y| m(x, y));
        ground.add_controller(motion);
        let dragged = gtk::DropControllerMotion::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        dragged.connect_motion(move |_, x, y| moved(x, y));
        ground.add_controller(dragged);
        let drop = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
        let t = Rc::downgrade(self);
        drop.connect_drop(move |_, name, _, _| {
            let (Some(t), Ok(name)) = (t.upgrade(), name.get::<String>()) else {
                return false;
            };
            t.record.borrow_mut().add(now(), json!({ "drop": name }));
            t.dropped.replace(Some(name));
            t.settle();
            true
        });
        self.things["Folder"].add_controller(drop);
    }

    fn thing_at(&self, ground: &gtk::Widget, x: f64, y: f64) -> Option<String> {
        let mut widget = ground.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(now) = widget {
            let name = now.widget_name();
            if self.things.contains_key(name.as_str()) {
                return Some(name.into());
            }
            widget = now.parent();
        }
        None
    }

    fn start(&self) {
        self.record.borrow_mut().begin(now());
        self.running.set(true);
        self.skip.set_visible(true);
        self.progress.set_visible(true);
        self.stack.set_visible_child_name("task");
        self.show();
    }

    fn show(&self) {
        let Some(ask) = self.asks.get(self.at.get()) else {
            return self.end();
        };
        self.pressed.take();
        self.forces.take();
        self.dropped.take();
        self.last.take();
        if let (Do::Slide, Some(slider)) =
            (ask.what, self.things["Slider"].downcast_ref::<gtk::Scale>())
        {
            slider.set_value(10.);
        }
        if let Some(sentence) = self.things["Sentence"].downcast_ref::<gtk::Label>() {
            sentence.select_region(0, 0);
        }
        self.progress
            .set_fraction(self.at.get() as f64 / self.asks.len() as f64);
        self.title.set_label(&ask.text());
        self.note.set_label(&tr!(
            "{number} of {all}",
            number = self.at.get() + 1,
            all = self.asks.len()
        ));
        for (name, thing) in &self.things {
            thing.remove_css_class("asked");
            thing.remove_css_class("asked-force");
            if *name == ask.on {
                thing.add_css_class(match ask.is_force() {
                    true => "asked-force",
                    false => "asked",
                });
                // It can be out of sight in a small window.
                if let Some(view) = thing.ancestor(gtk::Viewport::static_type()) {
                    let view = view.downcast_ref::<gtk::Viewport>();
                    view.unwrap().scroll_to(thing, None);
                }
            }
        }
        self.record.borrow_mut().ask(now(), ask);
    }

    fn next(&self) {
        self.at.set(self.at.get() + 1);
        self.show();
    }

    fn end(&self) {
        self.running.set(false);
        self.skip.set_visible(false);
        self.progress.set_visible(false);
        let done = self.record.borrow().done;
        self.end.set_description(Some(&tr!(
            "Your recording has {count} interactions.",
            count = done
        )));
        self.stack.set_visible_child_name("end");
    }

    fn take(self: &Rc<Self>, live: &HashMap<String, Live>, lost: bool) {
        let Some(pad) = live.get(&self.node).filter(|_| self.running.get()) else {
            return;
        };
        if pad.reports.is_empty() && !lost && !pad.touches.is_empty() {
            self.running.set(false);
            self.skip.set_visible(false);
            self.title.set_label(tr!("This test needs a newer driver"));
            self.note
                .set_label(tr!("Update linux-trackpad-driver and restart its service."));
            return;
        }
        if lost {
            self.record.borrow_mut().add(now(), json!({ "lost": true }));
        }
        let ended = self.record.borrow_mut().reports(&pad.reports);
        if let Some(press) = ended {
            self.last.set(Some(press));
            self.forces.set(self.forces.get() + press.forces);
            self.settle_soon();
        }
    }

    fn settle_soon(self: &Rc<Self>) {
        let t = Rc::downgrade(self);
        glib::timeout_add_local_once(SETTLE, move || {
            t.upgrade().iter().for_each(|t| t.settle());
        });
    }

    /// Goes on once what was asked for is done.
    fn settle(self: &Rc<Self>) {
        if !self.running.get() {
            return;
        }
        // The second press of two may have begun. It has to end, too, and the
        // window can know of it before the driver told.
        let began = self.pressed.borrow().as_ref().map(|(_, at, _)| *at);
        let is_new = began.is_some_and(|at| now() < at + SETTLE.as_micros() as u64);
        if is_new || self.record.borrow().is_pressed() {
            return self.settle_soon();
        }
        let (Some(ask), Some(press)) = (self.asks.get(self.at.get()), self.last.get()) else {
            return;
        };
        if !self.is_done(ask) {
            return;
        }
        self.record.borrow_mut().done(now(), press);
        self.next();
    }

    fn is_done(&self, ask: &Ask) -> bool {
        let pressed = self.pressed.borrow();
        let on = pressed.as_ref().filter(|(on, ..)| on == ask.on);
        let thing = &self.things[ask.on];
        match ask.what {
            Do::Click | Do::Force | Do::Deepen => on.is_some(),
            Do::Double => on.is_some_and(|(.., count)| *count >= 2),
            Do::DoubleForce => on.is_some() && self.forces.get() >= 2,
            Do::Drag | Do::ForceDrag | Do::DragDeepen => {
                self.dropped.borrow().as_deref() == Some(ask.on)
            }
            Do::Slide => thing
                .downcast_ref::<gtk::Scale>()
                .is_some_and(|s| (s.value() - MARK).abs() <= MARK_WIDTH),
            Do::Select => {
                let label = thing.downcast_ref::<gtk::Label>();
                let bounds = label.and_then(|l| l.selection_bounds());
                let all = label.map_or(0, |l| l.text().chars().count() as i32);
                // The ends are easy to miss.
                bounds.is_some_and(|(from, to)| (to - from).abs() >= all - 4)
            }
        }
    }
}

pub fn how_to_share() -> gtk::Label {
    let text = soft(tr!(
        "Attach the file where you were asked for it. Anyone who can see that page can download it."
    ));
    text.set_xalign(0.5);
    text.set_justify(gtk::Justification::Center);
    text
}

/// Asks where to save it, and tells on the page how that went.
pub fn save_recording(ctx: &Ctx, name: &str, record: &Record, page: &adw::StatusPage) {
    let time = glib::DateTime::now_local().and_then(|now| now.format("%Y-%m-%d-%H%M"));
    let name = format!("{name}-{}.json", time.unwrap_or_default());
    let dialog = gtk::FileDialog::builder().initial_name(name).build();
    let (text, page) = (record.text(), page.clone());
    dialog.save(Some(&ctx.window), gio::Cancellable::NONE, move |file| {
        let Ok(file) = file else { return };
        let saved = file.replace_contents(
            text.as_bytes(),
            None,
            false,
            gio::FileCreateFlags::NONE,
            gio::Cancellable::NONE,
        );
        let text = match saved {
            Ok(_) => tr!("Saved as {file}.", file = file.parse_name()),
            Err(e) => tr!("Could not save it: {reason}", reason = e),
        };
        page.set_description(Some(&glib::markup_escape_text(&text)));
    });
}
