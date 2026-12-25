//! Trackpads as they look on the desk, from above.

use super::*;
use crate::trackpad::{Finish, Trackpad};

/// Glass top and bottom, metal light and dark, and the finger on it.
pub struct Look {
    pub glass: (Color, Color),
    pub metal: (Color, Color),
    pub finger: Color,
}

pub fn look(finish: Finish) -> Look {
    let silver = (hex(0xe3e4e7), hex(0xa9abb0));
    match finish {
        Finish::White => Look {
            glass: (hex(0xfdfdfe), hex(0xedeef1)),
            metal: silver,
            finger: hex(0x434048),
        },
        Finish::Black => Look {
            glass: (hex(0x303033), hex(0x17171a)),
            metal: silver,
            finger: hex(0xe9e8ee),
        },
        Finish::SpaceGray => Look {
            glass: (hex(0x5d5e63), hex(0x45464a)),
            metal: (hex(0x8a8b90), hex(0x55565b)),
            finger: hex(0xf3f2f6),
        },
    }
}

/// A laptop's touchpad, a little lighter than the case around it.
pub const LAPTOP_PAD: (Color, Color) = (hex(0xb4b6bb), hex(0xa6a8ae));
pub const LAPTOP_CASE: (Color, Color) = (hex(0x9c9ea4), hex(0x86888e));

/// The part fingers touch, and its size in millimeters.
#[derive(Clone, Copy)]
pub struct Glass {
    pub r: Rect,
    pub mm: f64,
    laptop: bool,
}

/// Paints `pad` as large as fits in `r`.
pub fn flat(cr: &Context, pad: &Trackpad, finish: Finish, r: Rect) -> Glass {
    if pad.model.is_magic() {
        magic(cr, pad, finish, r)
    } else {
        laptop(cr, pad, r)
    }
}

fn magic(cr: &Context, pad: &Trackpad, finish: Finish, r: Rect) -> Glass {
    let look = look(finish);
    let (w, h) = pad.size_mm;
    // Room below for the front edge and the shadow.
    let mm = (r.w / (w + 4.)).min(r.h / (h + 7.));
    let body = Rect {
        x: r.x + (r.w - w * mm) / 2.,
        y: r.y + (r.h - (h + 5.) * mm) / 2.,
        w: w * mm,
        h: h * mm,
    };
    let radius = 8. * mm;
    for i in 0..6 {
        let grow = i as f64 * 0.7 * mm;
        let shadow = Rect {
            x: body.x + 2. * mm - grow,
            y: body.y + 6. * mm - grow,
            w: body.w - 4. * mm + 2. * grow,
            h: body.h - 3. * mm + 2. * grow,
        };
        round_rect(cr, shadow, radius + grow);
        Color(0., 0., 0., 0.05).set(cr);
        let _ = cr.fill();
    }
    // Aluminium body: its front edge shows below the glass.
    round_rect(
        cr,
        Rect {
            h: body.h + 1.8 * mm,
            ..body
        },
        radius,
    );
    fill_down(
        cr,
        body.y + body.h * 0.9,
        body.y + body.h + 1.8 * mm,
        look.metal.0,
        look.metal.1,
    );
    let rim = (0.8 * mm).max(0.7);
    let glass = Rect {
        x: body.x + rim,
        y: body.y + rim,
        w: body.w - 2. * rim,
        h: body.h - 1.6 * rim,
    };
    round_rect(cr, glass, radius - rim);
    fill_down(cr, glass.y, glass.y + glass.h, look.glass.0, look.glass.1);
    within(cr, None, || {
        round_rect(cr, glass, radius - rim);
        cr.clip();
        // Light falling across the glass.
        let g = LinearGradient::new(glass.x, glass.y, glass.x + glass.w * 0.8, glass.y + glass.h);
        let shine = if finish == Finish::White { 0.9 } else { 0.10 };
        g.add_color_stop_rgba(0., 1., 1., 1., shine);
        g.add_color_stop_rgba(0.46, 1., 1., 1., shine * 0.25);
        g.add_color_stop_rgba(0.47, 1., 1., 1., 0.);
        let _ = cr.set_source(&g);
        let _ = cr.paint();
    });
    round_rect(cr, glass, radius - rim);
    Color(
        0.,
        0.,
        0.,
        if finish == Finish::White { 0.10 } else { 0.35 },
    )
    .set(cr);
    cr.set_line_width((0.35 * mm).max(0.6));
    let _ = cr.stroke();
    Glass {
        r: glass,
        mm,
        laptop: false,
    }
}

