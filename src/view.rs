//! The whole screen: numbers on top, the charts, the option chain at the left and the positions at the right.
use crate::{
    chart::{self, Span, Tip},
    draw::{Al, Pen, Rect, St, group, inside, lots, rupees, signed},
    model::{Act, Greeks, Kind, Model, Phase, Position, Totals, UNDER},
    past::Past,
    theme::{self, SETS, Theme, theme},
    time,
};
use gpui::Hsla;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const DASH: &str = "\u{2013}";
const ROW: f32 = 28.;
pub const HEAD: f32 = 38.;
const NAMES: f32 = 26.;
const STRIP: f32 = 78.;
/// Between the panels, and around them.
const GAP: f32 = 8.;
/// Corners of a panel.
pub const ROUND: f32 = 8.;
/// Half of the strike column.
const SPINE: f32 = 46.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Minutes(i64),
    Today,
    Money(bool),
    /// Net delta with every position counted as one lot, or with all lots.
    One(bool),
    Tab(Tab),
    Open(Menu),
    Expiry(i64),
    Colours(usize),
    Candles(usize),
    /// Opens an orders sheet; one of its days; back to the live desk.
    Sheet,
    Day(usize),
    Live,
    /// A past day: its trades as badges, or its positions as bars.
    Held(bool),
    /// Lets go of the chosen moment of a past day.
    End,
    /// Inside an open list, but on none of its choices.
    Stay,
    /// The space between two panels, to drag.
    Split(usize),
    /// A strike, call or put: its trades light up on the chart.
    Leg(f64, bool),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Positions,
    Orders,
    Log,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Menu {
    Expiries,
    Colours,
    Days,
}

/// The charts' part of the height, then the left panel's part of the width, above and below.
pub const SPLIT: [f32; 3] = [0.44, 0.62, 0.5];
const LEAST: [(f32, f32); 3] = [(0.25, 0.68), (0.35, 0.75), (0.4, 0.62)];

/// What the user has set, and where things were drawn last.
pub struct Ui {
    pub minutes: i64,
    /// None: the whole session, moving on with time.
    pub span: Option<Span>,
    /// Where the drag began, the span then, and the time to choose if it stays a click.
    drag: Option<(f32, Span, Option<i64>)>,
    /// The chosen moment of a past day; None: its end.
    pub at: Option<i64>,
    pub held: bool,
    /// The expiry chosen in the chain of a past day.
    expiry: Option<i64>,
    /// Prices of a past day do not move; they only differ from one moment to the next.
    still: bool,
    grip: Option<usize>,
    pub split: [f32; 3],
    pub money: bool,
    pub one: bool,
    tab: Tab,
    /// None: the money strike in the middle.
    chain: Option<f32>,
    chain_at: f32,
    side: f32,
    menu: Option<Menu>,
    /// Where the open list hangs.
    hang: (f32, f32),
    pub mouse: Option<(f32, f32)>,
    /// Time under the mouse, shown on both charts.
    pub cross: Option<i64>,
    pub focus: Option<(f64, bool)>,
    pub hits: Vec<(Rect, Hit)>,
    areas: [Rect; 4],
    size: (f32, f32),
    /// Last price of each option, whether it rose, and when.
    ticks: HashMap<String, (f64, bool, Option<Instant>)>,
}
impl Default for Ui {
    fn default() -> Self {
        Self {
            minutes: 3,
            span: None,
            drag: None,
            at: None,
            held: false,
            expiry: None,
            still: false,
            grip: None,
            split: SPLIT,
            money: false,
            one: false,
            tab: Tab::Positions,
            chain: None,
            chain_at: 0.,
            side: 0.,
            menu: None,
            hang: (0., 0.),
            mouse: None,
            cross: None,
            focus: None,
            hits: Vec::new(),
            areas: [[0.; 4]; 4],
            size: (0., 0.),
            ticks: HashMap::new(),
        }
    }
}
/// Nifty chart, delta chart, chain, positions.
fn areas(w: f32, h: f32, split: [f32; 3]) -> [Rect; 4] {
    let (top, wide) = (GAP + STRIP + GAP, w - 3. * GAP);
    let room = h - top - 2. * GAP;
    let high = (room * split[0]).round();
    let (low, a, b) = (top + high + GAP, (wide * split[1]).round(), (wide * split[2]).round());
    [
        [GAP, top, a, high],
        [2. * GAP + a, top, wide - a, high],
        [GAP, low, b, room - high],
        [2. * GAP + b, low, wide - b, room - high],
    ]
}

