//! The colour sets. A grey canvas, and panels in a clearly different shade on it. Colour carries meaning only:
//! green bought or gained, red sold or lost, gold where Nifty stands and the main line of a chart. No blue.
use gpui::{Hsla, Rgba, rgb};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

pub struct Theme {
    /// Behind the panels.
    pub canvas: Hsla,
    pub pane: Hsla,
    /// The top row of a panel.
    pub head: Hsla,
    /// Behind a group of buttons.
    pub well: Hsla,
    /// Chosen or under the mouse.
    pub raise: Hsla,
    pub line: Hsla,
    pub hair: Hsla,
    pub text: Hsla,
    pub mid: Hsla,
    pub dim: Hsla,
    /// Text on a filled colour.
    pub on: Hsla,
    pub up: Hsla,
    pub down: Hsla,
    pub gold: Hsla,
    /// The side of the chain that is in the money.
    pub calls: Hsla,
    pub puts: Hsla,
    /// The heading over each side.
    pub calls_head: Hsla,
    pub puts_head: Hsla,
    pub oi_calls: Hsla,
    pub oi_puts: Hsla,
    pub candle_up: Hsla,
    pub candle_down: Hsla,
}

pub struct Set {
    pub name: &'static str,
    /// canvas, pane, head, well, raise, line, hair, text, mid, dim, on, up, down, gold.
    c: [u32; 14],
}
pub const SETS: [Set; 12] = [
    Set {
        name: "Grey",
        c: [
            0x666767, 0x343535, 0x424343, 0x2a2b2b, 0x525353, 0x525353, 0x3f4040, 0xe8e8e6, 0xc8c9c7, 0xb0b1af,
            0x1e1f1f, 0x86cba5, 0xeda298, 0xe2ad38,
        ],
    },
    Set {
        name: "Ash",
        c: [
            0x4d4e4e, 0x262727, 0x323333, 0x1e1f1f, 0x434444, 0x434444, 0x313232, 0xdfdfdd, 0xbcbdbb, 0xa0a19f,
            0x1a1b1b, 0x83c5a1, 0xe59b91, 0xdba83c,
        ],
    },
    Set {
        name: "Charcoal",
        c: [
            0x3a3a3a, 0x1c1c1c, 0x272727, 0x151515, 0x383838, 0x393939, 0x282828, 0xd9d9d7, 0xb4b4b2, 0x969694,
            0x161616, 0x7fbd9c, 0xdc958d, 0xd3a340,
        ],
    },
    Set {
        name: "Amber",
        c: [
            0x3b352d, 0x191715, 0x25221e, 0x121110, 0x38332c, 0x38332c, 0x27241f, 0xe2c48c, 0xc2a56f, 0xa08a60,
            0x171512, 0x8fc08a, 0xe58f74, 0xf09a3a,
        ],
    },
    Set {
        name: "Sand",
        c: [
            0x6f675b, 0x37332d, 0x46413a, 0x2c2925, 0x565046, 0x565046, 0x433f38, 0xebe5da, 0xcec7ba, 0xb5ae9f,
            0x211e1a, 0x9bc79a, 0xe8a08c, 0xe3b04a,
        ],
    },
    Set {
        name: "Mocha",
        c: [
            0x5a4d43, 0x2d2723, 0x3b342f, 0x231e1b, 0x4b423b, 0x4b423b, 0x39322d, 0xe8dfd6, 0xc9bdb1, 0xada094,
            0x1c1815, 0x97c69c, 0xe79c86, 0xdfae58,
        ],
    },
    Set {
        name: "Olive",
        c: [
            0x62634f, 0x31322a, 0x3f4036, 0x272821, 0x4f5044, 0x4f5044, 0x3c3d33, 0xe7e7da, 0xc8c9b6, 0xadae9b,
            0x1d1e18, 0xa3c98a, 0xe6a088, 0xdfb54c,
        ],
    },
    Set {
        name: "Sage",
        c: [
            0x5f6b62, 0x2e3530, 0x3b443d, 0x252b27, 0x4b554d, 0x4b554d, 0x39413b, 0xe3e8e1, 0xc3cbc2, 0xa9b2a8,
            0x1b201c, 0x93cfa3, 0xe9a294, 0xdcb24e,
        ],
    },
    Set {
        name: "Rosewood",
        c: [
            0x675756, 0x342c2c, 0x433939, 0x2a2323, 0x544848, 0x544848, 0x403636, 0xebe2e0, 0xcdc0be, 0xb5a6a4,
            0x201a1a, 0x92c9a4, 0xefa09a, 0xe0ae55,
        ],
    },
    Set {
        name: "Plum",
        c: [
            0x685f67, 0x363036, 0x443d44, 0x2c272c, 0x554c55, 0x554c55, 0x423b42, 0xe9e4e8, 0xcac3c9, 0xb2aab1,
            0x201b20, 0x8ccaa8, 0xeba0a0, 0xdfae4f,
        ],
    },
    Set {
        name: "Paper",
        c: [
            0xbdb5a5, 0xf1ece1, 0xe3dccd, 0xd8d0bf, 0xfbf8f1, 0xcbc2b0, 0xe4ddcf, 0x2b2822, 0x4c473d, 0x625c50,
            0xfaf7f0, 0x2c6b47, 0xa03c2a, 0x8f6200,
        ],
    },
    Set {
        name: "Light",
        c: [
            0xb9bdba, 0xeff0ee, 0xdfe2df, 0xd3d7d3, 0xfafaf9, 0xc3c7c3, 0xdfe1de, 0x232524, 0x454846, 0x5b5f5c,
            0xf7f8f6, 0x1d6b4c, 0xa33527, 0x906400,
        ],
    },
];
/// Colours of the candles, whatever the set.
pub const CANDLES: [&str; 4] = ["Soft", "Teal", "Gold", "Grey"];

