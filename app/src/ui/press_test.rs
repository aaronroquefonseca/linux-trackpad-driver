//! The press test: many quick clicks and force clicks, first as always, then
//! with the direct force click. Its recordings are for tuning that one.

use super::test::{
    about, facts, how_to_share, in_file_fingers, in_file_settings, in_file_setup, in_the_file,
    not_in_file, now, problem, save_recording, test_settings, wait_until_used, Recorder,
};
use super::widgets::column;
use super::Ctx;
use crate::driver::Live;
use crate::record::{Press, Record};
use crate::settings::Value;
use crate::trackpad::{Pressure, Trackpad};
use adw::prelude::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const COLUMNS: usize = 4;
const TILES: usize = 12;
/// How much a press has to speed up to be a direct force click.
const RISE: i64 = 15;
/// Two presses this close are one double click, in microseconds.
const DOUBLE: u64 = 800_000;
/// After this many tries, people are told how to do it.
const HINT_AFTER: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Do {
    Click,
    Double,
    Force,
}

impl Do {
    fn text(self) -> &'static str {
        match self {
            Do::Click => tr!("Click"),
            Do::Double => tr!("Double-click"),
            Do::Force => tr!("Force click"),
        }
    }

    /// As in the recordings of the interaction test.
    fn name(self) -> &'static str {
        match self {
            Do::Click => "click",
            Do::Double => "double click",
            Do::Force => "force",
        }
    }
}

struct Part {
    name: &'static str,
    count: usize,
    is_direct: bool,
    /// Only force clicks, and it tells how each of them went.
    is_practice: bool,
    /// Clicks at another pressure than the user's.
    is_other: bool,
}

/// The title and the text of the page before each part.
fn introduction(part: usize) -> (&'static str, &'static str) {
    match part {
        0 => (
            tr!("Press the Way You Always Do"),
            tr!("Click, double-click or force click whatever lights up. For a force click, keep pressing until you feel a second click. There is no right or wrong way."),
        ),
        1 => (
            tr!("Straight to a Force Click"),
            tr!("From now on, a force click can skip the click before it. Then you feel one click instead of two. Try to find out how."),
        ),
        2 => (
            tr!("Now Mixed Again"),
            tr!("The same as at the start. Go straight to the force click when you can, and do not worry when it does not work."),
        ),
        _ => (
            tr!("One Last Round"),
            tr!("Clicking takes a different pressure this time."),
        ),
    }
}

const PARTS: [Part; 4] = [
    Part {
        name: "as always",
        count: 60,
        is_direct: false,
        is_practice: false,
        is_other: false,
    },
    Part {
        name: "practice",
        count: 10,
        is_direct: true,
        is_practice: true,
        is_other: false,
    },
    Part {
        name: "direct",
        count: 60,
        is_direct: true,
        is_practice: false,
        is_other: false,
    },
    Part {
        name: "other pressure",
        count: 30,
        is_direct: true,
        is_practice: false,
        is_other: true,
    },
];

/// The same for everyone, so that recordings can be compared: half of them
/// force clicks, in no order that one could learn. Never one place twice.
fn asks(part: usize) -> Vec<(Do, usize)> {
    let Part {
        count, is_practice, ..
    } = PARTS[part];
    let mut state = 7 + part as u32;
    let mut random = |below: usize| {
        // The numbers of a minimal standard generator are random enough here.
        state = (u64::from(state) * 48271 % 0x7fff_ffff) as u32;
        state as usize % below
    };
    let what = |i: usize| match i % 6 {
        _ if is_practice => Do::Force,
        0..3 => Do::Force,
        3 | 4 => Do::Click,
        _ => Do::Double,
    };
    let mut all: Vec<_> = (0..count).map(what).collect();
    for i in (1..count).rev() {
        all.swap(i, random(i + 1));
    }
    let mut on = 0;
    all.into_iter()
        .map(|what| {
            on = (on + 1 + random(TILES - 1)) % TILES;
            (what, on)
        })
        .collect()
}

pub struct Test {
    ctx: Ctx,
    pad: Trackpad,
    part: Cell<usize>,
    asks: RefCell<Vec<(Do, usize)>>,
    at: Cell<usize>,
    running: Cell<bool>,
    record: RefCell<Record>,
    /// The tile under the pointer. A direct force click sends no click that
    /// would tell.
    over: Cell<Option<usize>>,
    /// When the first press of a double click ended.
    first: Cell<Option<u64>>,
    /// How many went straight to the force click in this part.
    straight: Cell<usize>,
    stack: gtk::Stack,
    page: adw::StatusPage,
    progress: gtk::ProgressBar,
    note: gtk::Label,
    /// How the last try went, or that it was marked.
    said: gtk::Label,
    wrong: gtk::Button,
    tiles: Vec<gtk::Label>,
}

