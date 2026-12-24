//! The pointer preview: a finger on the pad, and the pointer it moves, with
//! the speed and smoothing the settings ask for.

use super::pad::{finger_color, flat};
use super::*;
use crate::trackpad::{Finish, Trackpad};
use std::collections::VecDeque;

/// Reports a second from the trackpad in the preview.
pub const REPORT_HZ: f64 = 90.;
const TRAIL_MS: f64 = 420.;

struct Report {
    t: f64,
    finger: (f64, f64),
    pointer: (f64, f64),
}

/// Positions are 0 to 1 across the pad, and across the screen.
#[derive(Default)]
pub struct Motion {
    reports: VecDeque<Report>,
    next: f64,
    /// Where the user points in the picture, and when.
    pub user: Option<((f64, f64), f64)>,
}

impl Motion {
    fn finger(&self, t: f64) -> (f64, f64) {
        match self.user {
            Some((at, when)) if t - when < 1500. => at,
            _ => {
                let a = t / 900.;
                (0.5 + a.sin() * 0.33, 0.5 + (a * 2.).sin() * 0.27)
            }
        }
    }

    pub fn advance(&mut self, t: f64, speed: f64) {
        if self.next < t - 200. {
            self.reports.clear();
            self.next = t;
        }
        while self.next <= t {
            let finger = self.finger(self.next);
            let pointer = match self.reports.back() {
                Some(last) => {
                    let step =
                        |p: f64, a: f64, b: f64| (p + (b - a) * speed * 0.55).clamp(0.01, 0.97);
                    (
                        step(last.pointer.0, last.finger.0, finger.0),
                        step(last.pointer.1, last.finger.1, finger.1),
                    )
                }
                None => (0.5, 0.5),
            };
            self.reports.push_back(Report {
                t: self.next,
                finger,
                pointer,
            });
            self.next += 1000. / REPORT_HZ;
        }
        while self
            .reports
            .front()
            .is_some_and(|r| r.t < t - TRAIL_MS - 100.)
        {
            self.reports.pop_front();
        }
    }

    fn pointer_at(&self, t: f64) -> Option<(f64, f64)> {
        let i = self.reports.iter().position(|r| r.t >= t);
        let b = i.map_or(self.reports.back(), |i| self.reports.get(i))?;
        let a = i
            .and_then(|i| self.reports.get(i.checked_sub(1)?))
            .unwrap_or(b);
        let f = if b.t > a.t {
            ((t - a.t) / (b.t - a.t)).clamp(0., 1.)
        } else {
            1.
        };
        let mix = |a: f64, b: f64| a + (b - a) * f;
        Some((mix(a.pointer.0, b.pointer.0), mix(a.pointer.1, b.pointer.1)))
    }
}

pub struct View<'a> {
    pub pal: Palette,
    pub pad: &'a Trackpad,
    pub finish: Finish,
    /// Positions a second sent to the desktop; 0 = each report as it comes.
    pub output_hz: f64,
}

