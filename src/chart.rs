//! The two charts on top: Nifty with the trades on it, and the delta or P&L of all positions through the day.
use crate::{
    draw::{Al, Pen, Rect, St, group, inside, lots, rupees, signed},
    model::{Act, Candle, Event, Hold, Kind, Model, Pair, Sample, Totals, UNDER},
    theme::Theme,
    time::{self, CLOSE, DAY, OPEN},
    view::{HEAD, Hit, Ui, card, gain, tabs, tray},
};

const FOOT: f32 = 26.;
const AXIS: f32 = 70.;
/// The column of held positions, between the candles and the prices.
const SIDE: f32 = 176.;
/// Room above the highest line, for the values under the crosshair.
const AIR: f32 = 6.;

/// Joins one-minute candles into longer ones, counted from 9:15.
pub fn bars(c: &[Candle], minutes: i64) -> Vec<Candle> {
    let mut out: Vec<Candle> = Vec::new();
    for c in c {
        let open = time::day(c.t) * DAY + OPEN;
        let t = open + (c.t - open).div_euclid(minutes * 60) * minutes * 60;
        match out.last_mut() {
            Some(b) if b.t == t => {
                b.h = b.h.max(c.h);
                b.l = b.l.min(c.l);
                b.c = c.c;
            }
            _ => out.push(Candle { t, ..*c }),
        }
    }
    out
}

/// Which bars are in view: how many, and how far the right edge lies past the last one.
#[derive(Clone, Copy)]
pub struct Span {
    pub count: f32,
    pub past: f32,
}

pub struct Nifty {
    pub plot: Rect,
    pub bars: Vec<Candle>,
    pub span: Span,
    minutes: i64,
}
impl Nifty {
    pub fn new(r: Rect, m: &Model, ui: &Ui) -> Self {
        let bars = bars(&m.candles, ui.minutes);
        let today = bars.iter().rev().take_while(|b| time::day(b.t) == m.session()).count() as f32;
        // At first the whole session so far, with a little room at the right.
        let own = Span { count: (today * 1.05 + 1.).max(48.), past: (today * 0.05).max(1.) };
        Self {
            plot: [r[0], r[1] + HEAD + AIR, r[2] - AXIS - if ui.held { SIDE } else { 0. }, r[3] - HEAD - FOOT - AIR],
            bars,
            span: ui.span.unwrap_or(own),
            minutes: ui.minutes,
        }
    }
    fn first(&self) -> f32 {
        self.bars.len() as f32 + self.span.past - self.span.count
    }
    pub fn step(&self) -> f32 {
        self.plot[2] / self.span.count
    }
    /// Middle of a bar.
    fn x(&self, i: usize) -> f32 {
        self.plot[0] + (i as f32 + 0.5 - self.first()) * self.step()
    }
    pub fn index(&self, x: f32) -> Option<usize> {
        let i = ((x - self.plot[0]) / self.step() + self.first()).floor();
        (i >= 0. && (i as usize) < self.bars.len()).then_some(i as usize)
    }
    fn bar_of(&self, t: i64) -> Option<usize> {
        let i = self.bars.partition_point(|b| b.t <= t).checked_sub(1)?;
        (time::day(self.bars[i].t) == time::day(t)).then_some(i)
    }
    /// Zooms around the mouse, or slides when `by` is a number of bars.
    pub fn zoom(&self, x: f32, k: f32) -> Span {
        let n = self.bars.len() as f32;
        let count = (self.span.count * k).clamp(20., (n * 1.1).max(60.));
        let at = ((x - self.plot[0]) / self.plot[2]).clamp(0., 1.);
        let past = self.span.past - (self.span.count - count) * (1. - at);
        Self::held(count, past, n)
    }
    pub fn slide(&self, from: Span, bars: f32) -> Span {
        Self::held(from.count, from.past + bars, self.bars.len() as f32)
    }
    fn held(count: f32, past: f32, n: f32) -> Span {
        Span { count, past: past.clamp((count - n).min(0.) - n * 0.02, count * 0.5) }
    }
}

pub struct Delta {
    pub plot: Rect,
    open: i64,
}
impl Delta {
    pub fn new(r: Rect, m: &Model) -> Self {
        Self { plot: [r[0], r[1] + HEAD + AIR, r[2] - AXIS, r[3] - HEAD - FOOT - AIR], open: m.session() * DAY + OPEN }
    }
    fn x(&self, t: i64) -> f32 {
        self.plot[0] + (t - self.open) as f32 / (CLOSE - OPEN) as f32 * self.plot[2]
    }
    pub fn time(&self, x: f32) -> i64 {
        self.open + ((x - self.plot[0]) / self.plot[2] * (CLOSE - OPEN) as f32) as i64
    }
}