pub fn open(ctx: &Ctx) {
    if ctx.window.visible_dialog().is_some() {
        return;
    }
    if let Some(problem) = problem(ctx) {
        return ctx.say(problem);
    }
    let pad = ctx.read(|s| s.pad().clone());
    if pad.pressure != Pressure::Magic {
        return ctx.say(tr!("This test needs a Magic Trackpad."));
    }
    if !ctx.read(|s| s.settings.catalog.specs.contains_key("force.direct_rise")) {
        return ctx.say(tr!("This test needs a newer driver"));
    }
    let label = |class: &str| gtk::Label::builder().css_classes([class]).build();
    let about = about(ctx, "press", &pad, &test_settings(ctx, &pad));
    let tile = |_| {
        let tile = label("title-2");
        tile.set_hexpand(true);
        tile.set_vexpand(true);
        // For a narrow window.
        tile.set_wrap(true);
        tile.set_justify(gtk::Justification::Center);
        tile.add_css_class("thing");
        tile.add_css_class("tile");
        tile
    };
    let test = Rc::new(Test {
        ctx: ctx.clone(),
        pad,
        part: Cell::new(0),
        asks: RefCell::default(),
        at: Cell::new(0),
        running: Cell::new(false),
        record: RefCell::new(Record::new(now(), about)),
        over: Cell::new(None),
        first: Cell::new(None),
        straight: Cell::new(0),
        stack: gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build(),
        page: adw::StatusPage::new(),
        progress: gtk::ProgressBar::builder().css_classes(["osd"]).build(),
        note: label("dim-label"),
        said: label("heading"),
        wrong: gtk::Button::builder()
            .label(tr!("That’s Not What I Meant"))
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .build(),
        tiles: (0..TILES).map(tile).collect(),
    });

    let grid = gtk::Grid::builder()
        .row_spacing(12)
        .column_spacing(12)
        .column_homogeneous(true)
        .row_homogeneous(true)
        .vexpand(true)
        .build();
    for (i, tile) in test.tiles.iter().enumerate() {
        grid.attach(tile, (i % COLUMNS) as i32, (i / COLUMNS) as i32, 1, 1);
        let hover = gtk::EventControllerMotion::new();
        let t = Rc::downgrade(&test);
        hover.connect_enter(move |_, _, _| t.upgrade().iter().for_each(|t| t.over.set(Some(i))));
        let t = Rc::downgrade(&test);
        hover.connect_leave(move |_| {
            if let Some(t) = t.upgrade().filter(|t| t.over.get() == Some(i)) {
                t.over.set(None);
            }
        });
        tile.add_controller(hover);
    }
    let task = column(
        12,
        &[
            test.note.upcast_ref(),
            grid.upcast_ref(),
            test.said.upcast_ref(),
            test.wrong.upcast_ref(),
        ],
    );
    task.add_css_class("page");
    test.stack.add_named(&test.page, Some("page"));
    test.stack.add_named(&task, Some("task"));
    let t = Rc::downgrade(&test);
    test.wrong.connect_clicked(move |_| {
        if let Some(t) = t.upgrade() {
            t.record
                .borrow_mut()
                .add(now(), json!({ "not_meant": true }));
            t.said.set_label(tr!("Noted, thank you."));
        }
    });

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_top_bar(&test.progress);
    view.set_content(Some(&test.stack));
    let dialog = adw::Dialog::builder()
        .title(tr!("Press Test"))
        .content_width(820)
        .content_height(620)
        .presentation_mode(adw::DialogPresentationMode::Floating)
        .child(&view)
        .build();
    test.introduce();
    ctx.link.test.replace(Some(test));
    let c = ctx.clone();
    dialog.connect_closed(move |_| {
        c.link.test.take();
        c.link.test_settings.take();
        c.push();
    });
    dialog.present(Some(&ctx.window));
}

fn pill(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build()
}

