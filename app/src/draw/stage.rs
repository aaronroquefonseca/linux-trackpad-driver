//! The press picture: the pad taken apart on the right, and the press as a
//! line going through the same depths on the left.

use super::pad::{look, LAPTOP_CASE, LAPTOP_PAD};
use super::*;
use crate::press::{Event, Feel, Level, Press, Sample, WINDOW_MS};
use crate::trackpad::{Finish, Trackpad};
use std::f64::consts::PI;

pub const HEIGHT: f64 = 398.;
/// Height of the surface, and of the deepest pressure below it.
const TOP: f64 = 116.;
const DEPTH: f64 = 200.;

/// The pad is seen from the front left, half from above.
const COS: f64 = 0.812;
const SIN: f64 = 0.5836;
const TILT: f64 = 0.5;

/// A buzz being shown: milliseconds since it started, 0 to 1, and its depth
/// as pressure from 0 to 1.
#[derive(Clone, Copy)]
pub struct Shake {
    pub age: f64,
    pub strength: f64,
    pub depth: f64,
}

pub const SHAKE_MS: f64 = 320.;

pub struct Stage<'a> {
    pub pal: Palette,
    pub pad: &'a Trackpad,
    pub finish: Finish,
    pub feel: &'a Feel,
    pub press: &'a Press,
    /// The part of the picture a setting is about.
    pub highlight: &'a str,
    /// What a click and a force click do.
    pub names: [String; 2],
    pub buzz: Option<Shake>,
    /// The desktop asks for less motion.
    pub still: bool,
}

/// Light presses get more room: that is where most settings are.
pub fn depth(pressure: f64, max: f64) -> f64 {
    (pressure / max).clamp(0., 1.).sqrt() * DEPTH
}

pub fn pressure_at(y: f64, max: f64) -> f64 {
    max * ((y - TOP) / DEPTH).clamp(0., 1.).powi(2)
}

struct Layout {
    /// Center of the pad, right end of the graph, left end of the line.
    cx: f64,
    graph: f64,
    start: f64,
    half: f64,
    wide: bool,
}

fn layout(w: f64) -> Layout {
    let scale = (w * 0.00205).clamp(0.72, 1.55);
    let half = 98.5 * scale;
    let cx = w - half - 6.;
    let wide = w > 520.;
    Layout {
        cx,
        graph: cx - half - 26.,
        start: if wide { 138. } else { 78. },
        half,
        wide,
    }
}

/// The points to draw. The trackpad only knows whole numbers, so a slow press
/// comes as steps of one. Where one changes to the next, the real pressure is
/// between both, so the line goes through there: never more than half a unit off.
fn smooth(trace: &[Sample]) -> Vec<Sample> {
    /// How far a step gives way to a long rest at one value.
    const WAY_MS: f64 = 60.;
    /// It also sends one value again while its own buzz shakes it. On the way
    /// up or down only the first of them is real.
    const REPEATS: usize = 4;
    let runs: Vec<_> = trace.chunk_by(|a, b| a.1 == b.1).collect();
    let mut points = vec![];
    for (i, run) in runs.iter().enumerate() {
        let (from, to, value) = (run[0].0, run[run.len() - 1].0, run[0].1);
        let step = |other: Option<&&[Sample]>| other.map_or(0., |o| o[0].1 - value);
        let (before, after) = (
            step(i.checked_sub(1).map(|h| &runs[h])),
            step(runs.get(i + 1)),
        );
        let way = ((to - from) / 2.).min(WAY_MS);
        let is_step = |by: f64| by != 0. && by.abs() <= 1.;
        let start = if is_step(before) { from + way } else { from };
        let end = if is_step(after) { to - way } else { to };
        let goes_on = before * after < 0.;
        if start < end || !goes_on || !is_step(before) || !is_step(after) {
            points.push((start, value, false));
        }
        if start < end && !(goes_on && run.len() <= REPEATS) {
            points.push((end, value, false));
        }
        if let Some(next) = runs.get(i + 1).filter(|_| is_step(after)) {
            points.push(((to + next[0].0) / 2., value + after / 2., false));
        }
    }
    points
}

