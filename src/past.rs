//! A past day from Kotak's "Closed orders" sheet: what stood at every moment, its P&L and its delta.
//! Kotak gives no prices of expired options. Between the day's own trades they are worked out from the index and
//! from what those trades paid, so the total is exact at the end and an estimate on the way.
use crate::{
    greeks,
    model::{Act, Candle, Event, Fill, Kind, Model, Order, Phase, Position, Quote, Row, Sample, UNDER},
    time::{self, CLOSE, DAY, OPEN},
};

/// An index whose options can be replayed.
#[derive(Debug, PartialEq)]
pub struct Index {
    /// How the sheet begins the names of its options.
    word: &'static str,
    pub name: &'static str,
    /// Kotak's name for its candles.
    pub key: &'static str,
    lot: f64,
}
static INDEXES: [Index; 2] = [
    Index { word: "NIFTY", name: "Nifty 50", key: "nse_cm|Nifty 50", lot: 65. },
    Index { word: "BSXOPT", name: "SENSEX", key: "bse_cm|SENSEX", lot: 20. },
];

/// The filled orders of one index on one day are one entry of the list.
#[derive(Clone, Copy)]
pub struct Day {
    pub day: i64,
    pub index: &'static Index,
    pub trades: usize,
}
pub struct Sheet {
    orders: Vec<(&'static Index, Order)>,
    /// Newest first.
    pub days: Vec<Day>,
}

/// The cells of one line; a cell in quotes may hold commas.
fn cells(line: &str) -> Vec<String> {
    let (mut out, mut quoted) = (vec![String::new()], false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out.iter().map(|c| c.trim().to_string()).collect()
}
/// "2026-12-24  2:58:6": the sheet leaves out AM and PM, and the market is open from 9:15 to 15:30.
fn moment(s: &str) -> Option<i64> {
    let t = time::parse(s)?;
    Some(if t.rem_euclid(DAY) < 9 * 3600 { t + DAY / 2 } else { t })
}
/// "BSXOPT 82200 PUT 24 DEC BSE", with the year after the month when it is another one.
fn contract(name: &str, day: i64) -> Option<(&'static Index, f64, Kind, i64)> {
    let w: Vec<&str> = name.split_whitespace().collect();
    let index = INDEXES.iter().find(|i| w.first() == Some(&i.word))?;
    let kind = match *w.get(2)? {
        "CALL" => Kind::Call,
        "PUT" => Kind::Put,
        _ => return None,
    };
    let year = w.get(5).and_then(|y| y.parse::<i64>().ok()).map_or(time::ymd(day).0, |y| y % 100 + 2000);
    let on = |y: i64| time::parse_day(&format!("{} {} {y}", w.get(3)?, w.get(4)?));
    let expiry = on(year).filter(|d| *d >= day).or_else(|| on(year + 1))?;
    Some((index, w[1].parse().ok()?, kind, expiry))
}

impl Sheet {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(b"PK") || bytes.starts_with(&[0xd0, 0xcf]) {
            return Err("This is an Excel file. Save it as CSV and open that".into());
        }
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.trim_start_matches('\u{feff}').lines();
        let head = cells(lines.next().unwrap_or_default());
        let at = |n: &str| {
            head.iter().position(|h| h.eq_ignore_ascii_case(n)).ok_or(format!("The sheet has no column \"{n}\""))
        };
        let (name, when, side) = (at("Name")?, at("Order Date and Time")?, at("Transaction Type")?);
        let (total, filled, asked, avg) =
            (at("Total Quantity")?, at("Filled Quantity")?, at("Order Price")?, at("Average Price")?);
        let (status, id) = (at("Status")?, at("Order Number")?);
        let mut orders = Vec::new();
        for line in lines {
            let c = cells(line);
            let cell = |i: usize| c.get(i).map_or("", String::as_str);
            let number = |i: usize| cell(i).replace(',', "").parse::<f64>().unwrap_or(0.);
            let Some(time) = moment(cell(when)) else { continue };
            let Some((index, strike, kind, expiry)) = contract(cell(name), time::day(time)) else { continue };
            let order = Order {
                id: cell(id).into(),
                symbol: cell(name).into(),
                // The index of the day takes the place of Nifty on the screen.
                under: UNDER.into(),
                strike,
                kind,
                expiry,
                lot: index.lot,
                buy: cell(side).eq_ignore_ascii_case("BUY"),
                // "140/140 Lots" counts units, not lots.
                qty: cell(total).split(['/', ' ']).nth(1).and_then(|q| q.parse().ok()).unwrap_or(number(filled)),
                filled: number(filled),
                price: number(asked),
                avg: number(avg),
                phase: Phase::of(cell(status)),
                words: cell(status).to_lowercase(),
                reason: String::new(),
                time,
            };
            orders.push((index, order));
        }
        orders.sort_by(|a, b| (a.1.time, &a.1.id).cmp(&(b.1.time, &b.1.id)));
        let mut days: Vec<Day> = Vec::new();
        for (index, o) in orders.iter().filter(|o| o.1.filled > 0.) {
            let day = time::day(o.time);
            match days.iter_mut().find(|d| d.day == day && d.index == *index) {
                Some(d) => d.trades += 1,
                None => days.push(Day { day, index, trades: 1 }),
            }
        }
        days.sort_by_key(|d| std::cmp::Reverse((d.day, d.trades)));
        if days.is_empty() {
            return Err("The sheet has no filled Nifty or SENSEX options".into());
        }
        Ok(Self { orders, days })
    }
}

/// One contract with its trades of the day.
struct Leg {
    strike: f64,
    call: bool,
    expiry: i64,
    key: String,
    /// Units and average price brought in from earlier days of the sheet.
    carried: (f64, f64),
    /// Time, price, units (minus is sold), and how far the estimate was off.
    fills: Vec<(i64, f64, f64, f64)>,
}
/// Below this an option is all wings: its own trades say more about its price than the others do.
const CHEAP: f64 = 3.;
/// The estimate leans on trades about this near in time, and is pulled onto a contract's own trades nearer than that.
const NEAR: f64 = 1800.;
const PULL: f64 = 300.;

impl Leg {
    fn cheap(&self) -> bool {
        self.fills.iter().all(|f| f.1 < CHEAP)
    }
    /// The trades around a time.
    fn around(&self, t: i64) -> [Option<&(i64, f64, f64, f64)>; 2] {
        let i = self.fills.partition_point(|f| f.0 <= t);
        [i.checked_sub(1).map(|i| &self.fills[i]), self.fills.get(i)]
    }
}

pub struct Past {
    pub on: Day,
    /// The finished day: candles, orders, trades, and the line of P&L and delta.
    pub base: Model,
    pub end: i64,
    pub low: Sample,
    pub high: Sample,
    legs: Vec<Leg>,
    moods: Vec<Mood>,
}
/// Of one expiry.
struct Mood {
    expiry: i64,
    /// How far above its price the options see the index.
    above: f64,
    /// When each trade was made, and the volatility it paid.
    paid: Vec<(i64, f64)>,
}

fn years(expiry: i64, t: i64) -> f64 {
    (expiry * DAY + CLOSE - t).max(60) as f64 / (365. * 86400.)
}
/// The index within a minute, from its open to its close.
fn spot(c: &[Candle], t: i64) -> f64 {
    let i = c.partition_point(|c| c.t <= t).max(1) - 1;
    c[i].o + (c[i].c - c[i].o) * ((t - c[i].t) as f64 / 60.).clamp(0., 1.)
}

impl Past {
    /// `candles` hold the day, and the one before for the change of the index.
    pub fn new(sheet: &Sheet, on: Day, mut candles: Vec<Candle>) -> Result<Self, String> {
        candles.retain(|c| time::day(c.t) <= on.day);
        let last = candles.last().filter(|c| time::day(c.t) == on.day);
        let end = last.ok_or(format!("Kotak has no prices of {} for {}", on.index.name, time::short(on.day)))?.t + 60;
        let mine: Vec<&Order> = sheet.orders.iter().filter(|o| *o.0 == *on.index).map(|o| &o.1).collect();

        let mut legs: Vec<Leg> = Vec::new();
        for o in mine.iter().filter(|o| o.filled > 0. && o.avg > 0. && time::day(o.time) <= on.day) {
            // What has expired before the day is gone.
            if o.expiry < on.day {
                continue;
            }
            let i = legs.iter().position(|l| l.key == o.symbol && l.expiry == o.expiry).unwrap_or_else(|| {
                let call = o.kind == Kind::Call;
                let key = o.symbol.clone();
                legs.push(Leg { strike: o.strike, call, expiry: o.expiry, key, carried: (0., 0.), fills: vec![] });
                legs.len() - 1
            });
            let by = if o.buy { o.filled } else { -o.filled };
            if time::day(o.time) < on.day {
                legs[i].carried = add(legs[i].carried, by, o.avg).0;
            } else {
                legs[i].fills.push((o.time, o.avg, by, 0.));
            }
        }
        legs.retain(|l| l.carried.0 != 0. || !l.fills.is_empty());
        legs.sort_by(|a, b| a.strike.total_cmp(&b.strike).then(b.call.cmp(&a.call)));

        let mut expiries: Vec<i64> = legs.iter().map(|l| l.expiry).collect();
        expiries.sort_unstable();
        expiries.dedup();
        let moods = expiries.iter().map(|e| mood(&legs, *e, &candles)).collect();

        let prev = candles.iter().rfind(|c| time::day(c.t) < on.day).map_or(0., |c| c.c);
        let mut orders: Vec<Order> =
            mine.iter().filter(|o| time::day(o.time) == on.day).map(|o| (*o).clone()).collect();
        orders.reverse();
        let none = Sample { t: end, delta: 0., one: None, pnl: 0. };
        let base = Model { candles, prev_close: prev, expiry: expiries[0], expiries, orders, ..Default::default() };
        let mut p = Self { on, base, end, low: none, high: none, legs, moods };
        for i in 0..p.legs.len() {
            for k in 0..p.legs[i].fills.len() {
                let (t, price, ..) = p.legs[i].fills[k];
                p.legs[i].fills[k].3 = p.model(&p.legs[i], t).map_or(0., |v| price - v);
            }
        }
        p.base.events = p.events();
        // Every minute, and right after every trade.
        let mut times: Vec<i64> = (on.day * DAY + OPEN..=end).step_by(60).collect();
        times.extend(p.base.events.iter().map(|e| e.fill.time));
        times.sort_unstable();
        times.dedup();
        for t in times {
            let m = p.at(t, p.base.expiry);
            let sum = m.totals(&m.greeks());
            p.base.samples.push(Sample { t, delta: sum.delta, one: Some(sum.one), pnl: sum.pnl });
        }
        let by = |a: &&Sample, b: &&Sample| a.pnl.total_cmp(&b.pnl);
        (p.low, p.high) =
            (*p.base.samples.iter().min_by(by).unwrap_or(&none), *p.base.samples.iter().max_by(by).unwrap_or(&none));
        let done = p.at(end, p.base.expiry);
        (p.base.spot, p.base.shift, p.base.positions, p.base.quotes, p.base.rows) =
            (done.spot, done.shift, done.positions, done.quotes, done.rows);
        Ok(p)
    }