impl Recorder for Test {
    fn touched(self: Rc<Self>, live: &HashMap<String, Live>, lost: bool) {
        let Some(pad) = live.get(&self.pad.node).filter(|_| self.running.get()) else {
            return;
        };
        if lost {
            self.record.borrow_mut().add(now(), json!({ "lost": true }));
        }
        let ended = self.record.borrow_mut().reports(&pad.reports);
        if let Some(press) = ended {
            self.pressed(press);
        }
    }
}

impl Test {
    /// Turns on what this part needs, and returns it, before it starts: the driver changes its
    /// settings only between two touches.
    fn apply(&self) -> Vec<(&'static str, Value)> {
        let part = &PARTS[self.part.get()];
        let mut changed = test_settings(&self.ctx, &self.pad);
        changed.push((
            "force.direct_rise",
            Value::Int(if part.is_direct { RISE } else { 0 }),
        ));
        let own = self
            .ctx
            .read(|s| s.settings.int(&self.pad, "click.sensitivity"));
        // Clearly another one, and one that people use.
        let pressure = match own {
            _ if !part.is_other => own,
            ..38 => 45,
            _ => 30,
        };
        changed.push(("click.sensitivity", Value::Int(pressure)));
        // The trackpad buzzes harder with a harder click. It should feel about
        // the same here, or it would be another thing that changed.
        for key in ["haptics.haptic", "haptics.force_haptic"] {
            let buzz = self.ctx.read(|s| s.settings.get(&self.pad, key).clone());
            if let Value::Int(buzz @ 1..) = buzz {
                let same = (buzz * own / pressure).clamp(1, 255);
                changed.push((key, Value::Int(same)));
            }
        }
        self.record.borrow_mut().add(
            now(),
            json!({ "part": part.name, "direct": part.is_direct, "click_at": pressure }),
        );
        let settings = self.ctx.read(|s| s.settings.with(&self.pad, &changed));
        self.ctx.link.test_settings.replace(Some(settings));
        self.ctx.push();
        // What is different between the parts.
        let differs = |key| key == "force.direct_rise" || key == "click.sensitivity";
        changed.retain(|(key, _)| differs(*key));
        changed
    }

    fn show_page(&self, title: &str, text: &str, child: &impl IsA<gtk::Widget>) {
        self.running.set(false);
        self.page.set_title(title);
        self.page.set_description(Some(text));
        self.page.set_child(Some(child));
        self.stack.set_visible_child_name("page");
    }

    fn introduce(self: &Rc<Self>) {
        let wanted = self.apply();
        let start = pill(if self.part.get() == 0 {
            tr!("Start")
        } else {
            tr!("Go On")
        });
        let t = Rc::downgrade(self);
        start.connect_clicked(move |_| t.upgrade().iter().for_each(|t| t.start()));
        let content = column(24, &[]);
        if self.part.get() == 0 {
            let list = facts(&[
                (
                    tr!("What you do"),
                    tr!("Four rounds, about four minutes: as always, a little practice, mixed, and once with another click pressure. After most of them it asks how that felt."),
                ),
                (
                    tr!("What it is for"),
                    tr!("A new way to force click that skips the click before it. It has to tell early what a press will be, and people press differently."),
                ),
            ]);
            list.append(&in_the_file(&[
                in_file_fingers(),
                (
                    tr!("The test"),
                    tr!("What it asked for and when, what came out, how you said it felt, and what you marked as not meant."),
                ),
                in_file_setup(),
                in_file_settings(),
                not_in_file(),
            ]));
            content.append(&list);
        }
        content.append(&start);
        wait_until_used(&self.ctx, &self.pad, wanted, &start, &content);
        let (title, text) = introduction(self.part.get());
        self.show_page(title, text, &content);
    }

    fn start(&self) {
        let part = self.part.get();
        self.asks.replace(asks(part));
        self.at.set(0);
        self.straight.set(0);
        self.said.set_label("");
        // It keeps its place, or the tiles would be elsewhere in the next part.
        let is_practice = PARTS[part].is_practice;
        self.wrong.set_opacity(if is_practice { 0. } else { 1. });
        self.wrong.set_sensitive(!is_practice);
        self.running.set(true);
        self.stack.set_visible_child_name("task");
        self.show();
    }