/// Round steps of 1, 2 or 5 for about `n` lines.
fn step(range: f64, n: f64) -> f64 {
    let raw = (range / n).max(1e-9);
    let p = 10f64.powf(raw.log10().floor());
    [1., 2., 5., 10.].map(|k| k * p).into_iter().find(|s| *s >= raw).unwrap_or(10. * p)
}
/// `tag` is a value with its own label on the axis; the plain labels keep clear of it.
fn grid(p: &mut Pen, t: &Theme, plot: Rect, lo: f64, hi: f64, tag: f64, sign: bool) {
    let by = step(hi - lo, f64::from(plot[3] / 46.).max(2.));
    let mut v = (lo / by).ceil() * by;
    while v <= hi {
        let y = plot[1] + ((hi - v) / (hi - lo)) as f32 * plot[3];
        p.rect([plot[0], y.round(), plot[2], 1.], t.hair);
        let over = ((v - tag) / (hi - lo)) as f32 * plot[3];
        if over.abs() > 17. {
            let s = if sign { signed(v, 0) } else { group(v, 0) };
            p.text(&s, plot[0] + plot[2] + 8., y - 8., 16., St(12.5, 400., t.dim), Al::L);
        }
        v += by;
    }
}
/// A value on the price axis.
fn tag(p: &mut Pen, plot: Rect, y: f32, s: &str, back: gpui::Hsla, ink: gpui::Hsla) {
    let y = y.clamp(plot[1] + 8., plot[1] + plot[3] - 8.);
    p.round([plot[0] + plot[2] + 2., y - 10., AXIS - 8., 20.], 4., back);
    p.text(s, plot[0] + plot[2] + 8., y - 10., 20., St(12.5, 600., ink), Al::L);
}
/// Whether a plain time at `x` keeps clear of the one under the crosshair.
fn clear(plot: Rect, held: Option<f32>, x: f32) -> bool {
    held.is_none_or(|h| (h.clamp(plot[0] + 22., plot[0] + plot[2] - 22.) - x).abs() > 42.)
}
fn clock(p: &mut Pen, t: &Theme, plot: Rect, x: f32, at: i64) {
    let x = x.clamp(plot[0] + 22., plot[0] + plot[2] - 22.);
    p.round([x - 22., plot[1] + plot[3] + 2., 44., 20.], 4., t.raise);
    p.text(&time::hm(at), x, plot[1] + plot[3] + 2., 20., St(12.5, 600., t.text), Al::C);
}

/// One badge: the trades of one side, bought or sold, that stand too near to each other for badges of their own.
struct Mark {
    buy: bool,
    /// Any of them opens a position.
    entry: bool,
    /// Of the first one.
    bar: usize,
    /// Places in the list of events.
    list: Vec<usize>,
}
/// `apart`: the bars from one badge to the next.
fn marks(n: &Nifty, m: &Model, apart: f32) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    for (i, e) in m.events.iter().enumerate().filter(|(_, e)| e.fill.under == UNDER) {
        let Some(bar) = n.bar_of(e.fill.time) else { continue };
        let (buy, entry) = (e.fill.buy, e.act != Act::Exit);
        let last = out.iter_mut().rev().find(|k| k.buy == buy);
        let same = |k: &&mut Mark| bar == k.bar || (bar - k.bar) as f32 <= apart;
        if let Some(k) = last.filter(same) {
            k.entry |= entry;
            k.list.push(i);
        } else {
            out.push(Mark { buy, entry, bar, list: vec![i] });
        }
    }
    out
}
/// B or S in a circle: full where a position begins, hollow where one ends.
fn badge(p: &mut Pen, t: &Theme, (x, y): (f32, f32), by: f32, buy: bool, entry: bool, faint: bool) {
    let c = if buy { t.up } else { t.down };
    let c = if faint { c.opacity(0.28) } else { c };
    if entry {
        p.dot(x, y, by, c);
    } else {
        p.ring(x, y, by, 1.5, t.pane, c);
    }
    let ink = if !entry {
        c
    } else if faint {
        t.pane
    } else {
        t.on
    };
    p.text(if buy { "B" } else { "S" }, x, y - by, by * 2., St(by * 1.45, 700., ink), Al::C);
}

