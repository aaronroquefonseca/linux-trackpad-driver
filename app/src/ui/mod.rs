//! The window, and what ties its pages to the state.

mod about;
mod actions;
mod editor;
mod feel;
mod link;
mod pointer;
mod press_test;
mod test;
mod trackpad;
mod widgets;

use crate::actions::{setting_name, value_name};
use crate::demo;
use crate::draw::{pad, stage::Shake, stage::SHAKE_MS, Palette, Rect};
use crate::lang::{self, tr};
use crate::press::Event;
use crate::settings::{Layers, Scope, Settings, Value};
use crate::state::State;
use crate::trackpad::Trackpad;
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

type Hook = Rc<dyn Fn(&State)>;

/// A part of the window that is built again when its shape changes, and
/// otherwise only updated.
struct Part {
    bin: adw::Bin,
    build: fn(&Ctx) -> gtk::Widget,
    shape: fn(&State) -> String,
    built: RefCell<Option<String>>,
    sync: RefCell<Vec<Hook>>,
    frame: RefCell<Vec<Hook>>,
}

const PAGES: [&str; 4] = ["feel", "actions", "pointer", "trackpad"];
const STRIP: usize = 4;
const BAR: usize = 5;
const DIALOG: usize = 6;

pub struct Inner {
    pub state: RefCell<State>,
    /// Shows examples and never talks to the driver.
    demo: bool,
    link: link::Link,
    /// The pages, or why there are none.
    views: gtk::Stack,
    missing: adw::ToastOverlay,
    window: adw::ApplicationWindow,
    stack: adw::ViewStack,
    toasts: adw::ToastOverlay,
    parts: Vec<Part>,
    /// The part whose widgets are being made.
    building: Cell<usize>,
    syncing: Cell<bool>,
    animating: Cell<bool>,
    last_frame: Cell<i64>,
    shake: Cell<Option<(Instant, f64, f64)>>,
    asking: Cell<bool>,
    /// What a setting was before its switch turned it off, for each trackpad.
    last_on: RefCell<HashMap<(String, &'static str), i64>>,
    /// The toast about other trackpads, and the setting it is about.
    told: RefCell<Option<(String, adw::Toast)>>,
    /// Write the texts that are outside of the parts.
    texts: RefCell<Vec<Box<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Ctx(Rc<Inner>);

impl std::ops::Deref for Ctx {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl Ctx {
    /// Runs now and after every change, while the current part lives.
    pub fn on_sync(&self, f: impl Fn(&State) + 'static) {
        let hook: Hook = Rc::new(f);
        self.parts[self.building.get()].sync.borrow_mut().push(hook);
    }

    /// Runs on every frame while something moves on this part's page.
    pub fn on_frame(&self, f: impl Fn(&State) + 'static) {
        let hook: Hook = Rc::new(f);
        self.parts[self.building.get()]
            .frame
            .borrow_mut()
            .push(hook);
    }

    pub fn read<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.state.borrow())
    }

    /// Changes the state and updates the window. Does nothing when a control
    /// only reports the value it was just given.
    pub fn change(&self, f: impl FnOnce(&mut State)) {
        if self.syncing.get() {
            return;
        }
        let (before, was) = self.read(|s| (s.without_left_click(), s.settings.now().clone()));
        f(&mut self.state.borrow_mut());
        self.sync();
        let mut lost = self.read(State::without_left_click);
        lost.retain(|p| before.iter().all(|b| b.id != p.id));
        if let Some(pad) = lost.first().filter(|_| !self.asking.get()) {
            self.ask_to_keep(pad.title(), was);
        }
        self.push();
    }

    pub fn set(&self, key: &str, value: Value) {
        self.set_many(&[(key, value)]);
    }

    pub fn set_many(&self, values: &[(&str, Value)]) {
        if self.syncing.get() {
            return;
        }
        let was_told = self.read(|s| values.iter().all(|v| s.settings.get(s.pad(), v.0) == &v.1));
        let mut result = Ok(());
        let slow = values.iter().any(|v| v.0.starts_with("touchpad."));
        self.link.slow.set(slow);
        self.change(|s| result = s.set(values));
        if let Err(problem) = result {
            self.toasts.add_toast(adw::Toast::new(&problem));
        } else if !was_told {
            self.tell_about_holders(&values.iter().map(|v| v.0).collect::<Vec<_>>());
        }
    }

    /// After a change for all trackpads, names the ones it did not reach.
    fn tell_about_holders(&self, keys: &[&str]) {
        let key_now = keys.join(" ");
        if self.told.borrow().as_ref().is_some_and(|t| t.0 == key_now) {
            return;
        }
        let holders = self.read(|s| match s.scope {
            Scope::All => s.holders(keys),
            Scope::ThisOne => vec![],
        });
        if holders.is_empty() {
            return;
        }
        let names: Vec<_> = holders.iter().map(Trackpad::title).collect();
        let toast = adw::Toast::builder()
            .title(tr!(
                "{trackpads} keeps its own value",
                trackpads = names.join(tr!(", "))
            ))
            .use_markup(false)
            .button_label(tr!("Change It Too"))
            .build();
        let ctx = self.clone();
        let keys: Vec<_> = keys.iter().map(|key| key.to_string()).collect();
        toast.connect_button_clicked(move |_| {
            ctx.change(|s| {
                for (pad, key) in holders
                    .iter()
                    .flat_map(|p| keys.iter().map(move |k| (p, k)))
                {
                    s.settings.drop_own(pad, Some(key));
                }
            });
        });
        // Dragging a slider asks again and again; one toast is enough.
        let c = self.clone();
        toast.connect_dismissed(move |t| {
            c.told.borrow_mut().take_if(|(_, shown)| shown == t);
        });
        let old = self.told.replace(Some((key_now, toast.clone())));
        if let Some((_, old)) = old {
            old.dismiss();
        }
        self.toasts.add_toast(toast);
    }

    pub fn sync(&self) {
        if self.read(|s| s.pads.is_empty()) || self.syncing.replace(true) {
            return;
        }
        for (name, on) in self.read(|s| {
            let (undo, redo) = (s.settings.can_undo(), s.settings.can_redo());
            [("undo", undo), ("redo", redo)]
        }) {
            let action = self.window.lookup_action(name);
            let action = action.and_downcast::<gtk::gio::SimpleAction>();
            action.iter().for_each(|a| a.set_enabled(on));
        }
        for i in 0..self.parts.len() {
            let part = &self.parts[i];
            if i != DIALOG {
                let shape = self.read(part.shape);
                if part.built.borrow().as_ref() != Some(&shape) {
                    *part.built.borrow_mut() = Some(shape);
                    self.fill(i, |ctx| {
                        let widget = (part.build)(ctx);
                        part.bin.set_child(Some(&widget));
                    });
                }
            }
            let hooks = part.sync.borrow().clone();
            hooks.iter().for_each(|h| h(&self.state.borrow()));
        }
        self.syncing.set(false);
        self.wake();
    }

    /// Runs now and whenever the language changes.
    fn on_language(&self, write: impl Fn() + 'static) {
        write();
        self.texts.borrow_mut().push(Box::new(write));
    }

    fn translate(&self) {
        self.texts.borrow().iter().for_each(|write| write());
        for part in &self.parts {
            part.built.take();
        }
        self.show_missing_again();
        self.sync();
    }

    /// Builds a part's widgets, replacing its hooks.
    fn fill<T>(&self, part: usize, build: impl FnOnce(&Ctx) -> T) -> T {
        self.parts[part].sync.borrow_mut().clear();
        self.parts[part].frame.borrow_mut().clear();
        let before = self.building.replace(part);
        let out = build(self);
        self.building.set(before);
        out
    }

    fn page(&self) -> usize {
        let name = self.stack.visible_child_name();
        PAGES
            .iter()
            .position(|p| name.as_deref() == Some(*p))
            .unwrap_or(0)
    }

    /// Goes by the text color, which custom themes set too.
    pub fn palette(&self) -> Palette {
        let c = self.window.color();
        Palette::new(c.red() + c.green() + c.blue() > 1.5)
    }

    /// The desktop asks for less motion.
    pub fn still(&self) -> bool {
        !self.window.settings().is_gtk_enable_animations()
    }

    /// Plays a buzz on the trackpad and shows it in the picture.
    pub fn buzz(&self, event: Event) {
        if self.read(|s| s.pads.is_empty()) {
            return;
        }
        if !self.demo {
            self.play(event);
        }
        let shake = self.read(|s| {
            let feel = s.feel();
            let (buzz, at) = match event {
                Event::Click => (feel.click_buzz, feel.click),
                _ => (feel.force_buzz, feel.force.unwrap_or(feel.click)),
            };
            buzz.map(|b| (Instant::now(), b.strength, at / feel.max))
        });
        self.shake.set(shake);
        self.wake();
    }

    pub fn shake(&self) -> Option<Shake> {
        let (start, strength, depth) = self.shake.get()?;
        let age = start.elapsed().as_secs_f64() * 1000.;
        (age < SHAKE_MS).then_some(Shake {
            age,
            strength,
            depth,
        })
    }

    /// Starts painting frames until nothing moves.
    pub fn wake(&self) {
        if self.animating.replace(true) {
            return;
        }
        self.last_frame.set(0);
        let ctx = self.clone();
        self.window.add_tick_callback(move |_, clock| {
            let now = clock.frame_time();
            let last = ctx.last_frame.replace(now);
            let dt = if last == 0 {
                16.
            } else {
                (now - last) as f64 / 1000.
            };
            let moving = ctx.frame(dt.min(50.));
            ctx.animating.set(moving);
            if moving {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    fn frame(&self, dt: f64) -> bool {
        if self.read(|s| s.pads.is_empty()) {
            return false;
        }
        let page = self.page();
        let mut moving = self.shake().is_some();
        if page < 2 {
            let (events, max) = {
                let mut s = self.state.borrow_mut();
                let feel = s.feel();
                (s.press.advance(dt, &feel), feel.max)
            };
            moving |= events.is_some();
            for (_, buzz) in events.into_iter().flatten() {
                if let Some(b) = buzz {
                    let depth = self.read(|s| s.press.pressure) / max;
                    self.shake.set(Some((Instant::now(), b.strength, depth)));
                }
            }
        }
        let hooks = self.parts[page].frame.borrow().clone();
        hooks.iter().for_each(|h| h(&self.state.borrow()));
        let shows_gesture = page == 1 && self.read(|s| s.highlight.ends_with("_5"));
        moving || ((page == 2 || shows_gesture) && self.window.is_active())
    }

    pub fn highlight(&self, part: &'static str) {
        if self.syncing.get() || self.read(|s| s.highlight == part) {
            return;
        }
        self.state.borrow_mut().highlight = part;
        self.wake();
    }

    /// A change that may leave no way to click undoes itself.
    fn ask_to_keep(&self, name: String, was: Layers) {
        self.asking.set(true);
        let dialog = adw::AlertDialog::new(Some(tr!("Can you still click?")), None);
        dialog.add_responses(&[("back", tr!("_Go Back")), ("keep", tr!("_Keep It"))]);
        dialog.set_default_response(Some("back"));
        dialog.set_close_response("back");
        let text = move |left: u32| {
            tr!("Nothing does a left click on {trackpad} now. This goes back by itself in {seconds} seconds.", trackpad = name, seconds = left)
        };
        dialog.set_body(&text(10));
        let timer = {
            let (dialog, left) = (dialog.downgrade(), Cell::new(10));
            glib::timeout_add_seconds_local(1, move || {
                left.set(left.get() - 1);
                let Some(dialog) = dialog.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if left.get() == 0 {
                    dialog.close();
                    return glib::ControlFlow::Break;
                }
                dialog.set_body(&text(left.get()));
                glib::ControlFlow::Continue
            })
        };
        let (ctx, timer) = (self.clone(), Cell::new(Some(timer)));
        let declined = self.read(|s| s.settings.now().clone());
        dialog.connect_response(None, move |_, response| {
            // Already gone when it was the timer that closed the dialog.
            if let Some(source) = timer.take() {
                if let Some(s) = glib::MainContext::default().find_source_by_id(&source) {
                    s.destroy();
                }
            }
            ctx.asking.set(false);
            if response == "back" {
                ctx.change(|s| s.settings.go_back(&declined, was.clone()));
            } else {
                ctx.push();
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Shows a dialog whose widgets follow the state until it closes.
    pub fn dialog(&self, title: &str, build: impl FnOnce(&Ctx, &adw::Dialog) -> gtk::Widget) {
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(560)
            .build();
        let content = self.fill(DIALOG, |ctx| build(ctx, &dialog));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&content)
            .build();
        view.set_content(Some(&scroll));
        // Everything in it applies at once, so closing loses nothing.
        let outside = gtk::GestureClick::new();
        let began = Rc::new(Cell::new(false));
        let is_outside = {
            let (view, dialog) = (view.downgrade(), dialog.downgrade());
            move |x: f64, y: f64| {
                let (Some(view), Some(dialog)) = (view.upgrade(), dialog.upgrade()) else {
                    return false;
                };
                let point = gtk::graphene::Point::new(x as f32, y as f32);
                view.compute_bounds(&dialog)
                    .is_some_and(|bounds| !bounds.contains_point(&point))
            }
        };
        let (start, test) = (began.clone(), is_outside.clone());
        outside.connect_pressed(move |_, _, x, y| start.set(test(x, y)));
        let shown = dialog.downgrade();
        outside.connect_released(move |_, _, x, y| {
            if let Some(dialog) = shown.upgrade().filter(|_| began.get() && is_outside(x, y)) {
                dialog.close();
            }
        });
        dialog.add_controller(outside);
        dialog.set_child(Some(&view));
        let ctx = self.clone();
        dialog.connect_closed(move |_| ctx.fill(DIALOG, |_| ()));
        dialog.present(Some(&self.window));
        self.sync();
    }
}

/// Side by side, or below each other in a narrow window.
fn across(narrow: bool) -> gtk::Orientation {
    match narrow {
        true => gtk::Orientation::Vertical,
        false => gtk::Orientation::Horizontal,
    }
}

/// Shows the trackpads to choose from, and who a change is for.
fn strip(ctx: &Ctx) -> gtk::Widget {
    let row = gtk::Box::builder().spacing(6).build();
    let viewport = gtk::Viewport::builder().child(&row).build();
    let mut group: Option<gtk::ToggleButton> = None;
    let pads: Vec<_> = ctx.read(|s| s.connected().cloned().collect());
    let many = pads.len() > 1;
    let narrow = ctx.read(|s| s.narrow);
    for trackpad in pads {
        let thumb = gtk::DrawingArea::builder()
            .content_width(54)
            .content_height(40)
            .build();
        let (ctx2, shown) = (ctx.clone(), trackpad.clone());
        thumb.set_draw_func(move |_, cr, w, h| {
            let finish = ctx2.read(|s| s.finish(&shown.id));
            let r = Rect {
                x: 0.,
                y: 0.,
                w: w as f64,
                h: h as f64,
            };
            pad::flat(cr, &shown, finish, r);
        });
        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        text.set_valign(gtk::Align::Center);
        let name = gtk::Label::builder()
            .label(trackpad.short_title())
            .xalign(0.)
            .width_chars(10)
            .max_width_chars(24)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let sub = gtk::Label::builder()
            .xalign(0.)
            .css_classes(["caption", "dim-label"])
            .build();
        text.append(&name);
        text.append(&sub);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        content.append(&thumb);
        content.append(&text);
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["flat", "pad-tab"])
            .build();
        button.set_group(group.as_ref());
        group.get_or_insert(button.clone());
        let id = trackpad.id.clone();
        let c = ctx.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                c.change(|s| s.select(&id));
            }
        });
        let b = button.clone();
        let view = viewport.downgrade();
        ctx.on_sync(move |s| {
            let chosen = s.pad().id == trackpad.id;
            if chosen && !b.is_active() {
                let (view, b) = (view.clone(), b.clone());
                // Once it has a place.
                glib::idle_add_local_once(move || {
                    if let Some(view) = view.upgrade() {
                        view.scroll_to(&b, None);
                    }
                });
            }
            b.set_active(chosen);
            thumb.queue_draw();
            let own = s.settings.own_keys(&trackpad).len();
            sub.set_label(&match own {
                _ if !s.is_on(&trackpad) => tr!("Handled by Linux").to_string(),
                // What it was when this was built may be old.
                _ if s
                    .pads
                    .iter()
                    .any(|p| p.id == trackpad.id && p.native.is_some()) =>
                {
                    tr!("Not ready yet").to_string()
                }
                0 => tr(trackpad.connection).to_string(),
                1 => tr!("1 setting of its own").to_string(),
                n => tr!("{count} settings of its own", count = n),
            });
        });
        row.append(&button);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .child(&viewport)
        .build();
    let bar = gtk::Box::builder()
        .spacing(if narrow { 6 } else { 12 })
        .orientation(across(narrow))
        .css_classes(["strip"])
        .build();
    bar.append(&scroll);
    if many {
        let label = gtk::Label::builder()
            .label(tr!("Change"))
            .css_classes(["dim-label"])
            .build();
        let scopes = widgets::segments(
            ctx,
            &[
                (tr!("All trackpads"), Scope::All),
                (tr!("Only this one"), Scope::ThisOne),
            ],
            |s| s.scope,
            |ctx, scope| ctx.change(|s| s.scope = scope),
        );
        let pick = gtk::Box::builder()
            .spacing(8)
            .valign(gtk::Align::Center)
            .build();
        pick.append(&label);
        pick.append(&scopes);
        bar.append(&pick);
    }
    bar.upcast()
}

/// Compares with the settings from before, and takes changes back.
fn bar(ctx: &Ctx) -> gtk::Widget {
    let row = gtk::Box::builder()
        .spacing(10)
        .css_classes(["changes"])
        .build();
    let compare = widgets::segments(
        ctx,
        &[(tr!("Before"), true), (tr!("Now"), false)],
        |s| s.settings.showing_before(),
        |ctx, before| {
            ctx.change(|s| {
                s.settings.show_before(before);
                let feel = s.feel();
                s.press.show_example(&feel);
            })
        },
    );
    let left = gtk::Box::builder().spacing(10).build();
    let right = gtk::Box::builder().spacing(10).build();
    row.append(&left);
    row.append(&right);
    left.append(&compare);
    let status = gtk::Label::builder()
        .hexpand(true)
        .xalign(0.)
        .wrap(true)
        .build();
    left.append(&status);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .width_request(320)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(360)
        .child(&list)
        .build();
    let popover = gtk::Popover::builder().child(&scroll).build();
    let count = gtk::MenuButton::builder()
        .popover(&popover)
        .direction(gtk::ArrowType::Up)
        .build();
    right.append(&count);
    let undo_all = gtk::Button::with_label(tr!("Undo All"));
    let c = ctx.clone();
    undo_all.connect_clicked(move |_| c.change(|s| s.settings.undo_all()));
    right.append(&undo_all);
    let done = gtk::Button::builder()
        .label(tr!("Looks Good"))
        .css_classes(["suggested-action"])
        .build();
    let c = ctx.clone();
    done.connect_clicked(move |_| c.keep(false));
    right.append(&done);

    let revealer = gtk::Revealer::builder()
        .child(&row)
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .build();
    let (reveal, c) = (revealer.clone(), ctx.clone());
    ctx.on_sync(move |s| {
        let changes = s.settings.changes(&s.pads);
        reveal.set_reveal_child(!changes.is_empty());
        row.set_orientation(across(s.narrow));
        // Not all as wide as the longest: that is too much in some languages.
        for button in [
            count.upcast_ref::<gtk::Widget>(),
            undo_all.upcast_ref(),
            done.upcast_ref(),
        ] {
            button.set_hexpand(s.narrow);
        }
        status.set_label(if s.settings.showing_before() {
            tr!("You are using your old settings.")
        } else {
            tr!("Your changes are on, but not saved yet.")
        });
        count.set_label(&match changes.len() {
            1 => tr!("1 change").to_string(),
            n => tr!("{count} changes", count = n),
        });
        list.remove_all();
        for change in changes {
            let only = change.only.as_ref().map_or(String::new(), |ids| {
                let pad = s.pads.iter().find(|p| ids.contains(&p.ids[0]));
                let name = pad.map_or(tr!("another trackpad").into(), Trackpad::title);
                tr!("Only {trackpad}: ", trackpad = name)
            });
            let name = |value: &Value| {
                // The driver knows a built-in touchpad by its kernel name.
                let named = s.pads.iter().find(|p| {
                    change.key == "touchpad.device" && *value == Value::text(&p.kernel_name)
                });
                named.map_or_else(|| value_name(&change.key, value), |p| p.title())
            };
            let (from, to) = (name(&change.from), name(&change.to));
            let line = adw::ActionRow::builder()
                .title(setting_name(&change.key))
                .subtitle(glib::markup_escape_text(&format!("{only}{from} → {to}")))
                .build();
            let undo = gtk::Button::builder()
                .label(tr!("Undo"))
                .valign(gtk::Align::Center)
                .build();
            let c = c.clone();
            undo.connect_clicked(move |_| c.change(|s| s.settings.undo_change(&change)));
            line.add_suffix(&undo);
            list.append(&line);
        }
    });
    revealer.upcast()
}

/// Lets the user see the app with other trackpads.
fn choose_demo_pads(ctx: &Ctx) {
    ctx.dialog(tr!("Example Trackpads"), |ctx, _| {
        let group = adw::PreferencesGroup::builder()
            .description(tr!("See how the app looks with other trackpads connected."))
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(18)
            .margin_end(18)
            .build();
        for pad in ctx.read(|s| s.pads.clone()) {
            let row = adw::SwitchRow::builder()
                .title(pad.title())
                .subtitle(trackpad::summary(&pad))
                .build();
            let (c, id) = (ctx.clone(), pad.id.clone());
            row.connect_active_notify(move |r| {
                let on = r.is_active();
                c.change(|s| s.connect(&id, on));
            });
            let (r, id) = (row.clone(), pad.id);
            ctx.on_sync(move |s| {
                let on = s.connected().any(|p| p.id == id);
                widgets::show_on(&r, on);
                // One has to stay.
                r.set_sensitive(!on || s.connected().count() > 1);
            });
            group.add(&row);
        }
        group.upcast()
    });
}

fn part(build: fn(&Ctx) -> gtk::Widget, shape: fn(&State) -> String) -> Part {
    Part {
        bin: adw::Bin::new(),
        build,
        shape,
        built: RefCell::default(),
        sync: RefCell::default(),
        frame: RefCell::default(),
    }
}

/// What a page about a trackpad is built for.
fn what(s: &State) -> String {
    let p = s.pad();
    let can = (p.size_mm, p.fingers, p.pressure, p.buzz, p.is_unsupported());
    format!("{} {} {can:?} {}", p.id, p.title(), s.is_demo())
}

fn how(s: &State) -> String {
    let has = ["force.release_mode", "haptics.single_release_ms"].map(|key| s.pad().supports(key));
    format!(
        "{} {} {} {has:?}",
        what(s),
        s.is_on(s.pad()),
        s.feel().switch
    )
}

/// Starts in the language the user picked, or the system's. Runs before GTK.
pub fn start_language(app: &adw::Application) {
    let choice = link::language();
    lang::start(&choice);
    let kind = String::static_variant_type();
    let action = gtk::gio::SimpleAction::new_stateful("language", Some(&kind), &choice.into());
    action.connect_change_state(|action, choice| {
        let code = choice.and_then(|c| c.str());
        if let (Some(choice), Some(code)) = (choice, code) {
            lang::choose(code);
            action.set_state(choice);
        }
    });
    app.add_action(&action);
}

fn menu(ctx: &Ctx) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .primary(true)
        .build();
    let b = button.clone();
    ctx.on_language(move || {
        let languages = gtk::gio::Menu::new();
        let system = (lang::SYSTEM, tr!("Same as the system"));
        let all = lang::LANGUAGES.iter().map(|l| (l.code, l.name));
        for (code, name) in std::iter::once(system).chain(all) {
            let item = gtk::gio::MenuItem::new(Some(name), None);
            item.set_action_and_target_value(Some("app.language"), Some(&code.into()));
            languages.append_item(&item);
        }
        let menu = gtk::gio::Menu::new();
        let more = gtk::gio::Menu::new();
        more.append(Some(tr!("Tests…")), Some("win.tests"));
        menu.append_section(None, &more);
        menu.append_section(Some(tr!("Language")), &languages);
        let about = gtk::gio::Menu::new();
        about.append(Some(tr!("About and Feedback")), Some("win.about"));
        menu.append_section(None, &about);
        b.set_menu_model(Some(&menu));
        b.set_tooltip_text(Some(tr!("Main Menu")));
    });
    button
}

pub fn window(app: &adw::Application, demo: bool) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    let stack = adw::ViewStack::new();
    let toasts = adw::ToastOverlay::new();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .default_width(1000)
        .default_height(900)
        .width_request(410)
        .height_request(420)
        .build();
    gtk::style_context_add_provider_for_display(
        &WidgetExt::display(&window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let state = match demo {
        true => State::demo(),
        false => State::new(
            vec![],
            Settings::new(demo::catalog(), Layers::default(), Layers::default()),
        ),
    };
    let views = gtk::Stack::new();
    let missing = adw::ToastOverlay::new();
    let ctx = Ctx(Rc::new(Inner {
        state: RefCell::new(state),
        demo,
        link: Default::default(),
        views: views.clone(),
        missing: missing.clone(),
        window: window.clone(),
        stack: stack.clone(),
        toasts: toasts.clone(),
        parts: vec![
            part(feel::page, how),
            part(actions::page, how),
            part(pointer::page, how),
            part(trackpad::page, what),
            part(strip, |s| {
                let pads: Vec<_> = s.connected().map(|p| (&p.id, &p.name, p.size_mm)).collect();
                format!("{} {pads:?}", s.narrow)
            }),
            part(bar, |_| String::new()),
            part(|_| adw::Bin::new().upcast(), |_| String::new()),
        ],
        building: Cell::new(0),
        syncing: Cell::new(false),
        animating: Cell::new(false),
        last_frame: Cell::new(0),
        shake: Cell::new(None),
        asking: Cell::new(false),
        last_on: RefCell::default(),
        told: RefCell::default(),
        texts: RefCell::default(),
    }));

    let w = window.clone();
    ctx.on_language(move || {
        w.set_title(Some(match demo {
            true => tr!("Trackpad Studio (Demo)"),
            false => "Trackpad Studio",
        }))
    });

    let icons = [
        "power-profile-performance-symbolic",
        "input-keyboard-symbolic",
        "input-mouse-symbolic",
        "input-touchpad-symbolic",
    ];
    for (i, icon) in icons.into_iter().enumerate() {
        let clamp = adw::Clamp::builder()
            .maximum_size(920)
            .tightening_threshold(880)
            .child(&ctx.parts[i].bin)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();
        let page = stack.add_titled_with_icon(&scroll, Some(PAGES[i]), "", icon);
        ctx.on_language(move || {
            let titles = [tr!("Feel"), tr!("Actions"), tr!("Pointer"), tr!("Trackpad")];
            page.set_title(Some(titles[i]));
        });
    }
    let c = ctx.clone();
    stack.connect_visible_child_notify(move |_| {
        c.state.borrow_mut().highlight = "";
        c.sync();
    });

    let header = adw::HeaderBar::new();
    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    header.set_title_widget(Some(&switcher));
    let undo = gtk::Button::from_icon_name("edit-undo-symbolic");
    undo.set_action_name(Some("win.undo"));
    let redo = gtk::Button::from_icon_name("edit-redo-symbolic");
    redo.set_action_name(Some("win.redo"));
    header.pack_start(&undo);
    header.pack_start(&redo);
    header.pack_end(&menu(&ctx));
    ctx.on_language(move || {
        undo.set_tooltip_text(Some(tr!("Undo")));
        redo.set_tooltip_text(Some(tr!("Redo")));
    });

    let banner = adw::Banner::builder().revealed(demo).build();
    let b = banner.clone();
    ctx.on_language(move || {
        b.set_title(tr!(
            "Demo with example trackpads. Your real trackpad does not change."
        ));
        b.set_button_label(Some(tr!("Choose Trackpads")));
    });
    let c = ctx.clone();
    banner.connect_button_clicked(move |_| choose_demo_pads(&c));

    let view = adw::ToolbarView::builder()
        .top_bar_style(adw::ToolbarStyle::RaisedBorder)
        .build();
    view.add_top_bar(&header);
    view.add_top_bar(&banner);
    view.add_top_bar(&ctx.parts[STRIP].bin);
    // Around the page only, so that a toast does not cover the bar below.
    toasts.set_child(Some(&stack));
    view.set_content(Some(&toasts));
    view.add_bottom_bar(&ctx.parts[BAR].bin);
    let narrow_switcher = adw::ViewSwitcherBar::builder().stack(&stack).build();
    view.add_bottom_bar(&narrow_switcher);
    let off = adw::ToolbarView::new();
    let off_header = adw::HeaderBar::new();
    off_header.pack_end(&menu(&ctx));
    off.add_top_bar(&off_header);
    off.set_content(Some(&missing));
    views.add_named(&off, Some("missing"));
    views.add_named(&view, Some("main"));
    views.set_visible_child_name(if demo { "main" } else { "missing" });
    window.set_content(Some(&views));

    let narrow = adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        760.,
        adw::LengthUnit::Sp,
    );
    let narrow = adw::Breakpoint::new(narrow);
    narrow.add_setter(
        &header,
        "title-widget",
        Some(&None::<gtk::Widget>.to_value()),
    );
    narrow.add_setter(&narrow_switcher, "reveal", Some(&true.to_value()));
    // Not while the window is still placing its widgets.
    let set = |ctx: &Ctx, narrow: bool| {
        let c = ctx.clone();
        glib::idle_add_local_once(move || c.change(|s| s.narrow = narrow));
    };
    let c = ctx.clone();
    narrow.connect_apply(move |_| set(&c, true));
    let c = ctx.clone();
    narrow.connect_unapply(move |_| set(&c, false));
    window.add_breakpoint(narrow);

    actions_and_keys(app, &ctx);
    if let Some(action) = app.lookup_action("language") {
        let inner = Rc::downgrade(&ctx.0);
        action.connect_notify_local(Some("state"), move |action, _| {
            let choice = action.property::<Option<glib::Variant>>("state");
            let choice = choice.and_then(|c| c.get::<String>());
            if let Some((inner, choice)) = inner.upgrade().zip(choice) {
                let ctx = Ctx(inner);
                ctx.translate();
                ctx.save_language(&choice);
            }
        });
    }
    let c = ctx.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| c.sync());
    let c = ctx.clone();
    window.connect_is_active_notify(move |w| {
        c.watch(w.is_active());
        c.wake();
    });
    ctx.sync();
    window.present();
    if demo {
        return;
    }
    ctx.load_finishes();
    ctx.connect();
    let c = ctx.clone();
    window.connect_close_request(move |_| match c.finish() {
        true => glib::Propagation::Proceed,
        false => glib::Propagation::Stop,
    });
    // Before the driver ends the trial.
    glib::timeout_add_seconds_local(45, move || {
        ctx.renew();
        glib::ControlFlow::Continue
    });
}

fn actions_and_keys(app: &adw::Application, ctx: &Ctx) {
    let add = |name: &str, keys: &[&str], f: Box<dyn Fn(&Ctx)>| {
        let action = gtk::gio::SimpleAction::new(name, None);
        let c = ctx.clone();
        action.connect_activate(move |_, _| f(&c));
        ctx.window.add_action(&action);
        app.set_accels_for_action(&format!("win.{name}"), keys);
    };
    let undo = |c: &Ctx| c.change(|s| s.settings.undo());
    add("undo", &["<Ctrl>z"], Box::new(undo));
    let redo = |c: &Ctx| c.change(|s| s.settings.redo());
    add("redo", &["<Ctrl><Shift>z"], Box::new(redo));
    add("tests", &[], Box::new(test::choose));
    add("about", &[], Box::new(about::open));
    for (i, page) in PAGES.into_iter().enumerate() {
        let show = move |c: &Ctx| c.stack.set_visible_child_name(page);
        add(page, &[&format!("<Alt>{}", i + 1)], Box::new(show));
    }
    for i in 0..9 {
        let select = move |c: &Ctx| {
            let id = c.read(|s| s.connected().nth(i).map(|p| p.id.clone()));
            if let Some(id) = id {
                c.change(|s| s.select(&id));
            }
        };
        add(
            &format!("pad{i}"),
            &[&format!("<Ctrl>{}", i + 1)],
            Box::new(select),
        );
    }
    app.set_accels_for_action("window.close", &["<Ctrl>w", "<Ctrl>q"]);
}
