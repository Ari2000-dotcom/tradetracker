//! Everything the screen shows. Filled by the Kotak engine or by the demo; the screen only reads it.
use crate::{
    draw::group,
    greeks,
    past::{Past, Sheet, add},
    time,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    Call,
    Put,
    Future,
    #[default]
    Other,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Quote {
    pub ltp: f64,
    pub bid: f64,
    pub ask: f64,
    pub oi: f64,
}
impl Quote {
    /// Middle of bid and ask when both stand and are close, else the last price.
    pub fn fair(&self) -> f64 {
        if self.bid > 0. && self.ask >= self.bid && self.ask - self.bid < 0.1 * self.ask.max(5.) {
            (self.bid + self.ask) / 2.
        } else {
            self.ltp
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Candle {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
}

/// One strike; the names are "nse_fo|token", the key of the quotes.
#[derive(Clone, Default, Debug)]
pub struct Row {
    pub strike: f64,
    pub key: [Option<String>; 2],
}

#[derive(Clone, Default, Debug)]
pub struct Position {
    pub key: String,
    /// Trading symbol, the link to orders and trades.
    pub symbol: String,
    pub under: String,
    pub strike: f64,
    pub kind: Kind,
    pub expiry: i64,
    pub lot: f64,
    pub product: String,
    /// Quantity brought in from earlier days.
    pub carried: f64,
    /// What that cost on average.
    pub carried_avg: f64,
    /// Average of what stands now, when every trade is known. Else the average of all trades of its side, as Kotak has it.
    pub open_avg: Option<f64>,
    pub buy_qty: f64,
    pub sell_qty: f64,
    pub buy_amt: f64,
    pub sell_amt: f64,
    /// Price multiplier of the contract.
    pub factor: f64,
    /// False for shares brought in from earlier days: Kotak gives no cost with the position.
    pub cost_known: bool,
    pub precision: usize,
}
impl Position {
    pub fn net(&self) -> f64 {
        self.buy_qty - self.sell_qty
    }
    pub fn lots(&self) -> f64 {
        self.net() / self.lot
    }
    /// The units of a single lot, on the side that is held.
    pub fn one_lot(&self) -> f64 {
        if self.net() == 0. { 0. } else { self.lot.copysign(self.net()) }
    }
    pub fn avg(&self) -> Option<f64> {
        if let Some(a) = self.open_avg.filter(|_| self.net() != 0.) {
            return Some(a);
        }
        let (q, a) = match self.net() {
            n if n > 0. => (self.buy_qty, self.buy_amt),
            n if n < 0. => (self.sell_qty, self.sell_amt),
            _ => return None,
        };
        self.cost_known.then_some(a / (q * self.factor))
    }
    /// Kotak's own formula: (sell amount - buy amount) + net quantity * last price * factor.
    pub fn pnl(&self, ltp: Option<f64>) -> Option<f64> {
        if !self.cost_known {
            return None;
        }
        let done = self.sell_amt - self.buy_amt;
        if self.net() == 0. { Some(done) } else { Some(done + self.net() * ltp? * self.factor) }
    }
    /// The part already booked: what was both bought and sold.
    pub fn booked(&self) -> f64 {
        if let Some(a) = self.open_avg {
            return self.sell_amt - self.buy_amt + self.net() * a * self.factor;
        }
        let q = self.buy_qty.min(self.sell_qty);
        if q == 0. || !self.cost_known {
            return 0.;
        }
        q * (self.sell_amt / self.sell_qty - self.buy_amt / self.buy_qty)
    }
    pub fn name(&self) -> String {
        name(&self.under, self.strike, self.kind, &self.symbol)
    }
}
pub fn name(under: &str, strike: f64, kind: Kind, symbol: &str) -> String {
    let pre = if under == UNDER { String::new() } else { format!("{under} ") };
    match kind {
        Kind::Call => format!("{pre}{} CE", strike_text(strike)),
        Kind::Put => format!("{pre}{} PE", strike_text(strike)),
        Kind::Future => format!("{under} FUT"),
        Kind::Other => symbol.to_string(),
    }
}
/// 26,100, or 102.5 for the few with a part.
fn strike_text(k: f64) -> String {
    group(k, usize::from(k.fract() != 0.))
}
/// The index this desk is about.
pub const UNDER: &str = "NIFTY";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Open,
    Filled,
    Cancelled,
    Rejected,
}
impl Phase {
    pub fn of(s: &str) -> Self {
        let s = s.to_ascii_lowercase();
        if s.contains("reject") {
            Self::Rejected
        } else if s.contains("cancelled") || s.contains("canceled") {
            Self::Cancelled
        } else if s.contains("complete") || s.contains("traded") {
            Self::Filled
        } else {
            Self::Open
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Order {
    pub id: String,
    pub symbol: String,
    pub under: String,
    pub strike: f64,
    pub kind: Kind,
    pub expiry: i64,
    pub lot: f64,
    pub buy: bool,
    pub qty: f64,
    pub filled: f64,
    pub price: f64,
    pub avg: f64,
    pub phase: Phase,
    /// Kotak's own words, and the reason when rejected.
    pub words: String,
    pub reason: String,
    pub time: i64,
}
impl Order {
    pub fn name(&self) -> String {
        name(&self.under, self.strike, self.kind, &self.symbol)
    }
}

/// What one order has traded so far.
#[derive(Clone, Default, Debug)]
pub struct Fill {
    pub id: String,
    pub symbol: String,
    pub under: String,
    pub strike: f64,
    pub kind: Kind,
    pub expiry: i64,
    pub lot: f64,
    pub buy: bool,
    pub qty: f64,
    pub avg: f64,
    pub time: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Entry,
    Exit,
    /// Closes the position and opens the other side with the rest.
    Reverse,
}

/// A recorded entry or exit.
#[derive(Clone, Debug)]
pub struct Event {
    pub fill: Fill,
    pub act: Act,
    /// Nifty at that moment.
    pub spot: Option<f64>,
    /// Total margin in use right after it. None when this app was not running then.
    pub margin: Option<f64>,
    /// What an exit booked; known for days read from a sheet.
    pub made: Option<f64>,
}
impl Event {
    pub fn lots(&self) -> f64 {
        let q = self.fill.qty / self.fill.lot;
        if self.fill.buy { q } else { -q }
    }
    pub fn name(&self) -> String {
        name(&self.fill.under, self.fill.strike, self.fill.kind, &self.fill.symbol)
    }
}

/// Units that one trade opened and a later one closed. Trades are places in the list of events.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pair {
    /// None: brought in from an earlier day.
    pub entry: Option<usize>,
    pub exit: usize,
    pub qty: f64,
    /// None when the price of the entry is not known.
    pub made: Option<f64>,
}

/// One stretch of holding a contract: from nothing to nothing again.
#[derive(Clone, Debug)]
pub struct Hold {
    pub strike: f64,
    pub call: bool,
    /// From, to, units (minus is sold): a new step after each trade.
    pub steps: Vec<(i64, i64, f64)>,
    /// With what is still open at its price now.
    pub made: f64,
    pub trades: usize,
}
impl Hold {
    pub fn from(&self) -> i64 {
        self.steps.first().map_or(0, |s| s.0)
    }
    pub fn to(&self) -> i64 {
        self.steps.last().map_or(0, |s| s.1)
    }
    pub fn at(&self, t: i64) -> bool {
        self.from() <= t && t < self.to()
    }
    /// The most units at one time.
    pub fn most(&self) -> f64 {
        self.steps.iter().map(|s| s.2).fold(0., |a, b| if b.abs() > a.abs() { b } else { a })
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Funds {
    pub free: f64,
    pub used: f64,
    /// When Kotak gave these.
    pub at: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub t: i64,
    pub delta: f64,
    /// Delta with every position counted as one lot. None in records from before this was kept.
    pub one: Option<f64>,
    pub pnl: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Link {
    #[default]
    Off,
    Trying,
    On,
    Failed,
}

#[derive(Clone, Default)]
pub struct Model {
    pub demo: bool,
    /// Demo only: its clock runs ahead of or behind the real one.
    pub shift: i64,
    /// Login, prices, orders.
    pub links: [Link; 3],
    /// One line for the user when something needs attention.
    pub note: String,
    pub spot: f64,
    pub prev_close: f64,
    /// One-minute candles, oldest first.
    pub candles: Vec<Candle>,
    pub expiries: Vec<i64>,
    pub expiry: i64,
    pub rows: Vec<Row>,
    pub quotes: HashMap<String, Quote>,
    pub positions: Vec<Position>,
    pub orders: Vec<Order>,
    pub events: Vec<Event>,
    pub samples: Vec<Sample>,
    pub funds: Option<Funds>,
    /// The orders sheet opened last, and the day of it on show in place of the live one.
    pub sheet: Option<Arc<Sheet>>,
    pub past: Option<Arc<Past>>,
}

/// Greeks of the chosen expiry, for one drawing.
pub struct Greeks {
    pub forward: f64,
    pub atm: f64,
    /// Implied volatility at the money, a year.
    pub iv: Option<f64>,
    /// Call and put at the money together.
    pub straddle: Option<f64>,
    /// Same order as the rows: call, put.
    pub delta: Vec<[Option<f64>; 2]>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Totals {
    pub pnl: f64,
    pub booked: f64,
    pub delta: f64,
    /// Delta with every position counted as one lot.
    pub one: f64,
    /// Open positions still waiting for a price; the totals leave them out.
    pub missing: usize,
    /// Shares from earlier days, whose cost Kotak does not send; left out as well.
    pub unknown: usize,
}

impl Model {
    /// What the screen is about: the past day on show, else the live desk.
    pub fn shown(&self) -> Cow<'_, Model> {
        let Some(d) = &self.past else { return Cow::Borrowed(self) };
        Cow::Owned(Model {
            shift: d.end - time::now(),
            past: self.past.clone(),
            sheet: self.sheet.clone(),
            ..d.base.clone()
        })
    }
    pub fn now(&self) -> i64 {
        time::now() + self.shift
    }
    /// The day on the charts: the last one with candles, else today.
    pub fn session(&self) -> i64 {
        self.candles.last().map_or_else(|| time::day(self.now()), |c| time::day(c.t))
    }
    pub fn quote(&self, key: &str) -> Option<&Quote> {
        self.quotes.get(key).filter(|q| q.ltp > 0.)
    }
    fn years(&self, expiry: i64) -> f64 {
        // While the market is closed the prices are those of the last close, so time counts from there.
        let at = self.now().min(self.session() * time::DAY + time::CLOSE);
        ((expiry * time::DAY + time::CLOSE - at).max(60)) as f64 / (365. * 86400.)
    }
    /// Without a chain of that expiry: carry of 6.5% a year.
    fn rough_forward(&self, expiry: i64) -> f64 {
        self.spot * (0.065 * self.years(expiry)).exp()
    }

    pub fn greeks(&self) -> Greeks {
        let t = self.years(self.expiry);
        let near = |f: f64| {
            self.rows
                .iter()
                .min_by(|a, b| (a.strike - f).abs().total_cmp(&(b.strike - f).abs()))
                .map_or(0., |r| r.strike)
        };
        let pair = |r: &Row| {
            let q = |i: usize| r.key[i].as_ref().and_then(|k| self.quote(k)).map(Quote::fair);
            Some((q(0)?, q(1)?))
        };
        // Put-call parity at the strike nearest to the index.
        let at = near(self.spot);
        let forward = self
            .rows
            .iter()
            .find(|r| r.strike == at)
            .and_then(pair)
            .map(|(c, p)| at + c - p)
            .filter(|f| self.spot <= 0. || (f / self.spot - 1.).abs() < 0.03)
            .unwrap_or_else(|| self.rough_forward(self.expiry));
        let delta = self
            .rows
            .iter()
            .map(|r| std::array::from_fn(|i| self.option_delta(r.key[i].as_deref()?, forward, r.strike, t, i == 0)))
            .collect();
        let atm = near(forward);
        let both = self.rows.iter().find(|r| r.strike == atm).and_then(pair);
        let iv = both.and_then(|(c, p)| {
            let call = atm >= forward;
            greeks::iv(if call { c } else { p }, forward, atm, t, call)
        });
        Greeks { forward, atm, iv, straddle: both.map(|(c, p)| c + p), delta }
    }
    fn option_delta(&self, key: &str, f: f64, k: f64, t: f64, call: bool) -> Option<f64> {
        if f <= 0. {
            return None;
        }
        let p = self.quote(key)?.fair();
        match greeks::iv(p, f, k, t, call) {
            Some(v) => Some(greeks::delta(f, k, t, v, call)),
            // No time value left in the price: all or nothing.
            None => {
                let inside = if call { f > k } else { f < k };
                Some(if inside { if call { 1. } else { -1. } } else { 0. })
            }
        }
    }
    /// Delta of one unit of a Nifty position.
    pub fn unit_delta(&self, p: &Position, g: &Greeks) -> Option<f64> {
        if p.under != UNDER {
            return None;
        }
        let f = if p.expiry == self.expiry { g.forward } else { self.rough_forward(p.expiry) };
        match p.kind {
            Kind::Future => Some(1.),
            Kind::Call | Kind::Put => {
                self.option_delta(&p.key, f, p.strike, self.years(p.expiry), p.kind == Kind::Call)
            }
            Kind::Other => None,
        }
    }
    pub fn pnl(&self, p: &Position) -> Option<f64> {
        p.pnl(self.quote(&p.key).map(|q| q.ltp))
    }
    pub fn totals(&self, g: &Greeks) -> Totals {
        let mut t = Totals::default();
        for p in &self.positions {
            t.booked += p.booked();
            match self.pnl(p) {
                Some(v) => t.pnl += v,
                None if p.cost_known => t.missing += 1,
                None => t.unknown += 1,
            }
            if p.net() != 0. {
                let d = self.unit_delta(p, g).unwrap_or(0.) * p.factor;
                t.delta += d * p.net();
                t.one += d * p.one_lot();
            }
        }
        t
    }
    /// My net lots at a strike of the chosen expiry, and whether anything stands there.
    pub fn lots_at(&self, strike: f64, call: bool) -> Option<f64> {
        let kind = if call { Kind::Call } else { Kind::Put };
        let mut any = false;
        let sum = self
            .positions
            .iter()
            .filter(|p| p.under == UNDER && p.expiry == self.expiry && p.kind == kind && p.strike == strike)
            .filter(|p| p.net() != 0.)
            .map(|p| {
                any = true;
                p.lots()
            })
            .sum();
        any.then_some(sum)
    }

    /// Every stretch of the day in which an option of the index was held, oldest first.
    pub fn holds(&self) -> Vec<Hold> {
        let day = self.session() * time::DAY;
        let end = self.now().clamp(day + time::OPEN, day + time::CLOSE);
        // Of each contract: units, their average, and the stretch that runs.
        let mut held: HashMap<&str, ((f64, f64), Option<usize>)> = HashMap::new();
        let mut out: Vec<Hold> = Vec::new();
        let new = |strike, kind| Hold { strike, call: kind == Kind::Call, steps: Vec::new(), made: 0., trades: 0 };
        let option = |under: &str, kind| under == UNDER && matches!(kind, Kind::Call | Kind::Put);
        for p in self.positions.iter().filter(|p| p.carried != 0. && option(&p.under, p.kind)) {
            let mut h = new(p.strike, p.kind);
            h.steps.push((day + time::OPEN, end, p.carried));
            out.push(h);
            held.insert(&p.symbol, ((p.carried, p.carried_avg), Some(out.len() - 1)));
        }
        for f in self.events.iter().map(|e| &e.fill) {
            if time::day(f.time) != self.session() || !option(&f.under, f.kind) {
                continue;
            }
            let (now, run) = held.entry(&f.symbol).or_default();
            let (next, made) = add(*now, if f.buy { f.qty } else { -f.qty }, f.avg);
            if let Some(h) = run.map(|i| &mut out[i]) {
                h.made += made;
                h.trades += 1;
                h.steps.last_mut().expect("begins with one").1 = f.time;
            }
            // Closed, or turned to the other side.
            if next.0 == 0. || now.0 != 0. && next.0.signum() != now.0.signum() {
                *run = None;
            }
            if next.0 != 0. {
                let i = *run.get_or_insert_with(|| {
                    out.push(new(f.strike, f.kind));
                    out.last_mut().expect("just added").trades = 1;
                    out.len() - 1
                });
                out[i].steps.push((f.time, end.max(f.time), next.0));
            }
            *now = next;
        }
        for p in &self.positions {
            if let Some(((net, avg), Some(i))) = held.get(p.symbol.as_str())
                && let Some(q) = self.quote(&p.key)
            {
                out[*i].made += net * (q.ltp - avg) * p.factor;
            }
        }
        out
    }

    /// Which entry each exit closed: the lots opened first are closed first.
    pub fn pairs(&self) -> Vec<Pair> {
        // Of each contract, what is open: the entry, its price, its units (minus is sold).
        type Open = VecDeque<(Option<usize>, Option<f64>, f64)>;
        let mut held: HashMap<(&str, i64), Open> = HashMap::new();
        let mut out = Vec::new();
        let today = self.session();
        let carried = |f: &Fill| {
            let mut p = self.positions.iter().filter(|p| p.symbol == f.symbol && p.expiry == f.expiry);
            p.find(|p| p.carried != 0.).map(|p| (p.carried, p.carried_avg))
        };
        let mut begun: HashSet<(&str, i64)> = HashSet::new();
        for (i, e) in self.events.iter().enumerate() {
            let f = &e.fill;
            let key = (f.symbol.as_str(), f.expiry);
            let open = held.entry(key).or_default();
            if time::day(f.time) == today && begun.insert(key) {
                // The trades kept from earlier days count only when they lead to what Kotak says was brought in.
                let (units, avg) = carried(f).unwrap_or_default();
                if (open.iter().map(|o| o.2).sum::<f64>() - units).abs() > 0.5 {
                    open.clear();
                    if units != 0. {
                        open.push_back((None, (avg > 0.).then_some(avg), units));
                    }
                }
            }
            let mut left = if f.buy { f.qty } else { -f.qty };
            while left != 0. {
                let Some(o) = open.front_mut().filter(|o| o.2.signum() != left.signum()) else { break };
                let qty = o.2.abs().min(left.abs());
                let made = o.1.map(|p| (f.avg - p) * qty * o.2.signum());
                out.push(Pair { entry: o.0, exit: i, qty, made });
                o.2 += qty * left.signum();
                left -= qty * left.signum();
                if o.2 == 0. {
                    open.pop_front();
                }
            }
            // The rest opens; but an exit of something never seen opened opens nothing.
            if left != 0. && e.act != Act::Exit {
                open.push_back((Some(i), Some(f.avg), left));
            }
        }
        out
    }

    /// Nifty at a time, from the one-minute candles.
    pub fn spot_at(&self, t: i64) -> Option<f64> {
        let i = self.candles.partition_point(|c| c.t <= t).checked_sub(1)?;
        let c = &self.candles[i];
        // Up to a minute after the candle ends, or anything after the close of that day.
        (t - c.t < 120 || time::day(c.t) == time::day(t) && t.rem_euclid(time::DAY) >= time::CLOSE).then_some(c.c)
    }

    /// The price of the index has moved.
    pub fn tick(&mut self, spot: f64) {
        if spot <= 0. {
            return;
        }
        self.spot = spot;
        let now = self.now();
        let s = now.rem_euclid(time::DAY);
        if !(time::OPEN..time::CLOSE).contains(&s) || time::weekday(time::day(now)) > 4 && !self.demo {
            return;
        }
        let t = now - now.rem_euclid(60);
        match self.candles.last_mut() {
            Some(c) if c.t == t => {
                c.h = c.h.max(spot);
                c.l = c.l.min(spot);
                c.c = spot;
            }
            Some(c) if c.t > t => {}
            _ => self.candles.push(Candle { t, o: spot, h: spot, l: spot, c: spot }),
        }
    }

    /// Turns today's fills into entries and exits. What was recorded live (index price, margin) is kept.
    /// Returns the events that are new or have grown.
    pub fn record(&mut self, mut fills: Vec<Fill>) -> Vec<Event> {
        fills.retain(|f| f.qty > 0.);
        fills.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.id.cmp(&b.id)));
        let mut held: HashMap<String, f64> = HashMap::new();
        for p in &self.positions {
            *held.entry(p.symbol.clone()).or_default() += p.carried;
        }
        let now = self.now();
        let mut fresh = Vec::new();
        for f in fills {
            let before = held.entry(f.symbol.clone()).or_default();
            let by = if f.buy { f.qty } else { -f.qty };
            let act = if *before == 0. || before.signum() == by.signum() {
                Act::Entry
            } else if by.abs() <= before.abs() {
                Act::Exit
            } else {
                Act::Reverse
            };
            *before += by;
            let old = self.events.iter().position(|e| e.fill.id == f.id);
            let grown = old.is_none_or(|i| self.events[i].fill.qty != f.qty);
            let live = (now - f.time).abs() <= 20;
            let spot = old
                .and_then(|i| self.events[i].spot)
                .or_else(|| (live && self.spot > 0.).then_some(self.spot))
                .or_else(|| self.spot_at(f.time));
            // Margin counts only when Kotak gave it after this fill and soon enough.
            let measured = self.funds.filter(|m| m.at >= f.time - 2 && m.at - f.time <= 60).map(|m| m.used);
            let kept = old.and_then(|i| self.events[i].margin);
            let margin = if grown { measured.or(kept) } else { kept.or(measured) };
            let changed = grown || old.is_some_and(|i| self.events[i].margin != margin || self.events[i].spot != spot);
            let e = Event { fill: f, act, spot, margin, made: None };
            if changed {
                fresh.push(e.clone());
            }
            match old {
                Some(i) => self.events[i] = e,
                None => self.events.push(e),
            }
        }
        self.events.sort_by_key(|e| e.fill.time);
        fresh
    }

    /// Takes one point for the delta and P&L chart; None while there is nothing true to record.
    pub fn sample(&mut self) -> Option<Sample> {
        let now = self.now();
        let s = now.rem_euclid(time::DAY);
        if self.spot <= 0. || !(time::OPEN..=time::CLOSE).contains(&s) || time::day(now) != self.session() {
            return None;
        }
        let t = self.totals(&self.greeks());
        if t.missing > 0 {
            return None;
        }
        let v = Sample { t: now, delta: t.delta, one: Some(t.one), pnl: t.pnl };
        self.samples.push(v);
        Some(v)
    }
    pub fn count(&self, p: Phase) -> usize {
        self.orders.iter().filter(|o| o.phase == p).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fill(id: &str, buy: bool, qty: f64, time: i64) -> Fill {
        Fill { id: id.into(), symbol: "A".into(), buy, qty, avg: 10., time, lot: 65., ..Default::default() }
    }
    fn acts(m: &Model) -> Vec<Act> {
        m.events.iter().map(|e| e.act).collect()
    }
    #[test]
    fn entries_and_exits() {
        let mut m = Model::default();
        // Given out of order: sold 2, sold 1 more, bought back 1, bought back 4 (closes 2, opens 2).
        let f = vec![
            fill("4", true, 260., 40),
            fill("1", false, 130., 10),
            fill("3", true, 65., 30),
            fill("2", false, 65., 20),
        ];
        assert_eq!(m.record(f.clone()).len(), 4);
        assert_eq!(acts(&m), [Act::Entry, Act::Entry, Act::Exit, Act::Reverse]);
        assert_eq!(m.events[0].lots(), -2.);
        // The same trade book again adds nothing.
        assert!(m.record(f).is_empty());
        assert_eq!(m.events.len(), 4);
    }
    #[test]
    fn carried_position_is_an_exit() {
        let p = Position { symbol: "A".into(), carried: -130., lot: 65., ..Default::default() };
        let mut m = Model { positions: vec![p], ..Default::default() };
        m.record(vec![fill("1", true, 130., 10)]);
        assert_eq!(acts(&m), [Act::Exit]);
    }
    #[test]
    fn margin_and_spot_stay_as_recorded() {
        let mut m = Model { spot: 26000., ..Default::default() };
        let now = m.now();
        m.funds = Some(Funds { free: 1., used: 500., at: now });
        m.record(vec![fill("1", false, 65., now)]);
        assert_eq!((m.events[0].spot, m.events[0].margin), (Some(26000.), Some(500.)));
        m.spot = 26100.;
        m.funds = Some(Funds { free: 1., used: 900., at: now + 5 });
        assert!(m.record(vec![fill("1", false, 65., now)]).is_empty());
        assert_eq!((m.events[0].spot, m.events[0].margin), (Some(26000.), Some(500.)));
        // An old trade seen for the first time: no margin is made up.
        m.record(vec![fill("1", false, 65., now), fill("0", false, 65., now - 4000)]);
        assert_eq!((m.events[0].spot, m.events[0].margin), (None, None));
    }
    #[test]
    fn pnl_adds_up() {
        // Sold 130 at 100, bought back 65 at 60, last price 80.
        let p = Position {
            lot: 65.,
            factor: 1.,
            cost_known: true,
            sell_qty: 130.,
            sell_amt: 13000.,
            buy_qty: 65.,
            buy_amt: 3900.,
            ..Default::default()
        };
        assert_eq!(p.lots(), -1.);
        assert_eq!(p.avg(), Some(100.));
        assert_eq!(p.booked(), 2600.);
        assert_eq!(p.pnl(Some(80.)), Some(2600. + 1300.));
        assert_eq!(p.pnl(None), None);
    }
    #[test]
    fn stretches_of_holding() {
        let day = time::day(time::now()) - 1;
        let at = |m: i64| day * time::DAY + time::OPEN + m * 60;
        let c = Candle { t: at(374), o: 1., h: 1., l: 1., c: 1. };
        let mut m = Model { candles: vec![c], ..Default::default() };
        let call = |id: &str, buy, qty, avg, t| Fill {
            under: UNDER.into(),
            kind: Kind::Call,
            avg,
            ..fill(id, buy, qty, at(t))
        };
        // Sold, sold more, bought back; then sold again and still open.
        m.record(vec![
            call("1", false, 65., 10., 5),
            call("2", false, 65., 20., 9),
            call("3", true, 130., 5., 20),
            call("4", false, 65., 8., 30),
        ]);
        m.positions = vec![Position {
            symbol: "A".into(),
            key: "a".into(),
            under: UNDER.into(),
            kind: Kind::Call,
            factor: 1.,
            sell_qty: 65.,
            ..Default::default()
        }];
        m.quotes.insert("a".into(), Quote { ltp: 6., ..Default::default() });
        let h = m.holds();
        assert_eq!(h[0].steps, [(at(5), at(9), -65.), (at(9), at(20), -130.)]);
        assert_eq!((h.len(), h[0].made, h[0].trades, h[0].most()), (2, 1300., 3, -130.));
        assert_eq!((h[1].made, h[1].from(), h[1].to()), (130., at(30), at(375)));
        assert!(h[0].at(at(9)) && !h[0].at(at(20)));
    }
    #[test]
    fn exits_find_their_entries() {
        let now = time::now();
        let at = |id: &str, buy, qty, avg, t: i64| Fill { avg, ..fill(id, buy, qty, now + t) };
        let c = Candle { t: now, o: 1., h: 1., l: 1., c: 1. };
        let mut m = Model { candles: vec![c], ..Default::default() };
        // Sold 2 lots, sold 1, bought back 1, then bought 4: closes the 2 left and opens 2.
        m.record(vec![
            at("1", false, 130., 100., 1),
            at("2", false, 65., 120., 2),
            at("3", true, 65., 90., 3),
            at("4", true, 260., 80., 4),
            at("5", false, 130., 85., 5),
        ]);
        let pair = |entry, exit, made| Pair { entry: Some(entry), exit, qty: 65., made: Some(made) };
        let last = Pair { entry: Some(3), exit: 4, qty: 130., made: Some(650.) };
        assert_eq!(m.pairs(), [pair(0, 2, 650.), pair(0, 3, 1300.), pair(1, 3, 2600.), last]);

        // Brought in from an earlier day: the exit has no entry on the chart.
        let p = Position { symbol: "A".into(), carried: -130., carried_avg: 50., lot: 65., ..Default::default() };
        let mut m = Model { positions: vec![p], candles: vec![c], ..Default::default() };
        m.record(vec![at("1", true, 130., 40., 1)]);
        assert_eq!(m.pairs(), [Pair { entry: None, exit: 0, qty: 130., made: Some(1300.) }]);
    }
    #[test]
    fn delta_of_one_lot() {
        let p = |net: f64| Position {
            under: UNDER.into(),
            kind: Kind::Future,
            lot: 65.,
            factor: 1.,
            cost_known: true,
            buy_qty: net.max(0.),
            sell_qty: (-net).max(0.),
            ..Default::default()
        };
        let m = Model { positions: vec![p(-455.), p(130.), p(0.)], ..Default::default() };
        let t = m.totals(&m.greeks());
        assert_eq!((t.delta, t.one), (-325., 0.));
        assert_eq!(Model { positions: vec![p(-455.)], ..m }.positions[0].one_lot(), -65.);
    }
    #[test]
    fn phases() {
        for (s, p) in [
            ("open pending", Phase::Open),
            ("complete", Phase::Filled),
            ("cancelled", Phase::Cancelled),
            ("rejected", Phase::Rejected),
            ("trigger pending", Phase::Open),
            ("put order req received", Phase::Open),
        ] {
            assert_eq!(Phase::of(s), p, "{s}");
        }
    }
    #[test]
    fn closed_market_counts_time_from_the_last_close() {
        let last = time::day(time::now()) - 3;
        let c = Candle { t: last * time::DAY + time::OPEN, o: 1., h: 1., l: 1., c: 1. };
        let m = Model { candles: vec![c], ..Default::default() };
        assert!((m.years(last + 5) * 365. - 5.).abs() < 1e-9);
    }
}