fn laptop(cr: &Context, pad: &Trackpad, r: Rect) -> Glass {
    let (w, h) = pad.size_mm;
    // Case around the pad, with the last keyboard rows above it.
    let (case_w, case_h) = (w * 1.5, h * 1.55);
    let mm = (r.w / case_w).min(r.h / case_h);
    let case = Rect {
        x: r.x + (r.w - case_w * mm) / 2.,
        y: r.y + (r.h - case_h * mm) / 2.,
        w: case_w * mm,
        h: case_h * mm,
    };
    round_rect(cr, case, 5. * mm);
    fill_down(cr, case.y, case.y + case.h, LAPTOP_CASE.0, LAPTOP_CASE.1);
    let key = |x: f64, y: f64, w: f64, h: f64| {
        let r = Rect {
            x: case.x + x * case.w,
            y: case.y + y * case.h,
            w: w * case.w,
            h: h * case.h,
        };
        round_rect(cr, r, 1.4 * mm);
        hex(0x2b2c30).set(cr);
        let _ = cr.fill();
    };
    for i in 0..12 {
        key(0.03 + i as f64 * 0.079, 0.035, 0.069, 0.085);
    }
    for (x, w) in [
        (0.03, 0.09),
        (0.13, 0.08),
        (0.22, 0.08),
        (0.31, 0.36),
        (0.68, 0.08),
        (0.77, 0.08),
        (0.86, 0.108),
    ] {
        key(x, 0.14, w, 0.085);
    }
    let glass = Rect {
        x: case.x + (case.w - w * mm) / 2.,
        y: case.y + case.h * 0.285,
        w: w * mm,
        h: h * mm,
    };
    round_rect(cr, glass, 2.5 * mm);
    fill_down(cr, glass.y, glass.y + glass.h, LAPTOP_PAD.0, LAPTOP_PAD.1);
    round_rect(cr, glass, 2.5 * mm);
    Color(0., 0., 0., 0.35).set(cr);
    cr.set_line_width((0.5 * mm).max(0.7));
    let _ = cr.stroke();
    Glass {
        r: glass,
        mm,
        laptop: true,
    }
}

pub fn finger_color(glass: &Glass, finish: Finish) -> Color {
    if glass.laptop {
        hex(0x2b2a2f)
    } else {
        look(finish).finger
    }
}

/// A finger `at` millimeters from the center. `press` is 0 to 1.
pub fn finger(
    cr: &Context,
    glass: Glass,
    finish: Finish,
    at: (f64, f64),
    press: f64,
    color: Option<Color>,
) {
    let (x, y) = (
        glass.r.x + glass.r.w / 2. + at.0 * glass.mm,
        glass.r.y + glass.r.h / 2. + at.1 * glass.mm,
    );
    let c = color.unwrap_or_else(|| finger_color(&glass, finish));
    let r = 6.5 * glass.mm;
    dot(cr, x, y, r + press * 9. * glass.mm, c.alpha(0.22));
    dot(cr, x, y, r, c.alpha(0.92));
}

/// Where a hand puts its fingers, in millimeters from the center.
pub fn hand(fingers: u8) -> &'static [(f64, f64)] {
    match fingers {
        1 => &[(-6., 0.)],
        2 => &[(-18., 2.), (8., -5.)],
        3 => &[(-26., 4.), (-2., -8.), (22., -2.)],
        4 => &[(-38., 6.), (-14., -10.), (12., -13.), (37., -2.)],
        _ => &[
            (-50., 28.),
            (-34., -4.),
            (-10., -18.),
            (16., -20.),
            (42., -6.),
        ],
    }
}

/// Shrinks a hand made for a Magic Trackpad to fit a smaller pad.
pub fn hand_scale(pad: &Trackpad) -> f64 {
    (pad.size_mm.0 / 160.).min(pad.size_mm.1 / 115.).min(1.)
}