/// Draws the chart; the tooltip of a trade under the mouse comes back, to be drawn over everything.
/// `now` is the moment on show: the same as `m` but on a past day.
pub fn nifty(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model, now: &Model, r: Rect, n: &Nifty) -> Option<Tip> {
    card(p, t, r);
    let past = m.past.as_deref();
    let name = past.map_or("Nifty 50", |d| d.on.index.name);
    let w = p.text(name, r[0] + 16., r[1], HEAD, St(14., 600., t.text), Al::L);
    let mut x = r[0] + 16. + w + 14.;
    let list = [("1m", 1), ("3m", 3), ("5m", 5), ("15m", 15)].map(|(s, k)| (s, ui.minutes == k, Hit::Minutes(k)));
    x += tray(p, t, ui, x, r[1] + 5., &list) + 8.;
    if ui.span.is_some() {
        let word = if past.is_some() { "Whole day" } else { "Today" };
        x += tray(p, t, ui, x, r[1] + 5., &[(word, false, Hit::Today)]) + 8.;
    }
    let list = [("Trades", !ui.held, Hit::Held(false)), ("Positions", ui.held, Hit::Held(true))];
    x += tray(p, t, ui, x, r[1] + 5., &list) + 8.;
    if past.is_some() && ui.at.is_some() {
        x += tray(p, t, ui, x, r[1] + 5., &[("Day end", false, Hit::End)]) + 8.;
    }
    // What the marks mean.
    let mut k = r[0] + r[2] - 16.;
    if k - x > 270. {
        let marks = [
            ("Exit", None, Some((true, false))),
            ("Entry", None, Some((true, true))),
            ("Sold", None, Some((false, true))),
            ("Bought", None, Some((true, true))),
        ];
        let bars = [("Loss", Some(t.down), None), ("Profit", Some(t.up), None)];
        for &(s, c, sign) in if ui.held { &bars[..] } else { &marks[..] } {
            k -= p.text(s, k, r[1], HEAD, St(13., 400., t.mid), Al::R) + 12.;
            let y = r[1] + HEAD / 2.;
            match (c, sign, s) {
                (Some(c), ..) => p.round([k - 5., y - 5., 10., 10.], 2.5, c),
                (_, Some((_, full)), "Entry" | "Exit") => {
                    if full {
                        p.dot(k, y, 5., t.mid);
                    } else {
                        p.ring(k, y, 5., 1.5, t.head, t.mid);
                    }
                }
                (_, Some((buy, full)), _) => badge(p, t, (k, y), 7., buy, full, false),
                _ => {}
            }
            k -= 20.;
        }
    }

    let plot = n.plot;
    if n.bars.is_empty() {
        let s = if m.demo { "" } else { "Waiting for Nifty candles from Kotak" };
        p.text(s, plot[0] + plot[2] / 2., plot[1], plot[3], St(14., 400., t.dim), Al::C);
        return None;
    }
    let first = n.first().max(0.) as usize;
    let last = ((n.first() + n.span.count).ceil().max(0.) as usize).min(n.bars.len());
    let seen = &n.bars[first.min(last)..last];
    let holds = if ui.held { m.holds() } else { Vec::new() };
    // Badges grow a little with the bars.
    let by = (n.step() * 0.5).clamp(7., 9.);
    let all = if ui.held { Vec::new() } else { marks(n, m, (by * 2. + 1.5) / n.step()) };
    // Up to the prices: the candles, and the column of positions beside them.
    let wide = [plot[0], plot[1], r[2] - AXIS, plot[3]];
    let mut lo = seen.iter().map(|b| b.l).fold(f64::MAX, f64::min);
    let mut hi = seen.iter().map(|b| b.h).fold(f64::MIN, f64::max);
    if seen.is_empty() {
        (lo, hi) = (m.spot - 50., m.spot + 50.);
    }
    // Strikes held not far outside the candles belong in the picture too.
    let near = (hi - lo) * 0.5;
    let (from, to) = (lo - near, hi + near);
    for h in holds.iter().filter(|h| h.strike > from && h.strike < to) {
        (lo, hi) = (lo.min(h.strike), hi.max(h.strike));
    }
    // The badges need room above and below the candles, above them below the values of the bar.
    let part = |px: f32, most: f32| if all.is_empty() { 0.09 } else { f64::from((px / plot[3]).clamp(0.09, most)) };
    let (above, below) = (part(42., 0.23), part(26., 0.17));
    let tall = (hi - lo).max(8.) / (1. - above - below);
    (lo, hi) = (lo - tall * below, hi + tall * above);
    let y = |v: f64| plot[1] + ((hi - v) / (hi - lo)) as f32 * plot[3];
    grid(p, t, wide, lo, hi, m.spot, false);

    // Times below, about every 90 px, and the first bar of each day.
    let every =
        [15, 30, 60, 120, 375].into_iter().find(|e| *e as f32 / n.minutes as f32 * n.step() > 76.).unwrap_or(375);
    let held = ui.cross.and_then(|c| n.bar_of(c)).map(|i| n.x(i));
    for i in first..last {
        let b = &n.bars[i];
        let new = i > 0 && time::day(n.bars[i - 1].t) != time::day(b.t);
        let x = n.x(i);
        if new {
            p.rect([(x - n.step() / 2.).round(), plot[1], 1., plot[3]], t.line);
        }
        let (s, wide) = if new || i == 0 { (time::short(time::day(b.t)), true) } else { (time::hm(b.t), false) };
        let on = wide || b.t.rem_euclid(every * 60) == 0 && b.t.rem_euclid(DAY) - OPEN > every * 30;
        if on && clear(plot, held, x) && x > plot[0] + 16. && x < plot[0] + plot[2] - 16. {
            p.text(&s, x, plot[1] + plot[3], FOOT, St(12.5, 400., if wide { t.mid } else { t.dim }), Al::C);
        }
    }

    let of = |e: &Event, (k, call): (f64, bool)| {
        e.fill.strike == k && e.fill.kind == if call { Kind::Call } else { Kind::Put }
    };
    // A strike without trades leaves the badges alone.
    let focus = ui.focus.filter(|f| all.iter().any(|k| k.list.iter().any(|e| of(&m.events[*e], *f))));
    let pairs = if ui.held { Vec::new() } else { m.pairs() };
    let focus_leg = ui.focus;
    let lot = m.events.iter().rev().map(|e| &e.fill).find(|f| f.under == UNDER).map_or(1., |f| f.lot);
    let (cross, mouse) = (ui.cross, ui.mouse);
    let mut tip = None;
    let spot = m.spot;
    p.clip(plot, |p| {
        // Behind the candles, so they stay clean.
        let moment = cross.filter(|_| past.is_some());
        tip = stands(p, t, n, &holds, focus_leg, moment, mouse, lot, &y);
        let body = (n.step() * 0.66).clamp(1., 11.);
        for i in first..last {
            let (b, x) = (&n.bars[i], n.x(i));
            // Beside the bars of the positions the candles are grey, so that colour means money only.
            let c = match (ui.held, b.c >= b.o) {
                (true, true) => t.mid,
                (true, false) => t.dim.opacity(0.8),
                (false, true) => t.candle_up,
                (false, false) => t.candle_down,
            };
            p.rect([x - 0.5, y(b.h), 1., (y(b.l) - y(b.h)).max(1.)], c);
            let (top, end) = (y(b.o.max(b.c)), y(b.o.min(b.c)));
            p.rect([x - body / 2., top, body, (end - top).max(1.)], c);
        }
        if spot > 0. {
            p.dashes(plot[0], plot[0] + plot[2], y(spot).round(), t.gold.opacity(0.8));
        }
        if let Some(x) = cross.and_then(|c| n.bar_of(c)).map(|i| n.x(i)) {
            p.rect([x.round(), plot[1], 1., plot[3]], t.dim.opacity(0.6));
        }

        // Bought below the candles, sold above, off every bar a badge is as wide as.
        let places: Vec<(f32, f32)> = all
            .iter()
            .map(|k| {
                let x = n.x(k.bar);
                let wide = ((by + body / 2.) / n.step()) as usize;
                let near = &n.bars[k.bar.saturating_sub(wide)..(k.bar + wide + 1).min(n.bars.len())];
                let v = if k.buy {
                    y(near.iter().map(|b| b.l).fold(f64::MAX, f64::min)) + by + 4.
                } else {
                    y(near.iter().map(|b| b.h).fold(f64::MIN, f64::max)) - by - 4.
                };
                (x, v)
            })
            .collect();
        let near = mouse.filter(|q| inside(plot, *q)).and_then(|q| {
            let far = |i: &usize| (places[*i].0 - q.0).hypot(places[*i].1 - q.1);
            (0..all.len()).min_by(|a, b| far(a).total_cmp(&far(b))).filter(|i| far(i) <= by + 4.)
        });
        // Whole trades, from entry to exit: those of the badge under the mouse, else of the contract under it.
        let picked = |i: usize| match near {
            Some(k) => all[k].list.contains(&i),
            None => focus.is_some_and(|f| of(&m.events[i], f)),
        };
        let trips: Vec<&Pair> = pairs.iter().filter(|k| picked(k.exit) || k.entry.is_some_and(picked)).collect();
        let lit = |k: &Mark| {
            let part = |i: &usize| picked(*i) || trips.iter().any(|t| t.exit == *i || t.entry == Some(*i));
            near.is_none() && focus.is_none() || k.list.iter().any(part)
        };
        for (k, at) in all.iter().zip(&places) {
            if at.0 > plot[0] - 12. && at.0 < plot[0] + plot[2] + 12. && !lit(k) {
                badge(p, t, *at, by, k.buy, k.entry, true);
            }
        }
        // A line for each, on the price of the index then; those between the same two bars are one.
        let spot_of = |i: usize| {
            let e = &m.events[i];
            let bar = n.bar_of(e.fill.time)?;
            Some((bar, (n.x(bar), y(e.spot.unwrap_or(n.bars[bar].c)))))
        };
        type Line = (usize, usize, (f32, f32), (f32, f32), Option<f64>);
        let mut lines: Vec<Line> = Vec::new();
        for k in &trips {
            let (Some((i, a)), Some((j, b))) = (k.entry.and_then(spot_of), spot_of(k.exit)) else { continue };
            match lines.iter_mut().find(|l| (l.0, l.1) == (i, j)) {
                Some(l) => l.4 = l.4.zip(k.made).map(|(a, b)| a + b),
                None => lines.push((i, j, a, b, k.made)),
            }
        }
        for (.., a, b, made) in &lines {
            let c = made.map_or(t.mid, |v| gain(t, v));
            p.line([Some(*a), Some(*b)].into_iter(), 2., c);
            for q in [a, b] {
                p.dot(q.0, q.1, 4.5, t.pane);
                p.dot(q.0, q.1, 3., c);
            }
        }
        for (i, (k, at)) in all.iter().zip(&places).enumerate() {
            if at.0 > plot[0] - 12. && at.0 < plot[0] + plot[2] + 12. && lit(k) {
                badge(p, t, *at, if near == Some(i) { by + 1.5 } else { by }, k.buy, k.entry, false);
            }
        }
        let Some(i) = near else { return };
        // What each line made, on the line, where that covers nothing else.
        let mut taken: Vec<Rect> = (0..all.len())
            .filter(|i| lit(&all[*i]))
            .map(|i| [places[i].0 - by, places[i].1 - by, by * 2., by * 2.])
            .collect();
        for (.., a, b, made) in &lines {
            // With more lines than two the table alone says it.
            let Some(v) = made.filter(|_| lines.len() < 3) else { continue };
            let (s, st) = (rupees(v), St(12., 600., gain(t, v)));
            let w = p.width(&s, st) + 10.;
            let spot = [0.5, 0.35, 0.65, 0.2, 0.8].into_iter().find_map(|k| {
                let r = [a.0 + (b.0 - a.0) * k - w / 2., a.1 + (b.1 - a.1) * k - 9., w, 18.];
                let free = r[0] > plot[0]
                    && r[0] + w < plot[0] + plot[2]
                    && !taken
                        .iter()
                        .any(|o| r[0] < o[0] + o[2] && o[0] < r[0] + r[2] && r[1] < o[1] + o[3] && o[1] < r[1] + r[3]);
                free.then_some(r)
            });
            if let Some(r) = spot.filter(|_| (b.0 - a.0).hypot(b.1 - a.1) > w + 12.) {
                p.frame(r, 4., 1., t.head, t.raise);
                p.text(&s, r[0] + 5., r[1], 18., st, Al::L);
                taken.push(r);
            }
        }
        let mut of = trades(m, &trips, &all[i], places[i], ui.one);
        // The badge and the other ends, as far as they are on the chart.
        let seen = || {
            let lines = lines.iter().flat_map(|l| [l.2, l.3]);
            lines.chain((0..all.len()).filter(|i| lit(&all[*i])).map(|i| places[i]))
        };
        let (left, right) = (plot[0], plot[0] + plot[2]);
        let a = seen().fold((f32::MAX, f32::MAX), |a, q| (a.0.min(q.0.clamp(left, right)), a.1.min(q.1)));
        let b = seen().fold((f32::MIN, f32::MIN), |b, q| (b.0.max(q.0.clamp(left, right)), b.1.max(q.1)));
        of.keep = Some([a.0 - 12., a.1 - 12., b.0 - a.0 + 24., b.1 - a.1 + 24.]);
        tip = Some(of);
    });
    if ui.held {
        column(p, t, ui, now, [plot[0] + plot[2], plot[1], SIDE, plot[3]], &y);
    }
    if spot > 0. {
        tag(p, wide, y(spot), &group(spot, 1), t.gold, t.on);
    }
    if let Some(i) = cross.and_then(|c| n.bar_of(c)) {
        let b = &n.bars[i];
        clock(p, t, plot, n.x(i), b.t);
        if let Some(q) = mouse.filter(|q| inside(plot, *q)) {
            p.dashes(plot[0], plot[0] + plot[2], q.1.round(), t.dim.opacity(0.6));
            let v = hi - f64::from((q.1 - plot[1]) / plot[3]) * (hi - lo);
            tag(p, wide, q.1, &group(v, 1), t.raise, t.text);
        }
        let mut x = plot[0] + 16.;
        p.round([x - 6., plot[1] - 1., 322., 20.], 4., t.pane.opacity(0.92));
        for (name, v) in [("O", b.o), ("H", b.h), ("L", b.l), ("C", b.c)] {
            x += p.text(name, x, plot[1], 18., St(13., 400., t.dim), Al::L) + 5.;
            x += p.text(&group(v, 1), x, plot[1], 18., St(13., 600., t.text), Al::L) + 12.;
        }
    }
    tip
}