    /// From the volatility of the trades around that time.
    fn model(&self, l: &Leg, t: i64) -> Option<f64> {
        let Mood { above, paid, .. } = self.moods.iter().find(|m| m.expiry == l.expiry)?;
        if paid.is_empty() || l.cheap() && !l.fills.is_empty() {
            return None;
        }
        let near = |p: &(i64, f64)| (-((p.0 - t).abs() as f64) / NEAR).exp();
        let (sum, all) = paid.iter().fold((0., 0.), |s, p| (s.0 + p.1 * near(p), s.1 + near(p)));
        // Far from every trade the weights vanish; the nearest one then stands for all.
        let v = if all > 1e-12 { sum / all } else { paid.iter().min_by_key(|p| (p.0 - t).abs())?.1 };
        Some(greeks::price(spot(&self.base.candles, t) + above, l.strike, years(l.expiry, t), v, l.call))
    }
    /// The price of a contract at a time: exact at its own trades, estimated between them.
    fn price(&self, l: &Leg, t: i64) -> f64 {
        let around = l.around(t);
        let share = |a: i64, b: i64| (t - a) as f64 / (b - a).max(1) as f64;
        let v = match self.model(l, t) {
            Some(v) => {
                let pull = |f: &(i64, f64, f64, f64)| f.3 * (-((f.0 - t).abs() as f64) / PULL).exp();
                v + match around {
                    [Some(a), Some(b)] => pull(a) * (1. - share(a.0, b.0)) + pull(b) * share(a.0, b.0),
                    [Some(a), None] | [None, Some(a)] => pull(a),
                    _ => 0.,
                }
            }
            None => match around {
                [Some(a), Some(b)] => a.1 + (b.1 - a.1) * share(a.0, b.0),
                [Some(a), None] | [None, Some(a)] => a.1,
                _ => l.carried.1,
            },
        };
        v.max(0.05)
    }

