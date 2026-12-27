//! Plain painting calls over GPUI, in coordinates of the drawn area.
use gpui::{
    App, Bounds, ContentMask, Corners, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, PathBuilder,
    Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, Window, fill, point, px, size,
};
use std::sync::Arc;

/// Left, top, width, height.
pub type Rect = [f32; 4];

#[derive(Clone, Copy, PartialEq)]
pub enum Al {
    L,
    C,
    R,
}
/// Size, weight, colour.
#[derive(Clone, Copy)]
pub struct St(pub f32, pub f32, pub Hsla);

pub struct Pen<'a> {
    pub w: &'a mut Window,
    pub cx: &'a mut App,
    pub o: Point<Pixels>,
}

fn font(weight: f32) -> Font {
    thread_local!(static SET: (FontFallbacks, FontFeatures) = (
        FontFallbacks::from_fonts(vec!["Segoe UI".into()]),
        // Digits of one width, so columns of numbers stand still.
        FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
    ));
    let (fallbacks, features) = SET.with(Clone::clone);
    Font {
        family: SharedString::new_static("Hanken Grotesk"),
        features,
        fallbacks: Some(fallbacks),
        weight: FontWeight(weight),
        style: FontStyle::Normal,
    }
}
pub fn inside(r: Rect, p: (f32, f32)) -> bool {
    p.0 >= r[0] && p.0 < r[0] + r[2] && p.1 >= r[1] && p.1 < r[1] + r[3]
}

impl Pen<'_> {
    fn b(&self, r: Rect) -> Bounds<Pixels> {
        Bounds { origin: self.at(r[0], r[1]), size: size(px(r[2].max(0.)), px(r[3].max(0.))) }
    }
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.o.x + px(x), self.o.y + px(y))
    }
    pub fn rect(&mut self, r: Rect, c: Hsla) {
        let q = fill(self.b(r), c);
        self.w.paint_quad(q);
    }
    pub fn round(&mut self, r: Rect, by: f32, c: Hsla) {
        let q = fill(self.b(r), c).corner_radii(px(by));
        self.w.paint_quad(q);
    }
    /// Rounded at the top only, or at the bottom only: the first and last row of a panel.
    pub fn cap(&mut self, r: Rect, by: f32, top: bool, c: Hsla) {
        let (a, b) = if top { (px(by), px(0.)) } else { (px(0.), px(by)) };
        let q = fill(self.b(r), c).corner_radii(Corners { top_left: a, top_right: a, bottom_right: b, bottom_left: b });
        self.w.paint_quad(q);
    }
    /// A small arrow pointing down.
    pub fn arrow(&mut self, x: f32, y: f32, c: Hsla) {
        self.line([(x - 3.5, y - 1.8), (x, y + 1.8), (x + 3.5, y - 1.8)].into_iter().map(Some), 1.5, c);
    }
    pub fn frame(&mut self, r: Rect, by: f32, width: f32, c: Hsla, line: Hsla) {
        let q = fill(self.b(r), c).corner_radii(px(by)).border_widths(px(width)).border_color(line);
        self.w.paint_quad(q);
    }
    pub fn dot(&mut self, x: f32, y: f32, by: f32, c: Hsla) {
        self.round([x - by, y - by, by * 2., by * 2.], by, c);
    }
    pub fn ring(&mut self, x: f32, y: f32, by: f32, width: f32, inner: Hsla, c: Hsla) {
        self.frame([x - by, y - by, by * 2., by * 2.], by, width, inner, c);
    }
    fn shape(&self, s: &str, st: St) -> ShapedLine {
        let run = TextRun {
            len: s.len(),
            font: font(st.1),
            color: st.2,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.w.text_system().shape_line(SharedString::new(s), px(st.0), &[run], None)
    }
    pub fn width(&self, s: &str, st: St) -> f32 {
        f32::from(self.shape(s, st).width())
    }
    /// `x` is the left, centre or right of the text, centred on the line from `y` with height `h`. Returns its width.
    pub fn text(&mut self, s: &str, x: f32, y: f32, h: f32, st: St, al: Al) -> f32 {
        if s.is_empty() {
            return 0.;
        }
        let line = self.shape(s, st);
        let w = f32::from(line.width());
        let left = match al {
            Al::L => x,
            Al::C => x - w / 2.,
            Al::R => x - w,
        };
        line.paint(self.at(left, y), px(h), TextAlign::Left, None, self.w, self.cx).ok();
        w
    }
    /// A line through the points; None lifts the pen.
    pub fn line(&mut self, pts: impl Iterator<Item = Option<(f32, f32)>>, width: f32, c: Hsla) {
        let mut b = PathBuilder::stroke(px(width));
        let (mut down, mut any) = (false, false);
        for p in pts {
            if let Some((x, y)) = p {
                if down {
                    b.line_to(self.at(x, y));
                    any = true;
                } else {
                    b.move_to(self.at(x, y));
                }
            }
            down = p.is_some();
        }
        if any && let Ok(path) = b.build() {
            self.w.paint_path(path, c);
        }
    }
    /// The area between the points and the height `base`.
    pub fn area(&mut self, pts: &[(f32, f32)], base: f32, c: Hsla) {
        let [first, .., last] = pts else { return };
        let mut b = PathBuilder::fill();
        b.move_to(self.at(first.0, base));
        for (x, y) in pts {
            b.line_to(self.at(*x, *y));
        }
        b.line_to(self.at(last.0, base));
        b.close();
        if let Ok(path) = b.build() {
            self.w.paint_path(path, c);
        }
    }
    pub fn dashes(&mut self, x0: f32, x1: f32, y: f32, c: Hsla) {
        let mut x = x0;
        while x < x1 {
            self.rect([x, y, 3f32.min(x1 - x), 1.], c);
            x += 6.;
        }
    }
    pub fn clip(&mut self, r: Rect, f: impl FnOnce(&mut Pen)) {
        let mask = ContentMask { bounds: self.b(r) };
        let o = self.o;
        let cx = &mut *self.cx;
        self.w.with_content_mask(Some(mask), |w| f(&mut Pen { w, cx, o }));
    }
}