impl Ui {
    pub fn find(&self, at: (f32, f32)) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| inside(*r, at)).map(|h| h.1)
    }
    /// The space being dragged, or under the mouse.
    pub fn grip(&self) -> Option<usize> {
        self.grip.or_else(|| match self.find(self.mouse?) {
            Some(Hit::Split(i)) => Some(i),
            _ => None,
        })
    }
    /// The time under the mouse, on either chart.
    fn look(&mut self, m: &Model) {
        self.cross = self.mouse.filter(|_| self.menu.is_none() && self.grip.is_none()).and_then(|q| {
            let n = chart::Nifty::new(self.areas[0], m, self);
            if inside(n.plot, q) {
                n.index(q.0).map(|i| n.bars[i].t)
            } else {
                let d = chart::Delta::new(self.areas[1], m);
                inside(d.plot, q).then(|| d.time(q.0))
            }
        });
        if m.past.is_some() {
            // Whole minutes, for which the line has a point.
            let day = |c: &i64| time::day(*c) == m.session();
            self.cross = self.cross.filter(day).map(|c| c - c.rem_euclid(60)).or(self.at);
        }
    }
    /// True when the look has changed and should be kept.
    pub fn release(&mut self) -> bool {
        if let Some((_, _, Some(t))) = self.drag.take() {
            self.at = Some(t);
        }
        self.grip.take().is_some()
    }
    pub fn click(&mut self, m: &Model, at: (f32, f32), twice: bool) -> Option<Hit> {
        let m = &*m.shown();
        self.mouse = Some(at);
        self.look(m);
        let hit = self.find(at);
        let open = self.menu.take();
        match hit {
            Some(Hit::Minutes(k)) => (self.minutes, self.span) = (k, None),
            Some(Hit::Today) => self.span = None,
            Some(Hit::Money(on)) => self.money = on,
            Some(Hit::One(on)) => (self.one, self.money) = (on, false),
            Some(Hit::Tab(t)) => (self.tab, self.side) = (t, 0.),
            Some(Hit::Open(k)) => self.menu = (open != Some(k)).then_some(k),
            Some(Hit::Expiry(d)) => (self.chain, self.expiry) = (None, m.past.is_some().then_some(d)),
            Some(Hit::Colours(i)) => {
                theme::choose(i);
                self.menu = open;
            }
            Some(Hit::Candles(i)) => {
                theme::choose_candle(i);
                self.menu = open;
            }
            Some(Hit::Stay) => self.menu = open,
            Some(Hit::Day(_) | Hit::Live) => {
                (self.at, self.span, self.side, self.chain, self.expiry) = (None, None, 0., None, None);
            }
            Some(Hit::Sheet) => {}
            Some(Hit::Held(on)) => self.held = on,
            Some(Hit::End) => self.at = None,
            Some(Hit::Split(i)) => {
                if twice {
                    self.split[i] = SPLIT[i];
                }
                self.grip = Some(i);
            }
            Some(Hit::Leg(..)) | None => {
                let past = m.past.is_some();
                let n = chart::Nifty::new(self.areas[0], m, self);
                if inside(n.plot, at) {
                    if twice {
                        (self.span, self.at) = (None, None);
                    } else {
                        self.drag = Some((at.0, n.span, self.cross.filter(|_| past)));
                    }
                } else if past && inside(chart::Delta::new(self.areas[1], m).plot, at) {
                    self.at = self.cross.filter(|_| !twice);
                }
            }
        }
        hit
    }
    pub fn moved(&mut self, m: &Model, at: (f32, f32)) {
        let m = &*m.shown();
        self.mouse = Some(at);
        self.look(m);
        if let Some(i) = self.grip {
            let (w, h) = self.size;
            let top = 2. * GAP + STRIP;
            let k = if i == 0 {
                (at.1 - top - GAP / 2.) / (h - top - 2. * GAP)
            } else {
                (at.0 - 1.5 * GAP) / (w - 3. * GAP)
            };
            self.split[i] = k.clamp(LEAST[i].0, LEAST[i].1);
        } else if let Some((x, from, _)) = self.drag {
            let n = chart::Nifty::new(self.areas[0], m, self);
            if (at.0 - x).abs() > 2. || self.span.is_some() {
                self.span = Some(n.slide(from, (x - at.0) / n.step()));
            }
            // Moved: no longer a click.
            if (at.0 - x).abs() > 2. {
                self.drag = Some((x, from, None));
            }
        }
    }
    pub fn wheel(&mut self, m: &Model, at: (f32, f32), by: f32) {
        let m = &*m.shown();
        let [nifty, _, chain, side] = self.areas;
        if inside(nifty, at) {
            let n = chart::Nifty::new(nifty, m, self);
            self.span = Some(n.zoom(at.0, (-by / 400.).exp()));
        } else if inside(chain, at) {
            self.chain = Some(self.chain_at - by);
        } else if inside(side, at) {
            self.side -= by;
        }
    }
    /// Green or red for a moment after a price has moved.
    fn moving(&mut self, t: &Theme, key: &str, v: f64) -> Hsla {
        if self.still {
            return t.text;
        }
        let Some(e) = self.ticks.get_mut(key) else {
            self.ticks.insert(key.into(), (v, false, None));
            return t.text;
        };
        if e.0 != v {
            *e = (v, v > e.0, Some(Instant::now()));
        }
        match e.2 {
            Some(at) if at.elapsed() < Duration::from_millis(700) => {
                if e.1 {
                    t.up
                } else {
                    t.down
                }
            }
            _ => t.text,
        }
    }
}

/// A panel with its top row.
pub fn card(p: &mut Pen, t: &Theme, r: Rect) {
    p.round(r, ROUND, t.pane);
    p.cap([r[0], r[1], r[2], HEAD], ROUND, true, t.head);
}
/// A button with a word; returns its width.
#[allow(clippy::too_many_arguments)]
fn button(p: &mut Pen, t: &Theme, ui: &mut Ui, x: f32, y: f32, s: &str, on: bool, hit: Hit) -> f32 {
    let st = St(13., 500., t.text);
    let w = p.width(s, st) + 20.;
    let r = [x, y, w, 24.];
    let hot = ui.mouse.is_some_and(|q| inside(r, q));
    if on || hot {
        p.round(r, 5., if on { t.raise } else { t.raise.opacity(0.5) });
    }
    p.text(s, x + w / 2., y, 24., St(13., 500., if on || hot { t.text } else { t.mid }), Al::C);
    ui.hits.push((r, hit));
    w
}
/// Buttons of which one is chosen, in one dark tray.
pub fn tray(p: &mut Pen, t: &Theme, ui: &mut Ui, x: f32, y: f32, list: &[(&str, bool, Hit)]) -> f32 {
    let wide: f32 = list.iter().map(|l| p.width(l.0, St(13., 500., t.text)) + 22.).sum::<f32>() + 2.;
    p.round([x, y, wide, 28.], 7., t.well);
    let mut at = x + 2.;
    for (s, on, hit) in list {
        at += button(p, t, ui, at, y + 2., s, *on, *hit) + 2.;
    }
    wide
}
/// Tabs that stand in the top row of a panel; the open one is one piece with the panel below.
pub fn tabs(p: &mut Pen, t: &Theme, ui: &mut Ui, r: Rect, list: &[(&str, String, bool, Hit)]) -> f32 {
    let mut x = r[0];
    for (i, (s, n, on, hit)) in list.iter().enumerate() {
        let (st, small) = (St(13.5, 600., t.text), St(12.5, 500., t.dim));
        let more = if n.is_empty() { 0. } else { p.width(n, small) + 7. };
        let w = p.width(s, st) + more + 32.;
        let b = [x, r[1], w, HEAD];
        let hot = ui.mouse.is_some_and(|q| inside(b, q));
        if *on {
            let first = if i == 0 { ROUND } else { 0. };
            if i == 0 {
                p.cap([x, r[1], w, HEAD], ROUND, true, t.pane);
                p.rect([x + w - ROUND, r[1], ROUND, HEAD], t.pane);
            } else {
                p.rect(b, t.pane);
            }
            p.rect([x + first, r[1], w - first, 2.], t.gold);
        } else {
            p.rect([x + w - 1., r[1] + 10., 1., HEAD - 20.], t.line);
        }
        let ink = if *on || hot { t.text } else { t.mid };
        let used = p.text(s, x + 16., r[1], HEAD, St(st.0, st.1, ink), Al::L);
        p.text(n, x + 16. + used + 7., r[1], HEAD, small, Al::L);
        ui.hits.push((b, *hit));
        x += w;
    }
    x - r[0]
}
pub fn gain(t: &Theme, v: f64) -> Hsla {
    if v >= 0.5 {
        t.up
    } else if v <= -0.5 {
        t.down
    } else {
        t.text
    }
}
/// Lots stand on a filled colour: bought green, sold red.
fn chip(p: &mut Pen, t: &Theme, x: f32, y: f32, h: f32, v: f64) {
    let (s, st) = (lots(v), St(13.5, 600., t.on));
    let w = (p.width(&s, st) + 14.).max(34.);
    p.round([x - w / 2., y + h / 2. - 10., w, 20.], 4., if v < 0. { t.down } else { t.up });
    p.text(&s, x, y, h, st, Al::C);
}