/// A small table that follows the mouse.
pub struct Tip {
    pub at: (f32, f32),
    /// What it must leave in sight.
    pub keep: Option<Rect>,
    pub title: String,
    /// Names of the columns, if they need any.
    pub head: Vec<&'static str>,
    /// Words, and the money that colours them.
    pub lines: Vec<Vec<(String, Option<f64>)>>,
    pub foot: Vec<(String, String, Option<f64>)>,
}
/// The trades of a badge as a table: each position with where it was opened and closed, and what it made.
fn trades(m: &Model, trips: &[&Pair], k: &Mark, at: (f32, f32), one: bool) -> Tip {
    const MOST: usize = 12;
    let day = time::day(m.events[k.list[0]].fill.time);
    let point = |i: usize| {
        let f = &m.events[i].fill;
        let on = if time::day(f.time) == day { String::new() } else { time::short(time::day(f.time)) + " " };
        (format!("{on}{} at {}", time::hm(f.time), group(f.avg, 2)), None)
    };
    let money = |v: Option<f64>| (v.map_or("\u{2013}".into(), rupees), v);
    let word = |s: &str| (s.to_string(), None);
    let mut lines: Vec<Vec<(String, Option<f64>)>> = Vec::new();
    for t in trips {
        let (e, out) = (&m.events[t.entry.unwrap_or(t.exit)], point(t.exit));
        // On the side it was held.
        let held = t.qty / e.fill.lot * if m.events[t.exit].fill.buy { -1. } else { 1. };
        let into = t.entry.map_or(word("Earlier day"), point);
        lines.push(vec![(e.name(), None), (lots(held), None), into, out, money(t.made)]);
    }
    // What the entries here opened and nothing has closed yet.
    for i in &k.list {
        let e = &m.events[*i];
        let used: f64 = trips.iter().filter(|t| t.exit == *i || t.entry == Some(*i)).map(|t| t.qty).sum();
        let left = e.fill.qty - used;
        if left > 0.5 {
            let n = left / e.fill.lot * e.lots().signum();
            let row = if e.act == Act::Exit {
                vec![(e.name(), None), (lots(-n), None), word("Not recorded"), point(*i), money(None)]
            } else {
                vec![(e.name(), None), (lots(n), None), point(*i), word("Still open"), money(None)]
            };
            lines.push(row);
        }
    }
    if lines.len() > MOST {
        // Too many to name each: every contract once, with its average prices.
        let mut sums: Vec<(String, f64, f64, f64, f64)> = Vec::new();
        for t in trips.iter().filter(|t| t.entry.is_some()) {
            let (a, b) = (&m.events[t.entry.expect("just checked")], &m.events[t.exit].fill);
            let held = t.qty / b.lot * if b.buy { -1. } else { 1. };
            let made = t.made.unwrap_or(0.);
            match sums.iter_mut().find(|s| s.0 == a.name() && s.1.signum() == held.signum()) {
                Some(s) => {
                    *s = (s.0.clone(), s.1 + held, s.2 + a.fill.avg * held.abs(), s.3 + b.avg * held.abs(), s.4 + made);
                }
                None => sums.push((a.name(), held, a.fill.avg * held.abs(), b.avg * held.abs(), made)),
            }
        }
        sums.sort_by(|a, b| a.0.cmp(&b.0));
        let mean = |v: f64, n: f64| (format!("avg {}", group(v / n.abs(), 2)), None);
        // Rows without an entry or an exit on the chart stay as they are.
        lines.retain(|l| l[2].0 == "Earlier day" || l[2].0 == "Not recorded" || l[3].0 == "Still open");
        let whole = sums
            .into_iter()
            .map(|(s, n, a, b, v)| vec![(s, None), (lots(n), None), mean(a, n), mean(b, n), money(Some(v))]);
        lines.splice(0..0, whole);
        if lines.len() > MOST {
            let more = lines.len() + 1 - MOST;
            lines.truncate(MOST - 1);
            lines.push(vec![(format!("and {more} more"), None)]);
        }
    }
    let last = &m.events[k.list[k.list.len() - 1]];
    let mut foot: Vec<(String, String, Option<f64>)> = Vec::new();
    if trips.len() > 1 && trips.iter().all(|t| t.made.is_some()) {
        let sum = trips.iter().filter_map(|t| t.made).sum();
        foot.push(("P&L of these trades".into(), rupees(sum), Some(sum)));
    }
    let spot = last.spot.map_or("not recorded".into(), |v| group(v, 2));
    if let Some(d) = &m.past {
        foot.push((d.on.index.name.into(), spot, None));
        if let Some(s) = d.base.samples.iter().rfind(|s| s.t <= last.fill.time) {
            foot.push(("P&L of the day then".into(), rupees(s.pnl), Some(s.pnl)));
            foot.extend(turn(s, one).map(|v| (format!("Net delta then, {}", unit(one)), points(v, one), None)));
        }
    } else {
        foot.push(("Nifty".into(), spot, None));
        let margin = last.margin.map_or("not recorded".into(), |v| format!("\u{20b9}{}", group(v, 0)));
        foot.push(("Margin in use then".into(), margin, None));
    }
    let (from, to) = (time::hm(m.events[k.list[0]].fill.time), time::hm(last.fill.time));
    let when = if from == to { from } else { format!("{from} to {to}") };
    let count = if k.list.len() == 1 { "1 trade".into() } else { format!("{} trades", k.list.len()) };
    let title = format!("{} {}, {when}, {count}", if k.buy { "Bought" } else { "Sold" }, time::short(day));
    Tip { at, keep: None, title, head: vec!["Position", "Lots", "Entry", "Exit", "P&L"], lines, foot }
}
/// Net delta with all lots, or with every position counted as one.
fn turn(s: &Sample, one: bool) -> Option<f64> {
    if one { s.one } else { Some(s.delta) }
}
pub fn points(v: f64, one: bool) -> String {
    // Nothing held is a plain 0.
    signed(v, usize::from(one && v.abs() >= 0.05))
}
pub fn unit(one: bool) -> &'static str {
    if one { "1 lot" } else { "\u{d7} lots" }
}
/// Each position as a bar at its strike for as long as it was held: green when it made money, thicker with more lots.
#[allow(clippy::too_many_arguments)]
fn stands(
    p: &mut Pen,
    t: &Theme,
    n: &Nifty,
    holds: &[Hold],
    focus: Option<(f64, bool)>,
    moment: Option<i64>,
    mouse: Option<(f32, f32)>,
    lot: f64,
    y: &dyn Fn(f64) -> f32,
) -> Option<Tip> {
    let plot = n.plot;
    let place = |at: i64| {
        let i = n.bar_of(at)?;
        let part = ((at - n.bars[i].t) as f32 / (n.minutes * 60) as f32).min(1.);
        Some(n.x(i) + (part - 0.5) * n.step())
    };
    let most = holds.iter().map(|h| h.most().abs()).fold(1., f64::max);
    // Two bars must fit between two strikes.
    let mut strikes: Vec<f64> = holds.iter().map(|h| h.strike).collect();
    strikes.sort_by(f64::total_cmp);
    let gap = strikes.windows(2).filter(|w| w[1] > w[0]).map(|w| y(w[0]) - y(w[1])).fold(20., f32::min);
    let full = (gap / 2. - 2.).clamp(2., 8.);
    let mut tip = None;
    for h in holds {
        let mine = focus.is_none_or(|f| f == (h.strike, h.call)) && moment.is_none_or(|c| h.at(c));
        let c = if h.made < 0. { t.down } else { t.up };
        let line = y(h.strike);
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for (from, to, units) in &h.steps {
            let (Some(a), Some(b)) = (place(*from), place(*to)) else { continue };
            // Calls stand on the strike and puts hang below it, so the two of a straddle never cover each other.
            let thick = (full * (0.25 + 0.75 * (units.abs() / most) as f32)).round().max(1.);
            let r = [a, if h.call { line - 1. - thick } else { line + 1. }, (b - a).max(2.), thick];
            p.rect(r, c.opacity(if mine { 0.85 } else { 0.22 }));
            (left, right) = (left.min(a), right.max(a + r[2]));
        }
        let zone = [left - 2., if h.call { line - 10. } else { line }, right - left + 4., 10.];
        if let Some(q) = mouse.filter(|q| left < right && inside(plot, *q) && inside(zone, *q)) {
            let kind = if h.call { "CE" } else { "PE" };
            let words = if h.trades == 1 { "1 trade".into() } else { format!("{} trades", h.trades) };
            tip = Some(Tip {
                at: q,
                keep: None,
                title: format!("{} to {}", time::hms(h.from()), time::hms(h.to())),
                head: Vec::new(),
                lines: vec![vec![
                    (format!("{} {kind}", group(h.strike, 0)), None),
                    (lots(h.most() / lot), None),
                    (words, None),
                ]],
                foot: vec![("P&L of this position".into(), rupees(h.made), Some(h.made))],
            });
        }
    }
    tip
}