    /// Everything as it stood at a time.
    pub fn at(&self, t: i64, expiry: i64) -> Model {
        let t = t.clamp(self.on.day * DAY + OPEN, self.end);
        let mut m = Model {
            shift: t - time::now(),
            spot: spot(&self.base.candles, t),
            prev_close: self.base.prev_close,
            // The day on the charts is read from the last candle.
            candles: self.base.candles.last().copied().into_iter().collect(),
            expiries: self.base.expiries.clone(),
            expiry,
            orders: self.base.orders.clone(),
            events: self.base.events.clone(),
            ..Default::default()
        };
        for l in &self.legs {
            m.quotes.insert(l.key.clone(), Quote { ltp: self.price(l, t), ..Default::default() });
            if l.expiry == m.expiry {
                if m.rows.last().is_none_or(|r| r.strike != l.strike) {
                    m.rows.push(Row { strike: l.strike, key: [None, None] });
                }
                m.rows.last_mut().expect("one was just added").key[usize::from(!l.call)] = Some(l.key.clone());
            }
            let mut p = Position {
                key: l.key.clone(),
                symbol: l.key.clone(),
                under: UNDER.into(),
                strike: l.strike,
                kind: if l.call { Kind::Call } else { Kind::Put },
                expiry: l.expiry,
                lot: self.on.index.lot,
                carried: l.carried.0,
                carried_avg: l.carried.1,
                factor: 1.,
                cost_known: true,
                precision: 2,
                ..Default::default()
            };
            let mut open = (0., 0.);
            let first = (l.carried.0 != 0.).then_some((l.carried.0, l.carried.1));
            for (q, price) in first.into_iter().chain(l.fills.iter().filter(|f| f.0 <= t).map(|f| (f.2, f.1))) {
                open = add(open, q, price).0;
                if q > 0. {
                    (p.buy_qty, p.buy_amt) = (p.buy_qty + q, p.buy_amt + q * price);
                } else {
                    (p.sell_qty, p.sell_amt) = (p.sell_qty - q, p.sell_amt - q * price);
                }
            }
            p.open_avg = Some(open.1);
            if p.buy_qty + p.sell_qty > 0. {
                m.positions.push(p);
            }
        }
        m
    }