/// 1,23,45,678 as written in India.
pub fn group(v: f64, places: usize) -> String {
    let s = format!("{:.places$}", v.abs());
    let (whole, rest) = s.split_once('.').map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
    let n = whole.len();
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        let left = n - i;
        if i > 0 && (left == 3 || left > 3 && left % 2 == 1) {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(r) = rest {
        out.push('.');
        out.push_str(r);
    }
    out
}
fn zero(v: f64, places: usize) -> bool {
    v.abs() < 0.5 / 10f64.powi(places as i32)
}
/// With a sign, except zero.
pub fn signed(v: f64, places: usize) -> String {
    let sign = if zero(v, places) {
        ""
    } else if v < 0. {
        "\u{2212}"
    } else {
        "+"
    };
    format!("{sign}{}", group(v, places))
}
pub fn rupees(v: f64) -> String {
    let sign = if zero(v, 0) {
        ""
    } else if v < 0. {
        "\u{2212}"
    } else {
        "+"
    };
    format!("{sign}\u{20b9}{}", group(v, 0))
}
/// Lots are whole numbers, except when a lot size has changed.
pub fn lots(v: f64) -> String {
    signed(v, if (v - v.round()).abs() < 0.005 { 0 } else { 2 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        for (v, s) in [(5., "5"), (999., "999"), (1000., "1,000"), (123456., "1,23,456"), (12345678., "1,23,45,678")] {
            assert_eq!(group(v, 0), s);
        }
        assert_eq!(group(26012.4, 2), "26,012.40");
        assert_eq!(rupees(-1250.4), "\u{2212}\u{20b9}1,250");
        assert_eq!((signed(0.001, 2), lots(-4.), lots(1.5)), ("0.00".into(), "\u{2212}4".into(), "+1.50".into()));
    }
}