pub fn draw(p: &mut Pen, ui: &mut Ui, m: &Model, w: f32, h: f32) {
    let m = &*m.shown();
    let t = &theme();
    ui.hits.clear();
    ui.size = (w, h);
    ui.areas = areas(w, h, ui.split);
    let [a, b, c, d] = ui.areas;
    p.rect([0., 0., w, h], t.canvas);
    let (nifty, delta) = (chart::Nifty::new(a, m, ui), chart::Delta::new(b, m));
    // While a list is open, nothing below it answers; nor while a panel is resized.
    let real = ui.mouse;
    if ui.menu.is_some() || ui.grip.is_some() {
        ui.mouse = None;
    }
    ui.look(m);
    // A past day shows what stood at the time under the mouse, else at the chosen one, else at its end.
    let whole = m.totals(&m.greeks());
    ui.still = m.past.is_some();
    let then = m.past.as_ref().map(|d| {
        let mut then = d.at(ui.cross.unwrap_or(d.end), ui.expiry.unwrap_or(m.expiry));
        then.past = m.past.clone();
        then.sheet = m.sheet.clone();
        then
    });
    let all = m;
    let m = then.as_ref().unwrap_or(m);
    let g = m.greeks();
    let sum = m.totals(&g);
    strip(p, t, ui, m, &sum, [GAP, GAP, w - 2. * GAP, STRIP]);
    // The chain and the list come first: they say which strike is under the mouse.
    ui.focus = None;
    chain(p, t, ui, m, &g, c);
    side(p, t, ui, m, &g, &sum, d);
    let tip = chart::nifty(p, t, ui, all, m, a, &nifty);
    chart::delta(p, t, ui, all, &whole, b, &delta);

    ui.hits.push(([GAP, c[1] - GAP, w - 2. * GAP, GAP], Hit::Split(0)));
    ui.hits.push(([b[0] - GAP, b[1], GAP, b[3]], Hit::Split(1)));
    ui.hits.push(([d[0] - GAP, d[1], GAP, d[3]], Hit::Split(2)));
    ui.mouse = real;
    let held = if ui.menu.is_some() { None } else { ui.grip() };
    for (i, r) in [
        [w / 2. - 18., c[1] - GAP / 2. - 1., 36., 2.],
        [b[0] - GAP / 2. - 1., b[1] + b[3] / 2. - 18., 2., 36.],
        [d[0] - GAP / 2. - 1., d[1] + d[3] / 2. - 18., 2., 36.],
    ]
    .into_iter()
    .enumerate()
    {
        p.round(r, 1., if held == Some(i) { t.text } else { t.mid.opacity(0.4) });
    }

    if let Some(tip) = tip {
        tooltip(p, t, &tip, w, h);
    }
    match ui.menu {
        Some(Menu::Expiries) => expiries(p, t, ui, m),
        Some(Menu::Colours) => colours(p, t, ui),
        Some(Menu::Days) => days(p, t, ui, m),
        None => {}
    }
}