/// One line of the column: strike, call or put, lots, money.
type Line = (f64, Option<bool>, f64, Option<f64>);

/// What stands at the moment on show, each beside its strike; with nothing open, what each strike made.
fn column(p: &mut Pen, t: &Theme, ui: &Ui, now: &Model, r: Rect, y: &dyn Fn(f64) -> f32) {
    p.rect(r, t.pane);
    p.rect([r[0], r[1], 1., r[3]], t.line);
    let mine = || now.positions.iter().filter(|a| a.under == UNDER && matches!(a.kind, Kind::Call | Kind::Put));
    let mut list: Vec<Line> = mine()
        .filter(|a| a.net() != 0.)
        .map(|a| (a.strike, Some(a.kind == Kind::Call), a.lots(), now.pnl(a).map(|v| v - a.booked())))
        .collect();
    let clock = now.past.as_ref().filter(|_| ui.cross.is_some()).map(|d| time::hm(now.now().min(d.end)));
    let title = match &clock {
        Some(c) if list.is_empty() => format!("Nothing held at {c}"),
        Some(c) => format!("Held at {c}"),
        None if list.is_empty() => "P&L by strike".into(),
        None => "Held now".into(),
    };
    p.text(&title, r[0] + 12., r[1], 18., St(12.5, 400., t.dim), Al::L);
    if !list.is_empty() {
        // Of what is held only; the list of positions counts the earlier trades of the day as well.
        p.text("Open P&L", r[0] + r[2] - 6., r[1], 18., St(12.5, 400., t.dim), Al::R);
    }
    if list.is_empty() {
        if clock.is_some() {
            return;
        }
        for a in mine() {
            let v = now.pnl(a).unwrap_or(0.);
            match list.iter_mut().find(|l| l.0 == a.strike) {
                Some(l) => l.3 = l.3.map(|s| s + v),
                None => list.push((a.strike, None, 0., Some(v))),
            }
        }
    }
    // Where not all fit, those with the most money in them.
    let (first, last) = (r[1] + 20., r[1] + r[3]);
    let high = ((last - first) / list.len().max(1) as f32).clamp(14., 20.);
    let fit = ((last - first) / high + 0.01) as usize;
    let rest = if list.len() > fit { list.len() + 1 - fit } else { 0 };
    let last = if rest > 0 {
        list.sort_by(|a, b| b.3.unwrap_or(0.).abs().total_cmp(&a.3.unwrap_or(0.).abs()));
        list.truncate(fit.saturating_sub(1));
        p.text(&format!("and {rest} more"), r[0] + 12., last - high, high, St(11.5, 400., t.dim), Al::L);
        last - high
    } else {
        last
    };
    // From the top down, calls before puts; each as near to its strike as the others allow.
    list.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut tops: Vec<f32> = Vec::new();
    for l in &list {
        let own = y(l.0) - high / 2. + l.1.map_or(0., |c| if c { -high / 2. } else { high / 2. });
        tops.push(own.round().max(tops.last().map_or(first, |v| v + high)));
    }
    let mut end = last;
    for v in tops.iter_mut().rev() {
        *v = v.min(end - high);
        end = *v;
    }
    for ((strike, kind, n, v), top) in list.iter().zip(&tops) {
        let (at, mid) = (y(*strike), top + high / 2.);
        if at > r[1] && at < last {
            p.line([(r[0] + 1., at), (r[0] + 9., mid)].into_iter().map(Some), 1., t.dim);
        }
        let faint = ui.focus.is_some_and(|f| f.0 != *strike || kind.is_some_and(|c| c != f.1));
        let ink = |c: gpui::Hsla| if faint { c.opacity(0.35) } else { c };
        let st = |c, bold| St(if high < 17. { 11.5 } else { 13. }, bold, c);
        let mut x = r[0] + 12.;
        let mut name = group(*strike, 0);
        if let Some(call) = kind {
            p.round([x, mid - (high - 3.) / 2., 30., high - 3.], 3.5, ink(if *n < 0. { t.down } else { t.up }));
            p.text(&lots(*n), x + 15., *top, high, st(t.on, 600.), Al::C);
            x += 36.;
            name += if *call { " CE" } else { " PE" };
        }
        p.text(&name, x, *top, high, st(ink(t.text), 500.), Al::L);
        let s = v.map_or("\u{2013}".into(), rupees);
        p.text(&s, r[0] + r[2] - 6., *top, high, st(ink(v.map_or(t.dim, |v| gain(t, v))), 600.), Al::R);
    }
}