    /// Lights up what is next.
    fn show(&self) {
        let part = &PARTS[self.part.get()];
        let (what, on) = self.asks.borrow()[self.at.get()];
        self.first.set(None);
        for (i, tile) in self.tiles.iter().enumerate() {
            tile.set_label(if i == on { what.text() } else { "" });
            tile.remove_css_class("asked");
            tile.remove_css_class("asked-force");
        }
        self.tiles[on].add_css_class(match what {
            Do::Force => "asked-force",
            _ => "asked",
        });
        self.note.set_label(&tr!(
            "{number} of {all}",
            number = self.at.get() + 1,
            all = part.count
        ));
        let before: usize = PARTS[..self.part.get()].iter().map(|p| p.count).sum();
        let all: usize = PARTS.iter().map(|p| p.count).sum();
        self.progress
            .set_fraction((before + self.at.get()) as f64 / all as f64);
        self.record
            .borrow_mut()
            .add(now(), json!({ "ask": what.name(), "on": on }));
    }

    fn pressed(self: &Rc<Self>, press: Press) {
        let (what, on) = self.asks.borrow()[self.at.get()];
        if self.over.get() != Some(on) {
            return;
        }
        if what == Do::Double {
            let first = self.first.replace(Some(now()));
            if first.is_none_or(|at| now() - at > DOUBLE) {
                return;
            }
        }
        self.record.borrow_mut().done(now(), press);
        self.straight
            .set(self.straight.get() + usize::from(press.is_straight));
        self.at.set(self.at.get() + 1);
        if PARTS[self.part.get()].is_practice {
            self.tell(press);
        } else {
            self.said.set_label("");
        }
        if self.at.get() < self.asks.borrow().len() {
            self.show();
        } else if PARTS[self.part.get()].is_practice {
            self.next_part();
        } else {
            self.ask_feel();
        }
    }

    /// How a try went. People find out by themselves first.
    fn tell(&self, press: Press) {
        let how = match press {
            Press {
                is_straight: true, ..
            } => tr!("Straight there!"),
            Press { forces: 0, .. } => tr!("That was a click. Press deeper."),
            _ if self.at.get() < HINT_AFTER => tr!("It clicked first."),
            _ => tr!("It clicked first. Press through in one go, without a stop."),
        };
        self.said.set_label(&tr!(
            "{result} {count} of {all} so far.",
            result = how,
            count = self.straight.get(),
            all = self.at.get()
        ));
    }

    fn ask_feel(self: &Rc<Self>) {
        let answers = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        for (i, name) in [
            tr!("Bad"),
            tr!("Not great"),
            tr!("OK|feel"),
            tr!("Good"),
            tr!("Great"),
        ]
        .into_iter()
        .enumerate()
        {
            let answer = gtk::Button::builder()
                .label(name)
                .css_classes(["pill"])
                .build();
            let t = Rc::downgrade(self);
            answer.connect_clicked(move |_| {
                if let Some(t) = t.upgrade() {
                    t.record.borrow_mut().add(now(), json!({ "feel": i + 1 }));
                    t.next_part();
                }
            });
            answers.append(&answer);
        }
        let text = tr!("Only the clicking itself, not the test.");
        self.show_page(tr!("How Did That Feel?"), text, &answers);
    }

    fn next_part(self: &Rc<Self>) {
        self.part.set(self.part.get() + 1);
        if self.part.get() < PARTS.len() {
            return self.introduce();
        }
        self.progress.set_fraction(1.);
        // The settings come back already, not only when the window closes.
        self.ctx.link.test_settings.take();
        self.ctx.push();
        let save = pill(tr!("Save Recording…"));
        let t = Rc::downgrade(self);
        save.connect_clicked(move |_| {
            if let Some(t) = t.upgrade() {
                save_recording(&t.ctx, "press-test", &t.record.borrow(), &t.page);
            }
        });
        let page = column(24, &[save.upcast_ref()]);
        page.append(&how_to_share());
        let text = tr!("Your settings are back as they were.");
        self.show_page(tr!("Done, Thank You!"), text, &page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_of_the_presses_are_force_clicks_and_none_stays_in_place() {
        for (i, part) in PARTS.iter().enumerate() {
            let asks = asks(i);
            assert_eq!(asks.len(), part.count);
            let forces = asks.iter().filter(|a| a.0 == Do::Force).count();
            let expected = if part.is_practice {
                part.count
            } else {
                part.count / 2
            };
            assert_eq!(forces, expected);
            assert!(asks.iter().all(|a| a.1 < TILES));
            assert!(asks.windows(2).all(|a| a[0].1 != a[1].1));
        }
        let doubles = asks(0).iter().filter(|a| a.0 == Do::Double).count();
        assert_eq!(doubles, 10);
    }
}