/// The numbers that matter most.
fn strip(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model, sum: &Totals, r: Rect) {
    p.round(r, ROUND, t.pane);
    // The colour sets, at the far right.
    let word = "Colours";
    let bw = p.width(word, St(13., 500., t.text)) + 72.;
    let b = [r[0] + r[2] - bw - 14., r[1] + 8., bw, 28.];
    let open = ui.menu == Some(Menu::Colours);
    let hot = open || ui.mouse.is_some_and(|q| inside(b, q));
    p.frame(b, 6., 1., if hot { t.raise } else { t.pane }, t.line);
    swatch(p, b[0] + 21., b[1] + 14., &SETS[theme::chosen()].theme(), t);
    p.text(word, b[0] + 42., b[1], 28., St(13., 500., t.text), Al::L);
    p.arrow(b[0] + bw - 14., b[1] + 14., t.mid);
    ui.hits.push((b, Hit::Open(Menu::Colours)));
    if open {
        ui.hang = (b[0] + bw, b[1] + 32.);
    }
    // Below it, the days of an orders sheet.
    let c = [b[0], b[1] + 34., bw, 28.];
    let open = ui.menu == Some(Menu::Days);
    let hot = open || ui.mouse.is_some_and(|q| inside(c, q));
    p.frame(c, 6., 1., if hot { t.raise } else { t.pane }, if m.past.is_some() { t.gold } else { t.line });
    let s = m.past.as_ref().map_or("Past day".into(), |d| time::short(d.on.day));
    p.text(&s, c[0] + 12., c[1], 28., St(13., 500., t.text), Al::L);
    p.arrow(c[0] + bw - 14., c[1] + 14., t.mid);
    // Without a sheet there is nothing to choose from yet.
    ui.hits.push((c, if m.sheet.is_some() { Hit::Open(Menu::Days) } else { Hit::Sheet }));
    if open {
        ui.hang = (c[0] + bw, c[1] + 32.);
    }

    let w = b[0] - r[0] - 10.;
    let wide = w >= 1150.;
    let cols: [f32; 6] = if wide { [0.17, 0.18, 0.13, 0.22, 0.14, 0.16] } else { [0.17, 0.19, 0.14, 0.2, 0.14, 0.16] };
    let mut x = r[0];
    let mut put = |p: &mut Pen, i: usize, title: &str, value: &str, ink: Hsla, rest: &str, ink2: Hsla| {
        let left = x + 16.;
        if i > 0 {
            p.rect([x, r[1] + 14., 1., STRIP - 28.], t.line);
        }
        x += cols[i] * w;
        let size = if i < 2 { 25. } else { 20. };
        p.text(title, left, r[1] + 9., 18., St(13., 400., t.dim), Al::L);
        p.text(value, left, r[1] + 26., 28., St(size, 600., ink), Al::L);
        p.text(rest, left, r[1] + 53., 18., St(13., 400., ink2), Al::L);
        left
    };

    let up = m.spot - m.prev_close;
    let known = m.prev_close > 0. && m.spot > 0.;
    let by =
        if known { format!("{} ({}%)", signed(up, 2), signed(up / m.prev_close * 100., 2)) } else { String::new() };
    let spot = if m.spot > 0. { group(m.spot, 2) } else { DASH.into() };
    let ink = if !known || up == 0. {
        t.mid
    } else if up > 0. {
        t.up
    } else {
        t.down
    };
    let past = m.past.as_deref();
    let clock = past.map(|d| time::hm(m.now().min(d.end)));
    put(p, 0, past.map_or("Nifty 50", |d| d.on.index.name), &spot, t.text, &by, ink);
    // A total that lacks a price says so.
    let rest = if sum.missing > 0 {
        format!("{} without a price", sum.missing)
    } else {
        format!("{} booked", rupees(sum.booked))
    };
    let title = match (&clock, past) {
        (Some(c), Some(d)) if m.now() < d.end => format!("P&L at {c}"),
        (_, Some(_)) => "P&L before charges".into(),
        _ => "P&L today".into(),
    };
    put(p, 1, &title, &rupees(sum.pnl), gain(t, sum.pnl), &rest, t.mid);
    // Both ways at once: the chosen one large, the other below it.
    let one = ui.one;
    let of = |one: bool| chart::points(if one { sum.one } else { sum.delta }, one);
    let title = format!("Net delta, {}", chart::unit(one));
    let left = put(p, 2, &title, &of(one), t.text, &format!("{} {}", chart::unit(!one), of(!one)), t.mid);
    ui.hits.push(([left - 6., r[1] + 8., cols[2] * w - 16., STRIP - 16.], Hit::One(!one)));
    match m.funds {
        // The sheet has no margin; how far the day swung is worth more here.
        _ if past.is_some() => {
            let d = past.expect("just checked");
            let rest = format!("Highest {}", Past::point(&d.high));
            let title = format!("Lowest P&L, at {}", time::hm(d.low.t));
            put(p, 3, &title, &rupees(d.low.pnl), gain(t, d.low.pnl), &rest, t.mid);
        }
        Some(f) => {
            let used = format!("\u{20b9}{}", group(f.used, 0));
            let free = format!("\u{20b9}{} free", group(f.free, 0));
            let left = put(p, 3, "Margin in use", &used, t.text, &free, t.mid);
            // How much of the money is in use.
            let part = (f.used / (f.used + f.free).max(1.)).clamp(0., 1.) as f32;
            let from = left + p.width(&free, St(13., 400., t.mid)) + 12.;
            let long = (r[0] + w * cols[..4].iter().sum::<f32>() - 16. - from).min(110.);
            if long > 30. {
                p.round([from, r[1] + 60., long, 5.], 2.5, t.raise);
                p.round([from, r[1] + 60., long * part, 5.], 2.5, if part > 0.85 { t.down } else { t.gold });
            }
        }
        None => drop(put(p, 3, "Margin in use", DASH, t.text, "", t.mid)),
    }
    let open = m.positions.iter().filter(|p| p.net() != 0.).count();
    put(p, 4, "Open positions", &open.to_string(), t.text, &format!("{} closed", m.positions.len() - open), t.mid);
    let n = |a| m.count(a);
    let mut rest = format!("{} filled", n(Phase::Filled));
    if n(Phase::Rejected) > 0 {
        rest += &format!(", {} rejected", n(Phase::Rejected));
    }
    if past.is_some() {
        put(
            p,
            5,
            "Trades",
            &n(Phase::Filled).to_string(),
            t.text,
            &rest[rest.find(", ").map_or(rest.len(), |i| i + 2)..],
            t.mid,
        );
    } else {
        put(p, 5, "Open orders", &n(Phase::Open).to_string(), t.text, &rest, t.mid);
    }
}
/// The days of the opened sheet, the way to another sheet, and the way back.
fn days(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model) {
    let Some(sheet) = &m.sheet else { return };
    let mut list: Vec<(String, String, bool, Hit)> = Vec::new();
    for (i, d) in sheet.days.iter().take(12).enumerate() {
        let on = m.past.as_ref().is_some_and(|x| x.on.day == d.day && x.on.index == d.index);
        list.push((
            format!("{} {}", time::short(d.day), d.index.name),
            format!("{} trades", d.trades),
            on,
            Hit::Day(i),
        ));
    }
    let n = list.len();
    list.push(("Open another sheet".into(), String::new(), false, Hit::Sheet));
    if m.past.is_some() {
        list.push(("Back to live".into(), String::new(), false, Hit::Live));
    }
    let (w, h) = (236., list.len() as f32 * 30. + 17.);
    let b = [ui.hang.0 - w, ui.hang.1, w, h];
    p.frame(b, 7., 1., t.head, t.raise);
    ui.hits.push((b, Hit::Stay));
    p.rect([b[0] + 12., b[1] + 8. + n as f32 * 30., w - 24., 1.], t.line);
    for (i, (a, c, on, hit)) in list.into_iter().enumerate() {
        let l = [b[0] + 4., b[1] + 4. + i as f32 * 30. + if i >= n { 9. } else { 0. }, w - 8., 30.];
        if on || ui.mouse.is_some_and(|q| inside(l, q)) {
            p.round(l, 5., if on { t.raise } else { t.raise.opacity(0.5) });
        }
        p.text(&a, l[0] + 10., l[1], 30., St(13.5, if on { 600. } else { 500. }, t.text), Al::L);
        p.text(&c, l[0] + l[2] - 10., l[1], 30., St(13., 400., t.dim), Al::R);
        ui.hits.push((l, hit));
    }
}
/// A colour set in small: the canvas, a panel, gold.
fn swatch(p: &mut Pen, x: f32, y: f32, s: &Theme, t: &Theme) {
    p.frame([x - 13., y - 9., 26., 18.], 4., 1., s.canvas, t.dim);
    p.round([x - 6., y - 6., 16., 12.], 2., s.pane);
    p.rect([x - 3., y - 1., 10., 2.], s.gold);
}
/// Stays open while colours are tried.
fn colours(p: &mut Pen, t: &Theme, ui: &mut Ui) {
    let (col, rows) = (166., SETS.len().div_ceil(2));
    let (w, h) = (2. * col + 12., rows as f32 * 32. + 88.);
    let b = [ui.hang.0 - w, ui.hang.1, w, h];
    p.frame(b, 7., 1., t.head, t.raise);
    // A click between the choices leaves the list open.
    ui.hits.push((b, Hit::Stay));
    let label = St(13., 400., t.dim);
    for (i, s) in SETS.iter().enumerate() {
        let l = [b[0] + 4. + (i / rows) as f32 * (col + 4.), b[1] + 4. + (i % rows) as f32 * 32., col, 32.];
        let on = i == theme::chosen();
        if on || ui.mouse.is_some_and(|q| inside(l, q)) {
            p.round(l, 5., if on { t.raise } else { t.raise.opacity(0.5) });
        }
        let look = s.theme();
        swatch(p, l[0] + 21., l[1] + 16., &look, t);
        p.text(s.name, l[0] + 42., l[1], 32., St(13.5, if on { 600. } else { 500. }, t.text), Al::L);
        for (k, c) in [look.up, look.down].into_iter().enumerate() {
            p.round([l[0] + l[2] - 34. + k as f32 * 13., l[1] + 11., 10., 10.], 2.5, c);
        }
        ui.hits.push((l, Hit::Colours(i)));
    }
    let y = b[1] + rows as f32 * 32. + 12.;
    p.rect([b[0] + 12., y, w - 24., 1.], t.line);
    p.text("Candles", b[0] + 14., y + 8., 22., label, Al::L);
    let list: Vec<_> =
        theme::CANDLES.iter().enumerate().map(|(i, s)| (*s, i == theme::candle(), Hit::Candles(i))).collect();
    tray(p, t, ui, b[0] + 12., y + 34., &list);
}