    /// The trades of the day with what each exit made.
    fn events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        for l in &self.legs {
            let mut held = l.carried;
            let day = self.base.orders.iter().rev();
            for o in day.filter(|o| o.symbol == l.key && o.expiry == l.expiry && o.filled > 0. && o.avg > 0.) {
                let by = if o.buy { o.filled } else { -o.filled };
                let act = if held.0 == 0. || held.0.signum() == by.signum() {
                    Act::Entry
                } else if by.abs() <= held.0.abs() {
                    Act::Exit
                } else {
                    Act::Reverse
                };
                let made;
                (held, made) = add(held, by, o.avg);
                let fill = Fill {
                    id: o.id.clone(),
                    symbol: o.symbol.clone(),
                    under: o.under.clone(),
                    strike: o.strike,
                    kind: o.kind,
                    expiry: o.expiry,
                    lot: o.lot,
                    buy: o.buy,
                    qty: o.filled,
                    avg: o.avg,
                    time: o.time,
                };
                let made = (act != Act::Entry).then_some(made);
                out.push(Event { fill, act, spot: Some(spot(&self.base.candles, o.time)), margin: None, made });
            }
        }
        out.sort_by(|a, b| (a.fill.time, &a.fill.id).cmp(&(b.fill.time, &b.fill.id)));
        out
    }