pub fn delta(p: &mut Pen, t: &Theme, ui: &mut Ui, m: &Model, sum: &Totals, r: Rect, d: &Delta) {
    card(p, t, r);
    let list = [("Delta", false), ("P&L", true)].map(|(s, on)| (s, String::new(), ui.money == on, Hit::Money(on)));
    let mut x = r[0] + tabs(p, t, ui, r, &list);
    if !ui.money {
        let list = [false, true].map(|one| (unit(!one), ui.one != one, Hit::One(!one)));
        x += 12. + tray(p, t, ui, x + 12., r[1] + 5., &list);
    }
    let (what, money) = (if ui.money { "All positions today" } else { "\u{20b9} per Nifty point" }, ui.money);
    let what = if m.past.is_some() { "Estimated between trades" } else { what };
    if x + 200. < r[0] + r[2] {
        p.text(what, r[0] + r[2] - 16., r[1], HEAD, St(13., 400., t.dim), Al::R);
    }
    let (plot, one) = (d.plot, ui.one);
    let value = |s: &Sample| if money { s.pnl } else { turn(s, one).unwrap_or(0.) };
    let show = |v: f64| if money { rupees(v) } else { points(v, one) };
    let day = m.session();
    // The line ends in the live numbers, the same as on top of the screen.
    let live = Sample { t: m.now(), delta: sum.delta, one: Some(sum.one), pnl: sum.pnl };
    let go_on = |s: &Sample| sum.missing == 0 && (0..60).contains(&(live.t - s.t));
    let live = m.samples.last().filter(|s| go_on(s)).map(|_| &live);
    let seen: Vec<_> =
        m.samples.iter().chain(live).filter(|s| time::day(s.t) == day && (money || turn(s, one).is_some())).collect();
    let held = ui.cross.filter(|c| time::day(*c) == day).map(|c| d.x(c));
    for h in 10..=15 {
        let at = day * DAY + h * 3600;
        let x = d.x(at);
        p.rect([x.round(), plot[1], 1., plot[3]], t.hair);
        if (plot[2] > 330. || h % 2 == 0) && clear(plot, held, x) {
            p.text(&time::hm(at), x, plot[1] + plot[3], FOOT, St(12.5, 400., t.dim), Al::C);
        }
    }
    let Some(last) = seen.last() else {
        let s = "Starts when the market opens";
        p.text(s, plot[0] + plot[2] / 2., plot[1], plot[3], St(14., 400., t.dim), Al::C);
        return;
    };
    let lo = seen.iter().map(|s| value(s)).fold(0., f64::min);
    let hi = seen.iter().map(|s| value(s)).fold(0., f64::max);
    let room = ((hi - lo) * 0.1).max(if money { 100. } else { 5. });
    let (lo, hi) = (lo - room, hi + room);
    let y = |v: f64| plot[1] + ((hi - v) / (hi - lo)) as f32 * plot[3];
    grid(p, t, plot, lo, hi, value(last), true);
    p.rect([plot[0], y(0.).round(), plot[2], 1.], t.dim.opacity(0.8));

    // At most one point per pixel; the line breaks where nothing was recorded.
    let mut parts: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut before = i64::MIN / 2;
    let mut column = i32::MIN;
    for s in &seen {
        let (x, v) = (d.x(s.t), y(value(s)));
        if s.t - before > 150 {
            parts.push(Vec::new());
            column = i32::MIN;
        }
        before = s.t;
        let part = parts.last_mut().expect("one was just added");
        if x as i32 == column {
            *part.last_mut().expect("the column has a point") = (x, v);
        } else {
            part.push((x, v));
            column = x as i32;
        }
    }
    p.clip(plot, |p| {
        let zero = y(0.);
        // Profit green above zero and red below; delta is one gold line.
        let halves: &[(Rect, gpui::Hsla)] = if money {
            &[
                ([plot[0], plot[1], plot[2], zero - plot[1]], t.up),
                ([plot[0], zero, plot[2], plot[1] + plot[3] - zero], t.down),
            ]
        } else {
            &[(plot, t.gold)]
        };
        for (side, c) in halves {
            p.clip(*side, |p| {
                for part in &parts {
                    p.area(part, zero, c.opacity(0.14));
                    p.line(part.iter().copied().map(Some), 2.2, *c);
                }
            });
        }
        // When trades were made, to see what moved it.
        for e in m.events.iter().filter(|e| time::day(e.fill.time) == day) {
            let (x, c) = (d.x(e.fill.time).round(), if e.fill.buy { t.up } else { t.down });
            p.rect([x - 1., plot[1] + plot[3] - 9., 2., 9.], c);
        }
    });
    p.dot(d.x(last.t), y(value(last)), 6., t.pane);
    let c = if money { gain(t, value(last)) } else { t.gold };
    p.dot(d.x(last.t), y(value(last)), 4., c);
    tag(p, plot, y(value(last)), &show(value(last)), c, t.on);

    if let Some(at) = ui.cross.filter(|c| time::day(*c) == day) {
        let i = seen.partition_point(|s| s.t < at).min(seen.len() - 1);
        let s = seen[i];
        let x = d.x(at.clamp(d.open, d.open + CLOSE - OPEN));
        p.rect([x.round(), plot[1], 1., plot[3]], t.dim.opacity(0.6));
        clock(p, t, plot, x, at);
        if (s.t - at).abs() <= 150 {
            p.dot(x, y(value(s)), 5.5, t.pane);
            p.dot(x, y(value(s)), 3.5, t.text);
            let (a, b) = (
                format!("Delta {}", turn(s, one).map_or("\u{2013}".into(), |v| points(v, one))),
                format!("P&L {}", rupees(s.pnl)),
            );
            let st = St(13., 600., t.text);
            let w = p.width(&a, st).max(p.width(&b, st)) + 16.;
            let left = if x + w + 12. > plot[0] + plot[2] { x - w - 8. } else { x + 8. };
            p.frame([left, plot[1] + 4., w, 40.], 6., 1., t.head, t.raise);
            p.text(&a, left + 8., plot[1] + 6., 18., st, Al::L);
            p.text(&b, left + 8., plot[1] + 24., 18., st, Al::L);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longer_bars_begin_at_the_open() {
        let c = |i: i64, v: f64| Candle { t: 100 * DAY + OPEN + i * 60, o: v, h: v + 1., l: v - 1., c: v };
        let b = bars(&(0..7).map(|i| c(i, i as f64)).collect::<Vec<_>>(), 5);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].o, b[0].h, b[0].l, b[0].c), (0., 5., -1., 4.));
        assert_eq!(b[1].t, 100 * DAY + OPEN + 300);
    }
    #[test]
    fn near_trades_share_a_badge() {
        use crate::model::Fill;
        let day = 100 * DAY + OPEN;
        let bars: Vec<_> = (0..20).map(|i| Candle { t: day + i * 180, o: 1., h: 2., l: 0., c: 1. }).collect();
        let event = |i: i64, buy: bool, act: Act| Event {
            fill: Fill { under: UNDER.into(), buy, qty: 65., lot: 65., time: day + i * 180 + 5, ..Default::default() },
            act,
            spot: None,
            margin: None,
            made: None,
        };
        let m = Model {
            events: vec![
                event(1, false, Act::Entry),
                event(2, true, Act::Exit),
                event(3, false, Act::Exit),
                event(4, false, Act::Entry),
                event(4, true, Act::Entry),
            ],
            ..Default::default()
        };
        let n = Nifty { plot: [0., 0., 200., 100.], bars, span: Span { count: 20., past: 0. }, minutes: 3 };
        let of =
            |apart: f32| marks(&n, &m, apart).into_iter().map(|k| (k.buy, k.entry, k.bar, k.list)).collect::<Vec<_>>();
        // Far out, sells and buys within two bars of the first of their side go together.
        assert_eq!(of(2.4), [(false, true, 1, vec![0, 2]), (true, true, 2, vec![1, 4]), (false, true, 4, vec![3])]);
        // Close up, every bar has its own.
        assert_eq!(of(0.8).len(), 5);
    }
    #[test]
    fn round_steps() {
        assert_eq!((step(230., 5.), step(18., 4.), step(100_000., 5.)), (50., 5., 20_000.));
    }
}