fn chain(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model, g: &Greeks, r: Rect) {
    card(p, t, r);
    let mut x = r[0] + 16.;
    x += p.text("Option chain", x, r[1], HEAD, St(14., 600., t.text), Al::L) + 14.;
    if m.expiry > 0 {
        let s = time::short(m.expiry);
        let w = p.width(&s, St(13., 600., t.text)) + 36.;
        let b = [x, r[1] + 6., w, 26.];
        let hot = ui.menu == Some(Menu::Expiries) || ui.mouse.is_some_and(|q| inside(b, q));
        p.frame(b, 5., 1., if hot { t.raise } else { t.pane }, t.line);
        p.text(&s, x + 11., b[1], 26., St(13., 600., t.text), Al::L);
        p.arrow(x + w - 14., b[1] + 13., t.mid);
        ui.hits.push((b, Hit::Open(Menu::Expiries)));
        if ui.menu == Some(Menu::Expiries) {
            ui.hang = (b[0], b[1] + 30.);
        }
        let days = match (m.expiry - time::day(m.now())).max(0) {
            _ if m.past.is_some() => "Estimated between trades".to_string(),
            0 => "expires today".to_string(),
            1 => "1 day left".to_string(),
            n => format!("{n} days left"),
        };
        x += w + 10.;
        x += p.text(&days, x, r[1], HEAD, St(13., 400., t.dim), Al::L) + 20.;
    }
    // What the money strike costs, as far as there is room.
    let mut end = r[0] + r[2] - 16.;
    let facts = [("ATM IV", g.iv.map(|v| format!("{:.1}%", v * 100.))), ("Straddle", g.straddle.map(|v| group(v, 2)))];
    for (k, v) in facts {
        let Some(v) = v else { continue };
        let (a, b) = (St(13., 400., t.dim), St(13.5, 600., t.text));
        let w = p.width(k, a) + 7. + p.width(&v, b);
        if end - w < x {
            break;
        }
        p.text(&v, end, r[1], HEAD, b, Al::R);
        p.text(k, end - w, r[1], HEAD, a, Al::L);
        end -= w + 20.;
    }

    let mid = r[0] + r[2] / 2.;
    let half = r[2] / 2.;
    // Columns, counted from the middle: lots next to the strike, then price, delta and open interest.
    let lots_at = SPINE + 26.;
    let room = half - SPINE - 58.;
    let bars = room > 235.;
    let (d, o, bar) = if bars { (0.31, 0.53, 0.77) } else { (0.38, 1. - 56. / room.max(100.), 1.) };
    // Right edge of a number, so the digits stand in line on both sides.
    let edge = |call: bool, k: f32, wide: f32| {
        let from = SPINE + 58. + k * room;
        if call { mid - from } else { mid + from + wide }
    };
    let cols = [("Price", 0., if bars { 60. } else { 52. }), ("Delta", d, 36.), ("OI lakh", o, 48.)];

    // Calls and puts, with all lots of this expiry.
    let y = r[1] + HEAD;
    let of = |call: bool| -> (f64, f64) {
        let kind = if call { Kind::Call } else { Kind::Put };
        let l = m.positions.iter().filter(|p| p.kind == kind && p.expiry == m.expiry && p.under == UNDER);
        l.map(Position::lots).fold((0., 0.), |(s, b), v| if v < 0. { (s + v, b) } else { (s, b + v) })
    };
    for call in [true, false] {
        let (x, back) = if call { (r[0], t.calls_head) } else { (mid + SPINE, t.puts_head) };
        let wide = half - SPINE;
        p.rect([x, y, wide, NAMES], back);
        let (sold, bought) = of(call);
        let word = if call { "Calls" } else { "Puts" };
        let s = [(sold, "sold"), (bought, "bought")].into_iter().filter(|v| v.0 != 0.);
        let s: Vec<String> = s
            .enumerate()
            .map(|(i, (v, w))| format!("{} {}{w}", group(v, 0), if i == 0 { "lots " } else { "" }))
            .collect();
        let s = s.join(", ");
        let (a, b) = (St(13.5, 600., t.text), St(13., 400., t.mid));
        let long = p.width(word, a) + if s.is_empty() { 0. } else { 10. + p.width(&s, b) };
        let from = x + (wide - long) / 2.;
        let used = p.text(word, from, y, NAMES, a, Al::L);
        p.text(&s, from + used + 10., y, NAMES, b, Al::L);
    }
    let y = y + NAMES;
    let st = St(13., 400., t.dim);
    p.rect([mid - SPINE, y - NAMES, 2. * SPINE, 2. * NAMES], t.head);
    p.text("Strike", mid, y - NAMES / 2., NAMES, st, Al::C);
    for call in [true, false] {
        p.text("Lots", mid + if call { -lots_at } else { lots_at }, y, NAMES, st, Al::C);
        for (s, k, wide) in cols {
            p.text(s, edge(call, k, wide), y, NAMES, st, Al::R);
        }
    }
    p.rect([r[0], y + NAMES - 1., r[2], 1.], t.line);

    let list = [r[0], y + NAMES, r[2], r[1] + r[3] - y - NAMES - 4.];
    if m.rows.is_empty() {
        p.text("Waiting for the option chain", mid, list[1], list[3], St(14., 400., t.dim), Al::C);
        return;
    }
    // The price of Nifty has a row of its own, between the strikes around it.
    let cut = m.rows.partition_point(|x| x.strike <= m.spot);
    let gap = if m.spot > 0. { 24. } else { 0. };
    let money = cut as f32 * ROW;
    let full = m.rows.len() as f32 * ROW + gap;
    let max = (full - list[3]).max(0.);
    let top = ui.chain.unwrap_or(money + gap / 2. - list[3] / 2.).clamp(0., max).round();
    // The wheel goes on from here.
    ui.chain_at = top;
    let most = m.rows.iter().flat_map(|r| r.key.iter().flatten()).filter_map(|k| m.quote(k));
    let most = most.map(|q| q.oi).fold(1., f64::max);
    let mouse = ui.mouse.filter(|q| inside(list, *q));
    p.clip(list, |p| {
        for (i, row) in m.rows.iter().enumerate() {
            let y = list[1] + i as f32 * ROW - top + if i >= cut { gap } else { 0. };
            if y + ROW < list[1] || y > list[1] + list[3] {
                continue;
            }
            let k = row.strike;
            // The side in the money has a touch of its colour.
            let wide = half - SPINE;
            if i < cut {
                p.rect([r[0], y, wide, ROW], t.calls);
            } else {
                p.rect([mid + SPINE, y, wide, ROW], t.puts);
            }
            let mine = [m.lots_at(k, true), m.lots_at(k, false)];
            let here = k == g.atm;
            let spine = if here || mine.iter().any(Option::is_some) { t.raise } else { t.head };
            for (side, call) in [(0, true), (1, false)] {
                let cell = if call { [r[0], y, half, ROW] } else { [mid, y, half, ROW] };
                if mouse.is_some_and(|q| inside(cell, q)) {
                    p.rect(cell, t.raise.opacity(0.6));
                    ui.focus = Some((k, call));
                }
                ui.hits.push((cell, Hit::Leg(k, call)));
                let q = row.key[side].as_ref().and_then(|k| Some((k, m.quote(k)?)));
                let v = St(14., 400., t.mid);
                let mut text = |i: usize, s: String, st: St| {
                    p.text(&s, edge(call, cols[i].1, cols[i].2), y, ROW, st, Al::R);
                };
                let dash = || DASH.to_string();
                let ink = q.map_or(t.dim, |(k, q)| ui.moving(t, k, q.ltp));
                text(0, q.map_or_else(dash, |(_, q)| group(q.ltp, 2)), St(14., 600., ink));
                text(1, g.delta.get(i).and_then(|d| d[side]).map_or_else(dash, |d| format!("{:.2}", d.abs())), v);
                let oi = q.map_or(0., |(_, q)| q.oi);
                text(2, if oi > 0. { group(oi / 1e5, 1) } else { dash() }, v);
                if bars && oi > 0. {
                    let from = SPINE + 58. + bar * room;
                    let long = ((oi / most) as f32 * (half - from - 14.)).max(1.5);
                    let x = if call { mid - from - long } else { mid + from };
                    p.round([x, y + ROW / 2. - 4.5, long, 9.], 1.5, if call { t.oi_calls } else { t.oi_puts });
                }
                if let Some(n) = mine[side] {
                    chip(p, t, mid + if call { -lots_at } else { lots_at }, y, ROW, n);
                }
            }
            p.rect([r[0], y + ROW - 1., r[2], 1.], t.hair);
            p.rect([mid - SPINE, y, 2. * SPINE, ROW], spine);
            p.text(&group(k, 0), mid, y, ROW, St(14., 600., t.text), Al::C);
        }
        if gap > 0. {
            let y = list[1] + money - top;
            p.rect([r[0], y, r[2], gap], t.pane);
            p.rect([r[0], y + gap / 2. - 1., r[2], 1.], t.gold);
            p.round([mid - SPINE, y + 2., 2. * SPINE, gap - 4.], 4., t.gold);
            p.text(&group(m.spot, 2), mid, y, gap, St(13.5, 600., t.on), Al::C);
        }
    });
}
fn expiries(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model) {
    let n = m.expiries.len().min(10);
    let b = [ui.hang.0, ui.hang.1, 168., n as f32 * 28. + 8.];
    p.frame(b, 7., 1., t.head, t.raise);
    for (i, d) in m.expiries.iter().take(n).enumerate() {
        let l = [b[0] + 4., b[1] + 4. + i as f32 * 28., b[2] - 8., 28.];
        let on = *d == m.expiry;
        if on || ui.mouse.is_some_and(|q| inside(l, q)) {
            p.round(l, 5., if on { t.raise } else { t.raise.opacity(0.5) });
        }
        p.text(&time::short(*d), l[0] + 10., l[1], 28., St(13.5, if on { 600. } else { 500. }, t.text), Al::L);
        let days = (d - time::day(m.now())).max(0);
        let s = if days == 1 { "1 day".into() } else { format!("{days} days") };
        p.text(&s, l[0] + l[2] - 10., l[1], 28., St(13., 400., t.dim), Al::R);
        ui.hits.push((l, Hit::Expiry(*d)));
    }
}

