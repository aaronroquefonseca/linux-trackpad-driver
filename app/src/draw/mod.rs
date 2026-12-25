//! Everything the app paints itself.

pub mod motion;
pub mod pad;
pub mod stage;

use gtk::cairo::{Context, LinearGradient, Matrix};
use gtk::pango;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub f64, pub f64, pub f64, pub f64);

pub const fn hex(v: u32) -> Color {
    Color(
        ((v >> 16) & 255) as f64 / 255.,
        ((v >> 8) & 255) as f64 / 255.,
        (v & 255) as f64 / 255.,
        1.,
    )
}

impl Color {
    pub fn alpha(self, a: f64) -> Color {
        Color(self.0, self.1, self.2, self.3 * a)
    }
    pub fn set(self, cr: &Context) {
        cr.set_source_rgba(self.0, self.1, self.2, self.3);
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: Color,
    pub soft: Color,
    pub card: Color,
    pub click: Color,
    pub force: Color,
    pub dark: bool,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Palette {
                ink: hex(0xf2f1f3),
                soft: hex(0xb0adb5),
                card: hex(0x36363a),
                click: hex(0xee8269),
                force: hex(0xd7708f),
                dark,
            }
        } else {
            Palette {
                ink: hex(0x242326),
                soft: hex(0x66636a),
                card: hex(0xffffff),
                click: hex(0xd9634a),
                force: hex(0x8a2f4c),
                dark,
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn round_rect(cr: &Context, r: Rect, radius: f64) {
    use std::f64::consts::FRAC_PI_2 as Q;
    let radius = radius.min(r.w / 2.).min(r.h / 2.);
    let (x0, y0, x1, y1) = (
        r.x + radius,
        r.y + radius,
        r.x + r.w - radius,
        r.y + r.h - radius,
    );
    cr.new_sub_path();
    cr.arc(x1, y0, radius, -Q, 0.);
    cr.arc(x1, y1, radius, 0., Q);
    cr.arc(x0, y1, radius, Q, 2. * Q);
    cr.arc(x0, y0, radius, 2. * Q, 3. * Q);
    cr.close_path();
}

pub fn dot(cr: &Context, x: f64, y: f64, r: f64, c: Color) {
    c.set(cr);
    cr.new_path();
    cr.arc(x, y, r, 0., std::f64::consts::TAU);
    let _ = cr.fill();
}

pub fn line(cr: &Context, points: &[(f64, f64)], width: f64, c: Color) {
    c.set(cr);
    cr.set_line_width(width);
    cr.new_path();
    for (x, y) in points {
        cr.line_to(*x, *y);
    }
    let _ = cr.stroke();
}

/// Fills the current path from `a` at the top to `b` at the bottom.
pub fn fill_down(cr: &Context, y0: f64, y1: f64, a: Color, b: Color) {
    let g = LinearGradient::new(0., y0, 0., y1);
    g.add_color_stop_rgba(0., a.0, a.1, a.2, a.3);
    g.add_color_stop_rgba(1., b.0, b.1, b.2, b.3);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
}

pub struct Text {
    pub size: f64,
    pub bold: bool,
    pub color: Color,
    /// 0 = starts at x, 0.5 = centered on x, 1 = ends at x.
    pub align: f64,
    /// Painted around the letters, to read them on top of lines.
    pub halo: Option<Color>,
}

impl Text {
    pub fn new(size: f64, color: Color) -> Self {
        Text {
            size,
            bold: false,
            color,
            align: 0.,
            halo: None,
        }
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    pub fn align(mut self, align: f64) -> Self {
        self.align = align;
        self
    }
    pub fn halo(mut self, c: Color) -> Self {
        self.halo = Some(c);
        self
    }

    /// `y` is the baseline.
    pub fn draw(&self, cr: &Context, x: f64, y: f64, text: &str) {
        let layout = pangocairo::functions::create_layout(cr);
        let mut font = pango::FontDescription::from_string("Adwaita Sans,Cantarell,Sans");
        font.set_absolute_size(self.size * pango::SCALE as f64);
        if self.bold {
            font.set_weight(pango::Weight::Semibold);
        }
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        let width = layout.pixel_size().0 as f64;
        let top = y - layout.baseline() as f64 / pango::SCALE as f64;
        cr.new_path();
        cr.move_to(x - width * self.align, top);
        if let Some(halo) = self.halo {
            pangocairo::functions::layout_path(cr, &layout);
            halo.set(cr);
            cr.set_line_width(3.5);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            let _ = cr.stroke();
            cr.move_to(x - width * self.align, top);
        }
        self.color.set(cr);
        pangocairo::functions::show_layout(cr, &layout);
        cr.new_path();
    }
}

/// Runs `f` with `m` applied and undoes every change it made to `cr`.
pub fn within(cr: &Context, m: Option<Matrix>, f: impl FnOnce()) {
    if cr.save().is_err() {
        return;
    }
    if let Some(m) = m {
        cr.transform(m);
    }
    f();
    let _ = cr.restore();
}

/// Like `within`, drawn as one see-through group.
pub fn faded(cr: &Context, alpha: f64, f: impl FnOnce()) {
    if alpha >= 1. {
        return f();
    }
    cr.push_group();
    f();
    if cr.pop_group_to_source().is_ok() {
        let _ = cr.paint_with_alpha(alpha);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{demo, press, trackpad::Finish};
    use gtk::cairo::{Format, ImageSurface};

    /// Paints and returns how many different colours came out. Set
    /// LTD_APP_SHOTS to a folder to look at the pictures.
    fn paint(name: &str, w: i32, h: i32, pal: Palette, f: impl FnOnce(&Context)) -> usize {
        let mut surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            pal.card.set(&cr);
            cr.paint().unwrap();
            f(&cr);
            cr.status().unwrap();
        }
        if let Ok(dir) = std::env::var("LTD_APP_SHOTS") {
            let mut file = std::fs::File::create(format!("{dir}/{name}.png")).unwrap();
            surface.write_to_png(&mut file).unwrap();
        }
        let data = surface.data().unwrap();
        let colors: std::collections::HashSet<_> = data.chunks(4).map(<[u8]>::to_vec).collect();
        colors.len()
    }

    #[test]
    fn every_trackpad_paints_in_light_and_dark() {
        let s = demo::settings();
        for pad in demo::trackpads() {
            let finishes = pad.model.finishes();
            let finishes = if finishes.is_empty() {
                &[Finish::White]
            } else {
                finishes
            };
            for (dark, finish) in [false, true]
                .iter()
                .flat_map(|d| finishes.iter().map(|f| (*d, *f)))
            {
                let pal = Palette::new(dark);
                let name = format!("{}-{finish:?}-{}", pad.id, ["light", "dark"][dark as usize]);
                let colors = paint(&format!("flat-{name}"), 320, 240, pal, |cr| {
                    let r = Rect {
                        x: 10.,
                        y: 10.,
                        w: 300.,
                        h: 215.,
                    };
                    let glass = pad::flat(cr, &pad, finish, r);
                    pad::finger(cr, glass, finish, (0., 0.), 0.4, None);
                });
                assert!(colors > 50, "{name}");
                let feel = press::Feel::of(&pad, &s);
                let mut press = press::Press::default();
                press.show_example(&feel);
                if finish == Finish::Black {
                    press.hold(&feel);
                    (0..60).for_each(|_| drop(press.advance(16., &feel)));
                }
                let view = stage::Stage {
                    pal,
                    pad: &pad,
                    finish,
                    feel: &feel,
                    press: &press,
                    highlight: "",
                    names: ["Left click".into(), "Move window".into()],
                    buzz: Some(stage::Shake {
                        age: 60.,
                        strength: 0.4,
                        depth: 0.4,
                    }),
                    still: false,
                };
                for w in [860, 420] {
                    let colors = paint(
                        &format!("stage-{w}-{name}"),
                        w,
                        stage::HEIGHT as i32,
                        pal,
                        |cr| view.draw(cr, w as f64),
                    );
                    assert!(colors > 100, "{name}");
                }
            }
        }
    }
}