/// Paints the preview and returns the pad's glass, to follow the mouse on it.
pub fn draw(cr: &Context, m: &Motion, v: &View, t: f64, w: f64, h: f64) -> Rect {
    let pal = &v.pal;
    let pad = Rect {
        x: 6.,
        y: 8.,
        w: w * 0.36,
        h: h - 44.,
    };
    let glass = flat(cr, v.pad, v.finish, pad);
    let on_pad = |p: (f64, f64)| (glass.r.x + p.0 * glass.r.w, glass.r.y + p.1 * glass.r.h);
    for r in m.reports.iter().filter(|r| r.t > t - TRAIL_MS) {
        let (x, y) = on_pad(r.finger);
        dot(cr, x, y, 2.6, pal.click.alpha(1. - (t - r.t) / TRAIL_MS));
    }
    let (x, y) = on_pad(m.finger(t));
    dot(cr, x, y, 9., finger_color(&glass, v.finish).alpha(0.9));

    let sx = w * 0.44;
    let sw = (w - sx - 10.).min((h - 60.) * 1.72);
    let sx = sx + (w - sx - 10. - sw) / 2.;
    let sh = sw / 1.72;
    let sy = 8. + (h - 60. - sh) / 2.;
    let mid = (pad.x + pad.w + sx) / 2.;
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let arrow = [
        (mid - 4., h / 2. - 26.),
        (mid + 4., h / 2. - 18.),
        (mid - 4., h / 2. - 10.),
    ];
    line(cr, &arrow, 2.5, pal.soft);
    cr.set_line_cap(gtk::cairo::LineCap::Butt);
    hex(if pal.dark { 0x5c5c63 } else { 0xc9c5c2 }).set(cr);
    cr.move_to(sx + sw / 2. - 20., sy + sh + 4.);
    cr.line_to(sx + sw / 2. + 20., sy + sh + 4.);
    cr.line_to(sx + sw / 2. + 26., sy + sh + 16.);
    cr.line_to(sx + sw / 2. - 26., sy + sh + 16.);
    let _ = cr.fill();
    round_rect(
        cr,
        Rect {
            x: sx - 4.,
            y: sy - 4.,
            w: sw + 8.,
            h: sh + 8.,
        },
        8.,
    );
    hex(0x1f1e22).set(cr);
    let _ = cr.fill();
    round_rect(
        cr,
        Rect {
            x: sx,
            y: sy,
            w: sw,
            h: sh,
        },
        4.,
    );
    fill_down(cr, sy, sy + sh, hex(0x5b6d92), hex(0x46557a));

    // Smoothing shows the pointer one report late, to know where it goes.
    let late = if v.output_hz > 0. {
        1000. / REPORT_HZ
    } else {
        0.
    };
    let on_screen = |p: (f64, f64)| (sx + p.0 * sw, sy + p.1 * sh);
    let trail = |at: f64, p: (f64, f64), r: f64| {
        let (x, y) = on_screen(p);
        dot(
            cr,
            x,
            y,
            r,
            Color(1., 1., 1., 0.9 * (1. - (t - at) / TRAIL_MS).max(0.)),
        );
    };
    let pointer = if v.output_hz > 0. {
        let step = 1000. / v.output_hz;
        let first = m
            .reports
            .front()
            .map_or(t, |r| r.t)
            .max(t - late - TRAIL_MS);
        let mut at = (first / step).ceil() * step;
        while at <= t - late {
            if let Some(p) = m.pointer_at(at) {
                trail(at + late, p, 1.8);
            }
            at += step;
        }
        m.pointer_at(t - late)
    } else {
        for r in m.reports.iter().filter(|r| r.t > t - TRAIL_MS) {
            trail(r.t, r.pointer, 2.8);
        }
        m.reports.back().map(|r| r.pointer)
    };
    let (x, y) = on_screen(pointer.unwrap_or((0.5, 0.5)));
    cr.new_path();
    let shape = [
        (0., 0.),
        (0., 17.),
        (4.5, 13.),
        (7.6, 20.),
        (11., 18.5),
        (7.8, 11.8),
        (13.5, 11.8),
    ];
    shape.iter().for_each(|p| cr.line_to(x + p.0, y + p.1));
    cr.close_path();
    hex(0xffffff).set(cr);
    let _ = cr.fill_preserve();
    hex(0x222222).set(cr);
    cr.set_line_width(1.2);
    let _ = cr.stroke();

    let caption = |x: f64, s: &str| Text::new(12., pal.soft).align(0.5).draw(cr, x, h - 6., s);
    caption(pad.x + pad.w / 2., "Your finger");
    caption(sx + sw / 2., "Your screen");
    glass.r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_scales_the_pointer_and_smoothing_fills_the_gaps() {
        let run = |speed| {
            let mut m = Motion::default();
            (0..60).for_each(|i| m.advance(1000. + i as f64 * 10., speed));
            m
        };
        let (slow, fast) = (run(0.5), run(1.));
        let moved = |m: &Motion| (m.reports[40].pointer.0 - m.reports[35].pointer.0).abs();
        assert!((moved(&fast) / moved(&slow) - 2.).abs() < 0.01);
        let (a, b) = (&fast.reports[10], &fast.reports[11]);
        let mid = fast.pointer_at((a.t + b.t) / 2.).unwrap().0;
        assert!((mid - (a.pointer.0 + b.pointer.0) / 2.).abs() < 1e-9);
    }
}