fn c(v: u32) -> Hsla {
    rgb(v).into()
}
/// `part` of `a` over `b`, as a solid colour.
fn mix(a: u32, b: u32, part: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (rgb(a), rgb(b));
    let m = |a: f32, b: f32| a * part + b * (1. - part);
    Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: 1. }.into()
}
impl Set {
    pub fn theme(&self) -> Theme {
        let [canvas, pane, head, well, raise, line, hair, text, mid, dim, on, up, down, gold] = self.c;
        // Softer than the trades that stand on them.
        let (rise, fall) = match CANDLE.load(Ordering::Relaxed) {
            1 => (mix(0x25a793, pane, 0.85), mix(0xe2695e, pane, 0.8)),
            2 => (mix(gold, pane, 0.8), mix(dim, pane, 0.55)),
            3 => (mix(mid, pane, 0.75), mix(dim, pane, 0.42)),
            _ => (mix(up, pane, 0.62), mix(down, pane, 0.62)),
        };
        Theme {
            canvas: c(canvas),
            pane: c(pane),
            head: c(head),
            well: c(well),
            raise: c(raise),
            line: c(line),
            hair: c(hair),
            text: c(text),
            mid: c(mid),
            dim: c(dim),
            on: c(on),
            up: c(up),
            down: c(down),
            gold: c(gold),
            calls: mix(up, pane, 0.09),
            puts: mix(down, pane, 0.09),
            calls_head: mix(up, pane, 0.24),
            puts_head: mix(down, pane, 0.24),
            oi_calls: mix(up, pane, 0.6),
            oi_puts: mix(down, pane, 0.6),
            candle_up: rise,
            candle_down: fall,
        }
    }
}

static CHOSEN: AtomicUsize = AtomicUsize::new(0);
static CANDLE: AtomicUsize = AtomicUsize::new(0);
pub fn candle() -> usize {
    CANDLE.load(Ordering::Relaxed)
}
pub fn choose_candle(i: usize) {
    CANDLE.store(i.min(CANDLES.len() - 1), Ordering::Relaxed);
}
pub fn chosen() -> usize {
    CHOSEN.load(Ordering::Relaxed)
}
pub fn choose(i: usize) {
    CHOSEN.store(i.min(SETS.len() - 1), Ordering::Relaxed);
}
pub fn theme() -> Theme {
    SETS[chosen()].theme()
}

/// Reads the colours and the panel sizes of last time.
pub fn load(home: &Path, split: &mut [f32; 3]) {
    let Ok(s) = std::fs::read_to_string(home.join("data/look.txt")) else { return };
    let mut words = s.split_whitespace();
    if let Some(i) = words.next().and_then(|n| SETS.iter().position(|s| s.name == n)) {
        choose(i);
    }
    if let Some(i) = words.next().and_then(|n| CANDLES.iter().position(|s| *s == n)) {
        choose_candle(i);
    }
    for (a, v) in split.iter_mut().zip(words) {
        *a = v.parse().ok().filter(|v| (0.1..0.9).contains(v)).unwrap_or(*a);
    }
}
pub fn save(home: &Path, split: &[f32; 3]) {
    let [a, b, d] = split;
    let s = format!("{} {} {a:.3} {b:.3} {d:.3}\n", SETS[chosen()].name, CANDLES[candle()]);
    let _ = std::fs::create_dir_all(home.join("data"));
    let _ = std::fs::write(home.join("data/look.txt"), s);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn light(v: u32) -> f64 {
        let f = |s: u32| {
            let x = f64::from(v >> s & 255) / 255.;
            if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0)
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn every_set_is_easy_to_read() {
        for s in &SETS {
            let [canvas, pane, head, _, raise, _, _, text, mid, dim, on, up, down, gold] = s.c;
            let ok = |what: &str, a, b, least: f64, most: f64| {
                let k = contrast(a, b);
                assert!((least..=most).contains(&k), "{}: {what} {k:.2}", s.name);
            };
            // Clear, but never glaring.
            ok("text", text, pane, 9., 14.5);
            ok("second text", mid, pane, 7., 11.);
            ok("labels", dim, head, 4.5, 8.);
            ok("text on a chosen button", text, raise, 6., 16.);
            ok("green", up, pane, 5., 10.);
            ok("red", down, pane, 5., 10.);
            ok("green chip", on, up, 5., 14.);
            ok("red chip", on, down, 5., 14.);
            ok("gold", gold, pane, 4., 10.);
            ok("gold tag", on, gold, 4., 14.);
            ok("panel on the canvas", pane, canvas, 1.45, 4.);
            for v in s.c {
                let (r, g, b) = (v >> 16 & 255, v >> 8 & 255, v & 255);
                assert!(b <= r.max(g), "{}: {v:06x} is blue", s.name);
            }
        }
    }
    #[test]
    fn look_is_kept() {
        let dir = std::env::temp_dir().join(format!("niftydesk-look-{}", std::process::id()));
        save(&dir, &[0.5, 0.6, 0.4]);
        let mut s = [0.1; 3];
        load(&dir, &mut s);
        assert_eq!(s, [0.5, 0.6, 0.4]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