/// Columns of a list: name, place from the left as a part of the width, side.
type Cols<const N: usize> = [(&'static str, f32, Al); N];

fn names<const N: usize>(p: &mut Pen, t: &Theme, r: Rect, y: f32, cols: &Cols<N>) {
    for (s, k, al) in cols {
        p.text(s, place(r, *k), y, NAMES, St(13., 400., t.dim), *al);
    }
    p.rect([r[0], y + NAMES - 1., r[2], 1.], t.line);
}
fn place(r: Rect, k: f32) -> f32 {
    r[0] + 16. + k * (r[2] - 32.)
}

fn side(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model, g: &Greeks, sum: &Totals, r: Rect) {
    card(p, t, r);
    let today: Vec<_> = m.events.iter().rev().collect();
    let list = [
        ("Positions", m.positions.len(), Tab::Positions),
        ("Orders", m.orders.len(), Tab::Orders),
        ("Trade log", today.len(), Tab::Log),
    ]
    .map(|(s, n, tab)| (s, if n > 0 { n.to_string() } else { String::new() }, ui.tab == tab, Hit::Tab(tab)));
    tabs(p, t, ui, r, &list);
    let y = r[1] + HEAD;
    let foot = r[1] + r[3] - 30.;
    let list = [r[0], y + NAMES, r[2], foot - y - NAMES];
    let mouse = ui.mouse.filter(|q| inside(list, *q));
    let empty = |p: &mut Pen, s: &str| {
        p.text(s, r[0] + r[2] / 2., list[1], list[3], St(14., 400., t.dim), Al::C);
    };
    let (v, strong) = (St(14., 400., t.mid), St(14., 600., t.text));
    let hover = |p: &mut Pen, ui: &mut Ui, y: f32, leg: Option<(f64, bool)>| {
        if mouse.is_some_and(|q| q.1 >= y && q.1 < y + ROW) {
            p.rect([r[0], y, r[2], ROW], t.raise.opacity(0.6));
            if leg.is_some() {
                ui.focus = leg;
            }
        }
        p.rect([r[0], y + ROW - 1., r[2], 1.], t.hair);
    };
    let leg = |under: &str, kind: Kind, k: f64| {
        (under == UNDER && matches!(kind, Kind::Call | Kind::Put)).then_some((k, kind == Kind::Call))
    };

    match ui.tab {
        Tab::Positions => {
            let cols: Cols<7> = [
                ("Position", 0., Al::L),
                ("Expiry", 0.27, Al::L),
                ("Lots", 0.44, Al::C),
                ("Average", 0.59, Al::R),
                ("Price", 0.71, Al::R),
                ("Delta", 0.83, Al::R),
                ("P&L", 1., Al::R),
            ];
            names(p, t, r, y, &cols);
            let mut all: Vec<&Position> = m.positions.iter().collect();
            all.sort_by(|a, b| {
                let key = |p: &Position| (p.net() == 0., p.under != UNDER, p.expiry);
                key(a).cmp(&key(b)).then(a.strike.total_cmp(&b.strike)).then(a.symbol.cmp(&b.symbol))
            });
            if all.is_empty() {
                let at = |d: &std::sync::Arc<Past>| format!("Nothing held yet at {}", time::hm(m.now().min(d.end)));
                empty(p, &m.past.as_ref().map_or("No positions today".into(), at));
            }
            let open = all.iter().filter(|p| p.net() != 0.).count();
            let extra = if open < all.len() { NAMES } else { 0. };
            ui.side = ui.side.clamp(0., (all.len() as f32 * ROW + extra - list[3]).max(0.));
            let top = ui.side;
            p.clip(list, |p| {
                if open < all.len() {
                    let y = list[1] + open as f32 * ROW - top;
                    p.rect([r[0], y, r[2], NAMES], t.head);
                    p.text(
                        if m.past.is_some() { "Closed by then" } else { "Closed today" },
                        place(r, 0.),
                        y,
                        NAMES,
                        St(13., 400., t.dim),
                        Al::L,
                    );
                }
                for (i, a) in all.iter().enumerate() {
                    let y = list[1] + i as f32 * ROW - top + if i >= open { extra } else { 0. };
                    if y + ROW < list[1] || y > list[1] + list[3] {
                        continue;
                    }
                    hover(p, ui, y, leg(&a.under, a.kind, a.strike));
                    let live = a.net() != 0.;
                    let x = |i: usize| place(r, cols[i].1);
                    p.text(&a.name(), x(0), y, ROW, St(14., 600., if live { t.text } else { t.mid }), Al::L);
                    let e = if a.expiry > 0 { time::short(a.expiry) } else { a.product.clone() };
                    p.text(&e, x(1), y, ROW, v, Al::L);
                    if live {
                        chip(p, t, x(2), y, ROW, a.lots());
                        let avg = a.avg().map_or(DASH.into(), |v| group(v, a.precision));
                        p.text(&avg, x(3), y, ROW, v, Al::R);
                        let q = m.quote(&a.key);
                        let ltp = q.map_or(DASH.into(), |q| group(q.ltp, a.precision));
                        let ink = q.map_or(t.dim, |q| ui.moving(t, &format!("{} ", a.key), q.ltp));
                        p.text(&ltp, x(4), y, ROW, St(14., 600., ink), Al::R);
                        let d = m.unit_delta(a, g).map_or(DASH.into(), |d| {
                            let n = if ui.one { a.one_lot() } else { a.net() };
                            chart::points(d * n * a.factor, ui.one)
                        });
                        p.text(&d, x(5), y, ROW, v, Al::R);
                    }
                    let (s, c) = m.pnl(a).map_or((DASH.into(), t.dim), |v| (rupees(v), gain(t, v)));
                    p.text(&s, x(6), y, ROW, St(14., 600., c), Al::R);
                }
            });
            p.cap([r[0], foot, r[2], 30.], ROUND, false, t.head);
            let left = format!("{} booked, {} open", rupees(sum.booked), rupees(sum.pnl - sum.booked));
            p.text(&left, place(r, 0.), foot, 30., St(13., 400., t.mid), Al::L);
            p.text(
                &chart::points(if ui.one { sum.one } else { sum.delta }, ui.one),
                place(r, 0.83),
                foot,
                30.,
                St(14., 600., t.text),
                Al::R,
            );
            p.text(&rupees(sum.pnl), place(r, 1.), foot, 30., St(14.5, 600., gain(t, sum.pnl)), Al::R);
        }
        Tab::Orders => {
            let cols: Cols<6> = [
                ("Time", 0., Al::L),
                ("Order", 0.15, Al::L),
                ("Lots", 0.44, Al::C),
                ("Filled", 0.58, Al::R),
                ("Price", 0.71, Al::R),
                ("Status", 0.76, Al::L),
            ];
            names(p, t, r, y, &cols);
            if m.orders.is_empty() {
                empty(p, "No orders today");
            }
            // Those still waiting first.
            let mut all: Vec<_> = m.orders.iter().collect();
            all.sort_by_key(|o| o.phase != Phase::Open);
            ui.side = ui.side.clamp(0., (all.len() as f32 * ROW - list[3]).max(0.));
            let top = ui.side;
            p.clip(list, |p| {
                for (i, o) in all.iter().enumerate() {
                    let y = list[1] + i as f32 * ROW - top;
                    if y + ROW < list[1] || y > list[1] + list[3] {
                        continue;
                    }
                    hover(p, ui, y, leg(&o.under, o.kind, o.strike));
                    let x = |i: usize| place(r, cols[i].1);
                    p.text(&time::hms(o.time), x(0), y, ROW, v, Al::L);
                    p.text(&o.name(), x(1), y, ROW, strong, Al::L);
                    chip(p, t, x(2), y, ROW, if o.buy { o.qty } else { -o.qty } / o.lot);
                    p.text(&group(o.filled / o.lot, 0), x(3), y, ROW, v, Al::R);
                    let price = if o.avg > 0. { o.avg } else { o.price };
                    p.text(&if price > 0. { group(price, 2) } else { "market".into() }, x(4), y, ROW, v, Al::R);
                    let (mark, ink) = match o.phase {
                        Phase::Open => (t.gold, t.text),
                        Phase::Filled => (t.up, t.mid),
                        Phase::Cancelled => (t.dim, t.dim),
                        Phase::Rejected => (t.down, t.down),
                    };
                    p.dot(x(5) + 4., y + ROW / 2., 3., mark);
                    let s = if o.reason.is_empty() { &o.words } else { &o.reason };
                    let mut c = s.chars();
                    let s = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
                    p.text(&s, x(5) + 14., y, ROW, St(14., 400., ink), Al::L);
                }
            });
            p.cap([r[0], foot, r[2], 30.], ROUND, false, t.head);
            let s = format!(
                "{} open, {} filled, {} cancelled, {} rejected",
                m.count(Phase::Open),
                m.count(Phase::Filled),
                m.count(Phase::Cancelled),
                m.count(Phase::Rejected)
            );
            p.text(&s, place(r, 0.), foot, 30., St(13., 400., t.mid), Al::L);
        }
        Tab::Log => {
            let cols: Cols<7> = [
                ("Time", 0., Al::L),
                ("Action", 0.18, Al::L),
                ("Position", 0.32, Al::L),
                ("Lots", 0.54, Al::C),
                ("Price", 0.67, Al::R),
                (m.past.as_ref().map_or("Nifty", |d| d.on.index.name), 0.82, Al::R),
                (if m.past.is_some() { "Booked" } else { "Margin in use" }, 1., Al::R),
            ];
            names(p, t, r, y, &cols);
            if today.is_empty() {
                empty(p, "Every entry and exit will be listed here");
            }
            ui.side = ui.side.clamp(0., (today.len() as f32 * ROW - list[3]).max(0.));
            let top = ui.side;
            p.clip(list, |p| {
                for (i, e) in today.iter().enumerate() {
                    let y = list[1] + i as f32 * ROW - top;
                    if y + ROW < list[1] || y > list[1] + list[3] {
                        continue;
                    }
                    hover(p, ui, y, leg(&e.fill.under, e.fill.kind, e.fill.strike));
                    let x = |i: usize| place(r, cols[i].1);
                    let d = time::day(e.fill.time);
                    let when = if d == m.session() {
                        time::hms(e.fill.time)
                    } else {
                        format!("{} {}", time::short(d), time::hm(e.fill.time))
                    };
                    p.text(&when, x(0), y, ROW, v, Al::L);
                    let c = if e.fill.buy { t.up } else { t.down };
                    let word = match e.act {
                        Act::Exit => {
                            p.ring(x(1) + 5., y + ROW / 2., 4.5, 2., t.pane, c);
                            "Exit"
                        }
                        a => {
                            p.dot(x(1) + 5., y + ROW / 2., 4.5, c);
                            if a == Act::Entry { "Entry" } else { "Reversed" }
                        }
                    };
                    p.text(word, x(1) + 16., y, ROW, v, Al::L);
                    p.text(&e.name(), x(2), y, ROW, strong, Al::L);
                    chip(p, t, x(3), y, ROW, e.lots());
                    p.text(&group(e.fill.avg, 2), x(4), y, ROW, v, Al::R);
                    p.text(&e.spot.map_or(DASH.into(), |s| group(s, 1)), x(5), y, ROW, v, Al::R);
                    let s = e.margin.map_or(DASH.into(), |s| format!("\u{20b9}{}", group(s, 0)));
                    let made = e.made.map(|v| (rupees(v), St(14., 600., gain(t, v))));
                    let (s, st) = if m.past.is_some() { made.unwrap_or((String::new(), v)) } else { (s, strong) };
                    p.text(&s, x(6), y, ROW, st, Al::R);
                }
            });
            p.cap([r[0], foot, r[2], 30.], ROUND, false, t.head);
            let n = today.iter().filter(|e| e.act == Act::Exit).count();
            let s = format!("{} entries, {n} exits recorded", today.len() - n);
            p.text(&s, place(r, 0.), foot, 30., St(13., 400., t.mid), Al::L);
        }
    }
}

/// Where a box of this size goes: near the mouse, and off what must stay in sight.
fn beside(at: (f32, f32), keep: Option<Rect>, (wide, high): (f32, f32), (w, h): (f32, f32)) -> (f32, f32) {
    let fit = |x: f32, y: f32| (x.min(w - wide - GAP).max(GAP), y.min(h - high - GAP).max(GAP));
    let Some(k) = keep else { return fit(at.0 + 16., at.1 + 16.) };
    let (right, low) = (k[0] + k[2], k[1] + k[3]);
    let spots = [
        fit(at.0 + 16., low + 4.),
        fit(right + 4., at.1 + 16.),
        fit(k[0] - wide - 4., at.1 + 16.),
        fit(at.0 + 16., k[1] - high - 4.),
    ];
    let over = |s: &(f32, f32)| {
        let a = (s.0 + wide).min(right) - s.0.max(k[0]);
        let b = (s.1 + high).min(low) - s.1.max(k[1]);
        a.max(0.) * b.max(0.)
    };
    spots.into_iter().min_by(|a, b| over(a).total_cmp(&over(b))).expect("there are four")
}
fn tooltip(p: &mut Pen, t: &Theme, tip: &Tip, w: f32, h: f32) {
    const APART: f32 = 18.;
    let (st, small) = (St(13., 600., t.text), St(13., 400., t.mid));
    // The first column is the name; the others are numbers and end in line.
    let count = tip.lines.iter().map(Vec::len).max().unwrap_or(0);
    let style = |i: usize| if i == 0 || i == 1 || i + 1 == count { st } else { small };
    let cols: Vec<f32> = (0..count)
        .map(|i| {
            let words = tip.lines.iter().filter(|l| l.len() > 1).filter_map(|l| l.get(i));
            let head = tip.head.get(i).map_or(0., |s| p.width(s, small));
            words.map(|c| p.width(&c.0, style(i))).fold(head, f32::max)
        })
        .collect();
    let table = cols.iter().sum::<f32>() + APART * count.saturating_sub(1) as f32;
    let wide = (table + 28.).max(p.width(&tip.title, st) + 28.).max(240.);
    // What is left over goes between the columns.
    let apart = APART + (wide - 28. - table) / count.saturating_sub(1).max(1) as f32;
    let names = if tip.head.is_empty() { 0. } else { 20. };
    let high = 38. + names + tip.lines.len() as f32 * 21. + tip.foot.len() as f32 * 20. + 16.;
    let (x, y) = beside(tip.at, tip.keep, (wide, high), (w, h));
    p.frame([x, y, wide, high], 7., 1., t.head, t.raise);
    p.text(&tip.title, x + 14., y + 8., 22., St(13.5, 600., t.text), Al::L);
    let ink = |st: St, v: Option<f64>| St(st.0, st.1, v.map_or(st.2, |v| gain(t, v)));
    let mut line = y + 34.;
    let row = |p: &mut Pen, line: f32, cells: &mut dyn Iterator<Item = (&str, St)>| {
        let mut left = x + 14.;
        for (i, (s, st)) in cells.enumerate() {
            let wide = cols.get(i).copied().unwrap_or(0.);
            if i == 0 {
                p.text(s, left, line, 21., st, Al::L);
            } else {
                p.text(s, left + wide, line, 21., st, Al::R);
            }
            left += wide + apart;
        }
    };
    if names > 0. {
        row(p, line, &mut tip.head.iter().map(|s| (*s, St(12.5, 400., t.dim))));
        line += names;
    }
    for l in &tip.lines {
        row(p, line, &mut l.iter().enumerate().map(|(i, c)| (c.0.as_str(), ink(style(i), c.1))));
        line += 21.;
    }
    line += 7.;
    p.rect([x + 14., line - 2., wide - 28., 1.], t.raise);
    for (k, v, money) in &tip.foot {
        p.text(k, x + 14., line + 1., 20., small, Al::L);
        p.text(v, x + wide - 14., line + 1., 20., ink(st, *money), Al::R);
        line += 20.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tooltip_leaves_the_trades_in_sight() {
        let (size, screen) = ((240., 220.), (1080., 640.));
        let covers = |k: Rect, s: (f32, f32)| {
            s.0 < k[0] + k[2] && k[0] < s.0 + size.0 && s.1 < k[1] + k[3] && k[1] < s.1 + size.1
        };
        for keep in [[400., 200., 90., 60.], [20., 180., 560., 120.], [600., 380., 60., 120.], [500., 190., 80., 100.]]
        {
            for at in [(keep[0] + 12., keep[1] + 12.), (keep[0] + keep[2] - 12., keep[1] + keep[3] - 12.)] {
                let s = beside(at, Some(keep), size, screen);
                assert!(!covers(keep, s), "{keep:?} {s:?}");
                assert!(s.0 >= 0. && s.1 >= 0. && s.0 + size.0 <= screen.0 && s.1 + size.1 <= screen.1);
            }
        }
        assert_eq!(beside((100., 100.), None, size, screen), (116., 116.));
    }
}