/// The level whose handle is at this point.
pub fn handle_at(w: f64, feel: &Feel, x: f64, y: f64) -> Option<Event> {
    let l = layout(w);
    if feel.switch || !(l.graph - 14. ..l.graph + 40.).contains(&x) {
        return None;
    }
    let near = |p: f64| (y - TOP - depth(p, feel.max)).abs();
    let click = (Event::Click, near(feel.click));
    let force = feel.force.map(|f| (Event::Force, near(f)));
    let best = force.filter(|f| f.1 < click.1).unwrap_or(click);
    (best.1 < 16.).then_some(best.0)
}

impl Stage<'_> {
    pub fn draw(&self, cr: &Context, w: f64) {
        let (pal, feel, press) = (&self.pal, self.feel, self.press);
        let l = layout(w);
        let at = |p: f64| TOP + depth(p, feel.max);
        let (y_click, y_tip) = (at(feel.click), at(press.pressure));
        let y_force = feel.force.map(at);
        let bottom = TOP + DEPTH;

        // What each depth means.
        let band = |a: f64, b: f64, c: Color| {
            c.set(cr);
            cr.rectangle(0., a, l.graph, (b - a).max(0.));
            let _ = cr.fill();
        };
        let tint = if pal.dark { 0.17 } else { 0.11 };
        band(TOP, y_click, pal.soft.alpha(0.11));
        band(y_click, y_force.unwrap_or(bottom), pal.click.alpha(tint));
        if let Some(y) = y_force {
            band(y, bottom, pal.force.alpha(tint + 0.04));
        }

        let k = (l.graph - l.start) / WINDOW_MS;
        let x_at = |t: f64| l.graph - (press.time - t) * k;
        self.line(cr, &l, &x_at, (y_click, y_force));

        let name = |a: f64, b: f64, title: &str, sub: &str, c: Color| {
            let (h, mid) = (b - a, (a + b) / 2.);
            if h < 17. {
                return;
            }
            let two = l.wide && h > 38.;
            let y = if two { mid - 2. } else { mid + 4. };
            Text::new(13., c).bold().draw(cr, 10., y, title);
            if two {
                Text::new(12., pal.soft).draw(cr, 10., mid + 14., sub);
            }
        };
        name(
            TOP,
            y_click,
            tr!("Resting"),
            tr!("Moves the pointer"),
            pal.ink,
        );
        let click_end = y_force.unwrap_or(bottom);
        name(y_click, click_end, tr!("Click"), &self.names[0], pal.click);
        if let Some(y) = y_force {
            name(y, bottom, tr!("Force click"), &self.names[1], pal.force);
        }
        Text::new(12., pal.soft).draw(cr, 10., TOP - 10., tr!("Surface of the pad"));

        self.rule(cr, &l, TOP, pal.soft, "top", false);
        if self.highlight == "release" {
            let y = at(feel.release);
            cr.set_dash(&[4., 4.], 0.);
            line(cr, &[(l.start, y), (l.graph, y)], 2., pal.ink);
            cr.set_dash(&[], 0.);
            let text = Text::new(12., pal.ink).bold().align(1.).halo(pal.card);
            text.draw(cr, l.graph - 6., y - 7., tr!("Click lets go here"));
        }
        self.marks(cr, &l, &x_at);
        self.layers(cr, &l, y_tip, (y_click, y_force));
        self.rule(cr, &l, y_click, pal.click, "click", !feel.switch);
        if let Some(y) = y_force {
            self.rule(cr, &l, y, pal.force, "force", true);
        }
        if press.pressure > 0. {
            cr.set_dash(&[2., 4.], 0.);
            let ink = pal.ink.alpha(0.6);
            line(cr, &[(l.graph, y_tip), (l.cx - 16., y_tip)], 1.2, ink);
            cr.set_dash(&[], 0.);
            dot(cr, l.graph, y_tip, 4.5, pal.ink);
        }
    }

    /// Size of the pad's body in millimeters. A laptop's pad sits in its case.
    fn body(&self) -> (f64, f64) {
        let (w, h) = self.pad.size_mm;
        if self.pad.model.is_magic() {
            (w, h)
        } else {
            (w * 1.32, h * 1.42)
        }
    }

    /// Pixels per millimeter, so that the body fills the space.
    fn scale(&self, l: &Layout) -> f64 {
        let (w, h) = self.body();
        l.half / (w / 2. * COS + h / 2. * SIN)
    }

    /// From the center of the pad to its left corner.
    fn pad_half(&self, l: &Layout) -> f64 {
        let (w, h) = self.pad.size_mm;
        self.scale(l) * (w / 2. * COS + h / 2. * SIN)
    }

    /// Fades what a highlighted setting is not about.
    fn dim(&self, part: &str) -> f64 {
        let known = ["click", "force", "release"].contains(&self.highlight);
        if known && self.highlight != part {
            0.3
        } else {
            1.
        }
    }

    /// Joins a depth in the graph to its sheet, with an optional handle.
    fn rule(&self, cr: &Context, l: &Layout, y: f64, c: Color, part: &str, handle: bool) {
        let width = if self.highlight == part { 3. } else { 1.6 };
        let c = c.alpha(self.dim(part));
        line(cr, &[(0., y), (l.cx - self.pad_half(l) + 4., y)], width, c);
        if !handle {
            return;
        }
        let r = Rect {
            x: l.graph + 1.,
            y: y - 11.,
            w: 22.,
            h: 22.,
        };
        round_rect(cr, r, 7.);
        self.pal.card.set(cr);
        cr.set_line_width(4.);
        let _ = cr.stroke_preserve();
        c.set(cr);
        let _ = cr.fill();
        let x = l.graph + 8.;
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        for s in [-1., 1.] {
            let v = [
                (x, y + 2.5 * s),
                (x + 4., y + 6.5 * s),
                (x + 8., y + 2.5 * s),
            ];
            line(cr, &v, 1.8, self.pal.card);
        }
        cr.set_line_cap(gtk::cairo::LineCap::Butt);
    }

    fn line(&self, cr: &Context, l: &Layout, x_at: &dyn Fn(f64) -> f64, y: (f64, Option<f64>)) {
        let (pal, feel) = (&self.pal, self.feel);
        let trace = &self.press.trace;
        let first = trace.partition_point(|s| x_at(s.0) < l.start - 2.);
        let points: Vec<_> = smooth(&trace[first..])
            .into_iter()
            .map(|s| (x_at(s.0), TOP + depth(s.1, feel.max)))
            .collect();
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        within(cr, None, || {
            cr.rectangle(l.start, 0., l.graph - l.start + 2., HEIGHT);
            cr.clip();
            within(cr, None, || {
                cr.new_path();
                cr.move_to(first.0, TOP);
                points.iter().for_each(|p| cr.line_to(p.0, p.1));
                cr.line_to(last.0, TOP);
                cr.close_path();
                cr.clip();
                let fill = |a: f64, c: Color| {
                    c.set(cr);
                    cr.rectangle(0., a, l.graph + 2., HEIGHT);
                    let _ = cr.fill();
                };
                fill(TOP, pal.soft.alpha(0.24));
                within(cr, None, || {
                    self.only_while(cr, x_at, |l, kept| !l.ended && (l.click || !kept));
                    fill(y.0, pal.click.alpha(0.75));
                });
                // Straight to a force click: it is one from the top.
                within(cr, None, || {
                    self.only_while(cr, x_at, |l, kept| l.force && !l.click && kept);
                    fill(y.0, pal.force);
                });
                if let Some(y) = y.1 {
                    fill(y, pal.force);
                }
            });
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            line(cr, &points, 2.2, pal.ink);
        });
    }

    /// Limits what follows to the parts of the line where `is` holds for the
    /// level, and for whether the driver kept the click back.
    fn only_while(
        &self,
        cr: &Context,
        x_at: &dyn Fn(f64) -> f64,
        is: impl Fn(&Level, bool) -> bool,
    ) {
        let mut level = self.press.before;
        let mut from = is(&level, false).then_some(0.);
        let until = |from: f64, to: f64| cr.rectangle(from, 0., to - from, HEIGHT);
        cr.new_path();
        for sample in &self.press.trace {
            level.step(*sample, self.feel);
            let x = x_at(sample.0);
            match (from, is(&level, sample.2)) {
                (Some(start), false) => {
                    until(start, x);
                    from = None;
                }
                (None, true) => from = Some(x),
                _ => {}
            }
        }
        if let Some(start) = from {
            until(start, x_at(self.press.time) + 2.);
        }
        cr.clip();
    }

    /// Marks each moment something happens, and how the buzz feels.
    fn marks(&self, cr: &Context, l: &Layout, x_at: &dyn Fn(f64) -> f64) {
        let (pal, feel) = (&self.pal, self.feel);
        let mut level = self.press.before;
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        for sample in &self.press.trace {
            let clicked = level.click;
            for (event, buzz) in level.step(*sample, feel) {
                let (x, y) = (x_at(sample.0), TOP + depth(sample.1, feel.max));
                if x < l.start {
                    continue;
                }
                let deep = match event {
                    Event::Force | Event::Ease => true,
                    Event::Release => !clicked,
                    Event::Click => false,
                };
                let c = if deep { pal.force } else { pal.click };
                let part = match event {
                    Event::Click => "click-buzz",
                    Event::Force => "force-buzz",
                    _ => "release-buzz",
                };
                let hot = self.highlight == part;
                let c = c.alpha(if self.highlight.ends_with("-buzz") && !hot {
                    0.25
                } else {
                    1.
                });
                dot(cr, x, y, 6., pal.card);
                dot(cr, x, y, 4.5, c);
                if buzz.is_none() {
                    dot(cr, x, y, 3., pal.card);
                }
                if let Some(b) = buzz {
                    let a = b.strength.sqrt();
                    for i in 0..1 + (a > 0.12) as i32 + (a > 0.2) as i32 {
                        let r = 9. + i as f64 * 5. + a * 4.;
                        for s in [-1., 1.] {
                            let (near, far, h) = (x + s * r * 0.76, x + s * r * 1.12, r * 0.62);
                            c.set(cr);
                            cr.set_line_width(if hot { 3. } else { 2. });
                            cr.move_to(near, y - h);
                            if b.soft {
                                cr.curve_to(far, y - h * 0.4, far, y + h * 0.4, near, y + h);
                            } else {
                                cr.line_to(far, y);
                                cr.line_to(near, y + h);
                            }
                            let _ = cr.stroke();
                        }
                    }
                }
                let (label, side) = match event {
                    Event::Click => (tr!("Click"), 1.),
                    Event::Force => (tr!("Force click"), 1.),
                    Event::Ease => (tr!("Eases off"), 0.),
                    Event::Release => (tr!("Lets go"), 0.),
                };
                if l.wide && (event != Event::Ease || buzz.is_some()) {
                    let text = Text::new(12., pal.ink).bold().align(side).halo(pal.card);
                    text.draw(cr, x + if side > 0. { -8. } else { 8. }, y - 13., label);
                }
            }
        }
        cr.set_line_cap(gtk::cairo::LineCap::Butt);
    }

    fn layers(&self, cr: &Context, l: &Layout, y_tip: f64, y: (f64, Option<f64>)) {
        let (pal, feel, press) = (&self.pal, self.feel, self.press);
        let magic = self.pad.model.is_magic();
        let (w, h) = self.pad.size_mm;
        let (base, s) = (self.body(), self.scale(l));
        let radius = if magic { 8. } else { 3. };
        let shake = self.buzz.filter(|b| b.age < SHAKE_MS && !self.still);
        let dx = shake.map_or(0., |b| {
            b.strength.sqrt() * 9. * (-b.age / 90.).exp() * (b.age * 0.32).sin()
        });
        // Maps millimeters on a sheet at height `y` to the screen. `slope`
        // lowers the back edge, for the wedge shape.
        let sheet = |y: f64, x: f64, slope: f64| {
            Matrix::new(
                s * COS,
                s * TILT * SIN,
                -s * SIN,
                s * TILT * COS - slope,
                l.cx + x,
                y,
            )
        };
        let plate = |(w, h): (f64, f64)| Rect {
            x: -w / 2.,
            y: -h / 2.,
            w,
            h,
        };
        let slab = |y: f64, thick: f64, size, r: f64, top: (Color, Color), side: Color, x: f64| {
            let mut i = thick;
            while i > 0. {
                within(cr, Some(sheet(y + i, x, 0.)), || {
                    round_rect(cr, plate(size), r);
                    side.set(cr);
                    let _ = cr.fill();
                });
                i -= 1.2;
            }
            within(cr, Some(sheet(y, x, 0.)), || {
                round_rect(cr, plate(size), r);
                fill_down(cr, -size.1 / 2., size.1 / 2., top.0, top.1);
                round_rect(cr, plate(size), r);
                Color(1., 1., 1., if pal.dark { 0.35 } else { 0.6 }).set(cr);
                cr.set_line_width(0.7);
                let _ = cr.stroke();
            });
        };
        let hole = |y: f64, x: f64, hit: bool, c: Color| {
            within(cr, Some(sheet(y, x, 0.)), || {
                cr.new_path();
                cr.arc(0., 0., 9. / s.max(1.) * 1.3, 0., 2. * PI);
                if hit {
                    c.alpha(0.6).set(cr);
                    let _ = cr.fill_preserve();
                } else {
                    cr.set_dash(&[3., 2.5], 0.);
                }
                c.set(cr);
                cr.set_line_width(1.1);
                let _ = cr.stroke();
                if let Some(b) = shake {
                    let here = TOP + depth(b.depth * feel.max, feel.max);
                    if (here - y).abs() < 14. {
                        cr.set_dash(&[], 0.);
                        cr.arc(0., 0., 10. + b.age * 0.16, 0., 2. * PI);
                        Color(1., 1., 1., 0.9).set(cr);
                        cr.set_line_width(3. * (1. - b.age / SHAKE_MS));
                        let _ = cr.stroke();
                    }
                }
            });
        };
        // The finger, down to `end`.
        let stem = |end: f64| {
            within(cr, None, || {
                cr.rectangle(l.cx - 16., 0., 32., end.max(0.));
                cr.clip();
                // Readable on white and on black glass.
                let c = hex(if pal.dark { 0xc9c7ce } else { 0x75727c });
                let g = LinearGradient::new(0., 2., 0., y_tip - 8.);
                g.add_color_stop_rgba(0., c.0, c.1, c.2, 0.);
                g.add_color_stop_rgba(0.5, c.0, c.1, c.2, 0.85);
                g.add_color_stop_rgba(1., c.0, c.1, c.2, 1.);
                let _ = cr.set_source(&g);
                cr.rectangle(l.cx - 2.5, 2., 5., y_tip - 12.);
                let _ = cr.fill();
                let g = gtk::cairo::RadialGradient::new(
                    l.cx - 4.,
                    y_tip - 11.,
                    1.,
                    l.cx,
                    y_tip - 6.,
                    13.,
                );
                let (a, b) = if pal.dark {
                    (hex(0xffffff), hex(0xa9a7b0))
                } else {
                    (hex(0x8b8890), hex(0x242228))
                };
                g.add_color_stop_rgb(0., a.0, a.1, a.2);
                g.add_color_stop_rgb(1., b.0, b.1, b.2);
                let _ = cr.set_source(&g);
                cr.arc(l.cx, y_tip - 6., 12., 0., 2. * PI);
                let _ = cr.fill();
            });
        };

        // The body: a wedge for a Magic Trackpad, the case for a laptop.
        let floor = TOP + DEPTH + 4.;
        let metal = if magic {
            look(self.finish).metal
        } else {
            LAPTOP_CASE
        };
        if magic {
            let up = s * 0.866;
            let (mid, tilt) = (7.9 * up, 6. / h * up);
            for i in (1..=12).rev() {
                let f = i as f64 / 12.;
                within(cr, Some(sheet(floor + mid * f, 0., tilt * f)), || {
                    round_rect(cr, plate(base), radius);
                    metal.1.set(cr);
                    let _ = cr.fill();
                });
            }
            slab(floor, 0., base, radius, metal, metal.1, 0.);
        } else {
            slab(floor, 9., base, 6., metal, hex(0x606268), 0.);
            within(cr, Some(sheet(floor, 0., 0.)), || {
                round_rect(cr, plate((w, h)), radius);
                hex(0x606268).set(cr);
                let _ = cr.fill();
            });
        }

        let top = if magic {
            look(self.finish).glass
        } else {
            LAPTOP_PAD
        };
        let clear = if magic && self.finish != Finish::White {
            0.86
        } else {
            0.8
        };
        let top = (top.0.alpha(clear), top.1.alpha(clear));
        let edge = if magic { metal.1 } else { hex(0x77797f) };
        let light_mark = magic && self.finish != Finish::White;
        let mark = if light_mark {
            hex(0xffffff)
        } else {
            hex(0x333333)
        };

        // Deepest first. Once the finger is through, it shows above each sheet.
        let mut sheets = vec![];
        if let Some(y) = y.1 {
            sheets.push(("force", y));
        }
        sheets.push(("click", y.0));
        sheets.push(("top", TOP));
        let mut through = false;
        for (part, at) in sheets {
            if !through && at < y_tip - 0.01 {
                stem(HEIGHT);
                through = true;
            }
            faded(
                cr,
                if part == "top" { 1. } else { self.dim(part) },
                || match part {
                    "top" => {
                        slab(at, 4., (w, h), radius, top, edge, dx);
                        hole(at, dx, press.pressure > 0., mark);
                    }
                    "click" => {
                        let c = hex(if pal.dark { 0xd9705a } else { 0xe07a62 });
                        slab(at, 4., (w, h), radius, (c, c), hex(0xa9462f), 0.);
                        hole(at, 0., press.level.click, hex(0x4b160a));
                    }
                    _ => {
                        let c = hex(if pal.dark { 0x8e3b57 } else { 0x93405b });
                        slab(at, 4., (w, h), radius, (c, c), hex(0x5d1e33), 0.);
                        hole(at, 0., press.level.force, hex(0xffd7e2));
                    }
                },
            );
            if through {
                stem(at);
            }
        }
        if !through {
            stem(HEIGHT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_press_is_no_stairs_and_stays_true() {
        let trace = |pressures: &[f64]| -> Vec<Sample> {
            let at = |(i, p): (usize, &f64)| (i as f64 * 9., *p, false);
            pressures.iter().enumerate().map(at).collect()
        };
        let slow = trace(&[
            12., 12., 12., 13., 13., 13., 14., 14., 14., 14., 14., 13., 13., 12.,
        ]);
        let line = smooth(&slow);
        assert!(line
            .windows(2)
            .all(|p| p[0].0 < p[1].0 && p[0].1 != p[1].1 || p[0].0 == 0.));
        for (at, pressure, _) in &slow {
            let i = line.partition_point(|p| p.0 < *at).max(1);
            let (a, b) = (line[i - 1], line[i]);
            let drawn = a.1 + (b.1 - a.1) * (at - a.0) / (b.0 - a.0);
            assert!((drawn - pressure).abs() <= 0.5, "{at}: {drawn}");
        }
        // Quick presses, peaks and rests stay as they are.
        let quick = trace(&[12., 20., 45., 90., 60., 25., 5., 5., 5.]);
        assert_eq!(smooth(&quick), [&quick[..7], &quick[8..]].concat());
        // A long rest gives way only near its ends.
        let rest = trace(&[&[12.; 2][..], &[13.; 40], &[14.; 2]].concat());
        assert!(smooth(&rest).contains(&(18. + 60., 13., false)));
        // What repeats while the buzz shakes the trackpad.
        let buzz = trace(&[20., 31., 31., 31., 49.]);
        assert_eq!(smooth(&buzz), [buzz[0], buzz[1], buzz[4]]);
        assert!(smooth(&[]).is_empty());
    }
}
