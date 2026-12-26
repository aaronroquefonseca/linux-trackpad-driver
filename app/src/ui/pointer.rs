//! How the pointer follows a finger.

use super::widgets::*;
use super::Ctx;
use crate::draw::motion::{self, Motion};
use crate::draw::Rect;
use crate::settings::Value;
use crate::state::State;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const KEY: &str = "pointer.output_rate_hz";

pub fn page(ctx: &Ctx) -> gtk::Widget {
    if_on(ctx, build)
}

/// The refresh rate of the screen the window is on.
fn screen_hz(ctx: &Ctx) -> f64 {
    let surface = ctx.window.surface();
    let monitor = surface.and_then(|s| s.display().monitor_at_surface(&s));
    match monitor.map_or(0, |m| m.refresh_rate()) {
        0 => 60.,
        rate => rate as f64 / 1000.,
    }
}

/// Reports a second from the trackpad. Before it is measured, what a Magic
/// Trackpad sends by itself, for the picture.
fn report_hz(s: &State) -> f64 {
    s.pad().report_hz.filter(|hz| *hz > 0).unwrap_or(90).into()
}

/// Positions a second sent to the desktop, 0 when smoothing is off. None when
/// the driver has not started it yet.
fn output_hz(s: &State, screen: f64) -> Option<f64> {
    match s.settings.get(s.pad(), KEY) {
        Value::Int(v) => Some(*v as f64),
        _ if !s.is_demo() => s.pad().output_hz.map(f64::from),
        _ => Some((screen * 2.).min(500.)),
    }
}

fn build(ctx: &Ctx) -> gtk::Widget {
    let motion = Rc::new(RefCell::new(Motion::default()));
    let glass = Rc::new(Cell::new(Rect {
        x: 0.,
        y: 0.,
        w: 1.,
        h: 1.,
    }));
    let area = gtk::DrawingArea::builder()
        .content_height(290)
        .content_width(290)
        .build();
    let name = tr!("Your finger on the trackpad, and the pointer following it on the screen");
    area.update_property(&[gtk::accessible::Property::Label(name)]);
    let (c, m, g) = (ctx.clone(), motion.clone(), glass.clone());
    area.set_draw_func(move |area, cr, w, h| {
        let t = area
            .frame_clock()
            .map_or(0., |f| f.frame_time() as f64 / 1000.);
        let screen = screen_hz(&c);
        c.read(|s| {
            let speed = s.settings.int(s.pad(), "pointer.speed") as f64 / 100.;
            m.borrow_mut().advance(t, speed, report_hz(s));
            let view = motion::View {
                pal: c.palette(),
                pad: s.pad(),
                finish: s.finish(&s.pad().id),
                report_hz: report_hz(s),
                output_hz: output_hz(s, screen).unwrap_or(0.),
            };
            g.set(motion::draw(cr, &m.borrow(), &view, t, w as f64, h as f64));
        })
    });
    let hover = gtk::EventControllerMotion::new();
    hover.connect_motion(move |hover, x, y| {
        let r = glass.get();
        let at = ((x - r.x) / r.w, (y - r.y) / r.h);
        let inside = (0. ..1.).contains(&at.0) && (0. ..1.).contains(&at.1);
        let clock = hover.widget().and_then(|w| w.frame_clock());
        if let Some(clock) = clock.filter(|_| inside) {
            motion.borrow_mut().user = Some((at, clock.frame_time() as f64 / 1000.));
        }
    });
    area.add_controller(hover);
    let a = area.clone();
    ctx.on_frame(move |_| a.queue_draw());
    let picture = panel(&[area.upcast_ref()]);

    let mut speed = Slider::new(
        "pointer.speed",
        tr!("Pointer speed"),
        (1, 1000),
        (tr!("Slow"), tr!("Fast")),
        |_, v| match v {
            100 => tr!("The pointer moves exactly as far as your desktop settings say.").into(),
            101.. => tr!(
                "The pointer moves {times} times as far for the same finger movement.",
                times = format!("{:.1}", v as f64 / 100.)
            ),
            _ => tr!(
                "The pointer moves {percent}% as far for the same finger movement.",
                percent = v
            ),
        },
    );
    (speed.curve, speed.unit) = (Curve::Times, "%");

    let kinds = [(tr!("Automatic"), 0u8), (tr!("Off"), 1), (tr!("Choose"), 2)];
    let kind = segments(
        ctx,
        &kinds,
        |s| match s.settings.get(s.pad(), KEY) {
            Value::Int(0) => 1,
            Value::Int(_) => 2,
            _ => 0,
        },
        |ctx, kind| {
            let value = match kind {
                0 => Value::text("auto"),
                1 => Value::Int(0),
                _ => Value::Int(240),
            };
            ctx.set(KEY, value);
        },
    );
    let text = soft("");
    text.add_css_class("caption");
    let mut rate = Slider::new(
        KEY,
        tr!("Positions per second"),
        (60, 500),
        (tr!("Fewer"), tr!("More")),
        |_, _| tr!("Twice your screen's refresh rate is a good choice.").into(),
    );
    rate.curve = Curve::Even;
    let rate = rate.build(ctx);
    let smoothing = panel(&[
        heading(tr!("Smoothing")).upcast_ref(),
        kind.upcast_ref(),
        text.upcast_ref(),
        &rate,
    ]);
    let c = ctx.clone();
    ctx.on_sync(move |s| {
        area.queue_draw();
        let value = s.settings.get(s.pad(), KEY);
        rate.set_visible(matches!(value, Value::Int(1..)));
        let reports = report_hz(s);
        text.set_label(&match (value, output_hz(s, screen_hz(&c))) {
            (Value::Int(0), _) => tr!("The pointer moves only when the trackpad reports. No added delay.").to_string(),
            (Value::Int(_), _) => tr!("Always fills in movement at this rate.").into(),
            (_, None) => tr!("Fills in movement between the trackpad's reports, to match your screen. Touch the trackpad to start it.").into(),
            // Driver 0.1.6 smooths only for a screen faster than the trackpad.
            (_, Some(0.)) => tr!("Off for now: this driver version smooths only when your screen is faster than the trackpad.").into(),
            (_, Some(hz)) => tr!("Your trackpad reports about {reports} times a second. Fills in the movement in between, {positions} positions a second to match your screen. Adds a tiny delay.", reports = reports, positions = hz),
        });
    });
    super::widgets::page(
        ctx,
        tr!("Pointer movement"),
        tr!("Move over the pad in the picture. The screen shows how the pointer follows."),
        "pointer.speed",
        &[
            &picture,
            &panels(vec![panel(&[&speed.build(ctx)]), smoothing]),
        ],
    )
}