    /// The moment on show, in words.
    pub fn title(&self, at: Option<i64>) -> String {
        let s = format!("{} {}", time::short(self.on.day), self.on.index.name);
        at.map_or(s.clone(), |t| format!("{s} at {}", time::hm(t.clamp(self.on.day * DAY + OPEN, self.end))))
    }
    /// What the lowest or the highest point was.
    pub fn point(s: &Sample) -> String {
        format!("{} at {}", crate::draw::rupees(s.pnl), time::hm(s.t))
    }
}
/// Adds a trade to units held at an average price; also gives what it booked.
pub fn add((net, avg): (f64, f64), by: f64, price: f64) -> ((f64, f64), f64) {
    if net == 0. || net.signum() == by.signum() {
        return ((net + by, (net.abs() * avg + by.abs() * price) / (net + by).abs()), 0.);
    }
    let closed = by.abs().min(net.abs());
    let made = closed * (price - avg) * net.signum();
    let left = net + by;
    let avg = if left == 0. {
        0.
    } else if left.signum() == net.signum() {
        avg
    } else {
        price
    };
    ((left, avg), made)
}
fn mood(legs: &[Leg], expiry: i64, c: &[Candle]) -> Mood {
    let of = || legs.iter().filter(|l| l.expiry == expiry && !l.cheap());
    // A call and a put of one strike traded together say where the options see the index.
    let mut above: Vec<f64> = Vec::new();
    for (a, b) in of().filter(|l| l.call).flat_map(|a| of().map(move |b| (a, b))) {
        if b.call || a.strike != b.strike {
            continue;
        }
        for x in &a.fills {
            above
                .extend(b.fills.iter().filter(|y| (y.0 - x.0).abs() <= 2).map(|y| a.strike + x.1 - y.1 - spot(c, x.0)));
        }
    }
    above.sort_by(f64::total_cmp);
    let mid = above.get(above.len() / 2).copied().unwrap_or_else(|| {
        let s = c.last().map_or(0., |c| c.c);
        s * ((0.065 * years(expiry, c.last().map_or(0, |c| c.t))).exp() - 1.)
    });
    let paid = of()
        .flat_map(|l| l.fills.iter().map(move |f| (l, f)))
        .filter_map(|(l, f)| Some((f.0, greeks::iv(f.1, spot(c, f.0) + mid, l.strike, years(expiry, f.0), l.call)?)))
        .collect();
    Mood { expiry, above: mid, paid }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HEAD: &str = "Name,Order Date and Time,Product Type,Transaction Type,Total Quantity,Filled Quantity,\
        Unfilled Quantity,Order Price,Average Price,Trigger Price,Status,Order Number\n";
    fn sheet(rows: &str) -> Result<Sheet, String> {
        Sheet::read((HEAD.to_string() + rows).as_bytes())
    }
    fn day() -> i64 {
        time::from_ymd(2026, 12, 24)
    }
    /// A day on which the index climbs a point a minute.
    fn climb() -> Vec<Candle> {
        let c = |i: i64| {
            let o = 82000. + i as f64;
            Candle { t: day() * DAY + OPEN + i * 60, o, h: o + 1., l: o, c: o + 1. }
        };
        (0..375).map(c).collect()
    }
    /// A sold straddle, bought back; and an order that never filled.
    const ROWS: &str = "BSXOPT 82100 CALL 24 DEC BSE,2026-12-24  1:30:5,NRML,BUY,140/140 Lots,140,0,70,70.00, ,COMPLETED,4\n\
        BSXOPT 82100 PUT 24 DEC BSE,2026-12-24  1:30:5,NRML,BUY,140/140 Lots,140,0,30,30.00, ,COMPLETED,3\n\
        BSXOPT 82100 PUT 24 DEC BSE,2026-12-24  11:0:0,NRML,SELL,140/140 Lots,140,0,150,150.00, ,COMPLETED,2\n\
        BSXOPT 82100 CALL 24 DEC BSE,2026-12-24  11:0:0,NRML,SELL,140/140 Lots,140,0,155,155.00, ,COMPLETED,1\n\
        BSXOPT 82100 CALL 24 DEC BSE,2026-12-24  9:59:0,NRML,SELL,0/140 Lots,0,140,155,0, ,CANCELLED,0\n\
        CRUDEOILM 15 JAN 27 MCX,2026-12-24  9:59:0,NRML,SELL,0/10 Lots,0,10,1,0, ,CANCELLED,9\n";

    #[test]
    fn reads_the_sheet() {
        let s = sheet(ROWS).unwrap();
        assert_eq!((s.orders.len(), s.days.len(), s.days[0].trades), (5, 1, 4));
        let o = &s.orders[4].1;
        assert_eq!((o.strike, o.kind, o.expiry, o.qty / o.lot), (82100., Kind::Call, day(), 7.));
        assert_eq!(time::hms(o.time), "13:30:05");
        assert_eq!(s.orders[0].1.phase, Phase::Cancelled);
        assert!(sheet("").is_err());
        assert!(Sheet::read(b"PK\x03\x04").is_err());
        assert!(Sheet::read(b"a,b\n1,2").is_err_and(|e| e.contains("Name")));
        assert_eq!(cells("a,\"1,5\", b "), ["a", "1,5", "b"]);
        // The year follows the month only when it is not this one.
        let on = |n: &str| contract(n, day()).map(|c| time::iso(c.3));
        assert_eq!(on("NIFTY 26000 CALL 29 DEC NSE").unwrap(), "2026-12-29");
        assert_eq!(on("NIFTY 26000 CALL 5 JAN NSE").unwrap(), "2027-01-05");
        assert_eq!(on("NIFTY 26000 PUT 5 JAN 27 NSE").unwrap(), "2027-01-05");
    }
    #[test]
    fn a_straddle_through_the_day() {
        let s = sheet(ROWS).unwrap();
        let p = Past::new(&s, s.days[0], climb()).unwrap();
        let at = |h: i64, m: i64, x: i64| day() * DAY + h * 3600 + m * 60 + x;
        let pnl = |t: i64| {
            let m = p.at(t, p.base.expiry);
            m.totals(&m.greeks())
        };
        // Nothing yet, nothing made at the moment of the sale, and the exact result once all is closed.
        assert_eq!((pnl(at(10, 0, 0)).pnl, p.at(at(10, 0, 0), p.base.expiry).positions.len()), (0., 0));
        assert!(pnl(at(11, 0, 0)).pnl.abs() < 1e-6);
        assert_eq!(p.at(at(11, 0, 0), p.base.expiry).lots_at(82100., true), Some(-7.));
        let want = 140. * (155. + 150. - 70. - 30.);
        assert!((pnl(at(13, 30, 5)).pnl - want).abs() < 1e-6);
        assert!((p.base.samples.last().unwrap().pnl - want).abs() < 1e-6);
        // Time passes and the index stays near: the sold straddle earns, and its delta turns against the climb.
        let (a, b) = (pnl(at(12, 0, 0)), pnl(at(13, 0, 0)));
        assert!(0. < a.pnl && a.pnl < b.pnl && b.pnl < want, "{} {}", a.pnl, b.pnl);
        assert!(b.delta < 0. && b.delta < pnl(at(11, 1, 0)).delta);
        let made: Vec<_> = p.base.events.iter().map(|e| e.made).collect();
        assert_eq!(made, [None, None, Some(140. * 120.), Some(140. * 85.)]);
        let holds = p.base.holds();
        assert_eq!((holds.len(), holds.iter().map(|h| h.made).sum::<f64>()), (2, want));
        // Seven lots of each: a single one has a seventh of the delta.
        assert!((b.one * 7. - b.delta).abs() < 1e-9);
    }
    #[test]
    fn averages_and_what_was_booked() {
        assert_eq!(add((-100., 10.), -100., 20.), ((-200., 15.), 0.));
        assert_eq!(add((-200., 15.), 50., 5.), ((-150., 15.), 500.));
        assert_eq!(add((-50., 15.), 80., 5.), ((30., 5.), 500.));
    }
    /// SHEET and CANDLES name real files: shows how a whole day adds up, and how far the estimate is off.
    #[test]
    #[ignore]
    fn real_sheet() {
        let file = |n: &str| std::fs::read(std::env::var(n).unwrap()).unwrap();
        let s = Sheet::read(&file("SHEET")).unwrap();
        let candles = crate::kotak::read_candles(&serde_json::from_slice(&file("CANDLES")).unwrap());
        for d in &s.days {
            let Ok(p) = Past::new(&s, *d, candles.clone()) else { continue };
            let open = p.at(p.end, p.base.expiry).positions.iter().filter(|p| p.net() != 0.).count();
            let holds = p.base.holds();
            println!("holds {} made {:.2}", holds.len(), holds.iter().map(|h| h.made).sum::<f64>());
            let pairs = p.base.pairs();
            let made = pairs.iter().filter_map(|k| k.made).sum::<f64>();
            println!("pairs {} made {made:.2}", pairs.len());
            for k in &pairs {
                let out = &p.base.events[k.exit].fill;
                let Some(i) = k.entry else { continue };
                let e = &p.base.events[i].fill;
                assert!((&e.symbol, e.expiry) == (&out.symbol, out.expiry) && e.buy != out.buy && e.time <= out.time);
            }
            for (i, e) in p.base.events.iter().enumerate() {
                // Each trade is used up by its pairs, never more than once.
                let used: f64 = pairs.iter().filter(|k| k.exit == i || k.entry == Some(i)).map(|k| k.qty).sum();
                assert!(used <= e.fill.qty && (e.act != Act::Exit || used == e.fill.qty), "{e:?}");
            }
            let carried = p.legs.iter().filter(|l| l.carried.0 != 0.).count();
            println!(
                "{} trades {}, end {:.2}, open {open}, carried {carried}",
                p.title(None),
                d.trades,
                p.base.samples.last().unwrap().pnl
            );
            println!(
                "  booked {:.2}, low {}, high {}",
                p.base.events.iter().filter_map(|e| e.made).sum::<f64>(),
                Past::point(&p.low),
                Past::point(&p.high)
            );
            for w in p.base.samples.iter().filter(|s| s.t % 1800 == 900) {
                let m = p.at(w.t, p.base.expiry);
                let held: Vec<_> = m
                    .positions
                    .iter()
                    .filter(|p| p.net() != 0.)
                    .map(|p| format!("{} {}", p.lots(), p.name()))
                    .collect();
                println!("  {} {:.0} pnl {:.0} delta {:.0} {held:?}", time::hm(w.t), m.spot, w.pnl, w.delta);
            }
            let jump = p
                .base
                .samples
                .windows(2)
                .map(|w| ((w[1].pnl - w[0].pnl).abs(), w[1].t))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            println!("  biggest step {:?}", jump.map(|j| (j.0.round(), time::hms(j.1))));
        }
    }
}
