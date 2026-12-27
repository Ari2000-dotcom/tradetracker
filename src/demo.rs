//! Made-up market and trades, to see the desk without a login. Nothing here is saved, and the screen says DEMO.
use crate::{
    engine::Desk,
    greeks,
    model::{Candle, Fill, Funds, Kind, Link, Model, Order, Phase, Position, Quote, Row, Sample, UNDER},
    time::{self, CLOSE, DAY, OPEN},
};
use std::{sync::Arc, thread, time::Duration};

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    /// About normal, spread 1.
    fn step(&mut self) -> f64 {
        (0..12).map(|_| self.next()).sum::<f64>() - 6.
    }
}

const LOT: f64 = 65.;
/// Minute of the session, strike, call, lots (minus is sold), margin in use afterwards.
const TRADES: [(i64, f64, bool, f64, f64); 11] = [
    (6, 26200., true, -4., 412_300.),
    (6, 25800., false, -4., 548_900.),
    (8, 26500., true, 4., 371_600.),
    (8, 25500., false, 4., 268_400.),
    (71, 25800., false, 4., 214_700.),
    (72, 25900., false, -4., 281_500.),
    (124, 26100., true, -2., 402_800.),
    (163, 26100., true, 2., 281_500.),
    (188, 26000., false, -2., 396_200.),
    (221, 26200., true, 2., 334_900.),
    (243, 26150., true, -2., 418_600.),
];
/// Minutes since 9:15 at which the demo opens.
const NOW: i64 = 265;

fn vol(k: f64, f: f64) -> f64 {
    let x = (k / f).ln();
    0.118 - 0.35 * x + 9. * x * x
}
fn worth(spot: f64, k: f64, call: bool, t: i64, expiry: i64) -> f64 {
    let years = (expiry * DAY + CLOSE - t).max(60) as f64 / (365. * 86400.);
    let f = spot * (0.065 * years).exp();
    let p = greeks::price(f, k, years, vol(k, f), call);
    ((p / 0.05).round() * 0.05).max(0.05)
}
fn key(k: f64, call: bool, expiry: i64) -> String {
    format!("demo|{expiry}-{k}-{}", if call { "CE" } else { "PE" })
}
fn symbol(k: f64, call: bool, expiry: i64) -> String {
    let (y, m, d) = time::ymd(expiry);
    format!("NIFTY{}{m:02}{d:02}{k}{}", y % 100, if call { "CE" } else { "PE" })
}

pub fn chain(m: &mut Model) {
    let mid = (m.spot / 50.).round() * 50.;
    m.rows = (-20..=20)
        .map(|i| {
            let strike = mid + f64::from(i) * 50.;
            Row { strike, key: [Some(key(strike, true, m.expiry)), Some(key(strike, false, m.expiry))] }
        })
        .collect();
    quotes(m);
}
fn quotes(m: &mut Model) {
    let (now, spot, expiry) = (m.now(), m.spot, m.expiry);
    let mut all: Vec<(f64, bool, i64)> =
        m.rows.iter().flat_map(|r| [(r.strike, true, expiry), (r.strike, false, expiry)]).collect();
    all.extend(m.positions.iter().map(|p| (p.strike, p.kind == Kind::Call, p.expiry)));
    for (k, call, e) in all {
        let p = worth(spot, k, call, now, e);
        let far = (k - spot) / 50. * if call { 1. } else { -1. };
        // Most interest a few strikes out of the money, more at round strikes.
        let round = if k % 500. == 0. {
            2.1
        } else if k % 100. == 0. {
            1.3
        } else {
            0.6
        };
        let oi = LOT * (62_000. * round * (-((far - 4.) / 7.).powi(2)).exp() + 900.).round();
        m.quotes.insert(key(k, call, e), Quote { ltp: p, bid: p - 0.05, ask: p + 0.05, oi });
    }
}

fn hold(m: &mut Model, k: f64, call: bool, lots: f64, price: f64) {
    let (symbol, key, expiry) = (symbol(k, call, m.expiry), key(k, call, m.expiry), m.expiry);
    let i = m.positions.iter().position(|p| p.symbol == symbol).unwrap_or_else(|| {
        m.positions.push(Position {
            key,
            symbol,
            under: UNDER.into(),
            strike: k,
            kind: if call { Kind::Call } else { Kind::Put },
            expiry,
            lot: LOT,
            product: "NRML".into(),
            factor: 1.,
            cost_known: true,
            precision: 2,
            ..Default::default()
        });
        m.positions.len() - 1
    });
    let (p, q) = (&mut m.positions[i], lots.abs() * LOT);
    if lots > 0. {
        p.buy_qty += q;
        p.buy_amt += q * price;
    } else {
        p.sell_qty += q;
        p.sell_amt += q * price;
    }
}

/// A day up to `NOW`, played minute by minute through the same code that live trades go through.
pub fn model() -> Model {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let real = time::now();
    let mut day = time::day(real);
    while time::weekday(day) > 4 {
        day += 1;
    }
    let mut before = day - 1;
    while time::weekday(before) > 4 {
        before -= 1;
    }
    let mut m = Model { demo: true, links: [Link::Off; 3], ..Default::default() };
    // Weekly expiry on Tuesday, never today.
    let first = day + 1 + (1 - time::weekday(day + 1)).rem_euclid(7);
    m.expiries = (0..4).map(|i| first + 7 * i).collect();
    m.expiry = first;

    let mut spot = 25_560.;
    let (mut lean, mut fills, mut orders) = (0., Vec::new(), Vec::new());
    for (d, minutes) in [(before, 375), (day, NOW)] {
        if d == day {
            m.prev_close = spot;
            spot += 38.;
        }
        for i in 0..minutes {
            let t = d * DAY + OPEN + i * 60;
            lean = lean * 0.96 + dice.step() * 0.55;
            // Today: up in the morning, a fall before noon, then up again.
            let pull = if d == day { [0.6, -0.75, 0.5][(i as usize * 3 / 270).min(2)] } else { 0.05 };
            let (o, mut h, mut l) = (spot, spot, spot);
            for _ in 0..6 {
                spot += dice.step() * 1.7 + (lean + pull) / 6.;
                (h, l) = (h.max(spot), l.min(spot));
            }
            m.candles.push(Candle { t, o, h, l, c: spot });
            if d != day {
                continue;
            }
            m.spot = spot;
            m.shift = t + 30 - real;
            for (n, (_, k, call, lots, margin)) in TRADES.iter().copied().enumerate().filter(|(_, x)| x.0 == i) {
                let (price, id) = (worth(spot, k, call, t + 30, m.expiry), format!("demo{n:02}"));
                hold(&mut m, k, call, lots, price);
                let f = Fill {
                    id: id.clone(),
                    symbol: symbol(k, call, m.expiry),
                    under: UNDER.into(),
                    strike: k,
                    kind: if call { Kind::Call } else { Kind::Put },
                    expiry: m.expiry,
                    lot: LOT,
                    buy: lots > 0.,
                    qty: lots.abs() * LOT,
                    avg: price,
                    time: t + 30,
                };
                orders.push(order(&f, Phase::Filled, "complete", price));
                fills.push(f);
                m.funds = Some(Funds { used: margin, free: 1_150_000. - margin, at: m.now() });
                m.record(fills.clone());
            }
            if m.positions.is_empty() {
                m.samples.push(Sample { t, delta: 0., one: Some(0.), pnl: 0. });
            } else {
                quotes(&mut m);
                m.sample();
            }
        }
    }
    chain(&mut m);
    let wait = |id: &str, k: f64, call: bool, buy: bool, lots: f64, time: i64| Fill {
        id: id.into(),
        symbol: symbol(k, call, m.expiry),
        under: UNDER.into(),
        strike: k,
        kind: if call { Kind::Call } else { Kind::Put },
        expiry: m.expiry,
        lot: LOT,
        buy,
        qty: lots * LOT,
        avg: 0.,
        time: day * DAY + OPEN + time * 60,
    };
    let mut o = order(&wait("demo90", 26150., true, true, 2., 244), Phase::Open, "trigger pending", 168.);
    o.filled = 0.;
    orders.push(o);
    let mut o = order(&wait("demo91", 25900., false, true, 4., 246), Phase::Open, "open", 12.5);
    o.filled = 0.;
    orders.push(o);
    let mut o = order(&wait("demo92", 26100., true, false, 2., 122), Phase::Cancelled, "cancelled", 96.);
    o.filled = 0.;
    orders.push(o);
    let mut o = order(&wait("demo93", 26000., false, false, 6., 187), Phase::Rejected, "rejected", 41.);
    (o.filled, o.reason) = (0., "Margin shortfall".into());
    orders.push(o);
    orders.sort_by_key(|o| std::cmp::Reverse(o.time));
    m.orders = orders;
    m
}
fn order(f: &Fill, phase: Phase, words: &str, price: f64) -> Order {
    Order {
        id: f.id.clone(),
        symbol: f.symbol.clone(),
        under: f.under.clone(),
        strike: f.strike,
        kind: f.kind,
        expiry: f.expiry,
        lot: f.lot,
        buy: f.buy,
        qty: f.qty,
        filled: f.qty,
        price,
        avg: f.avg,
        phase,
        words: words.into(),
        reason: String::new(),
        time: f.time,
    }
}

/// Moves the made-up prices twice a second.
pub fn start(desk: Arc<Desk>) {
    thread::spawn(move || {
        let mut dice = Dice(time::unix() as u64 | 1);
        for n in 1..=u64::MAX {
            thread::sleep(Duration::from_millis(500));
            let live = desk.change(|m| {
                if !m.demo {
                    return true;
                }
                let spot = m.spot + dice.step() * 1.1;
                m.tick(spot);
                quotes(m);
                if n % 10 == 0 {
                    m.sample();
                }
                false
            });
            if live {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Act;
    #[test]
    fn the_day_makes_sense() {
        let m = model();
        assert_eq!(m.events.len(), TRADES.len());
        assert!(m.events.iter().all(|e| e.spot.is_some() && e.margin.is_some()));
        assert_eq!(m.events.iter().filter(|e| e.act == Act::Exit).count(), 3);
        let g = m.greeks();
        let t = m.totals(&g);
        assert_eq!(t.missing, 0);
        assert!(t.pnl.abs() < 200_000. && t.delta.abs() < 6. * LOT, "{t:?}");
        assert_eq!(m.lots_at(26200., true), Some(-2.));
        assert_eq!(m.lots_at(25800., false), None);
        // Call deltas fall with the strike and stay between 0 and 1.
        let c: Vec<f64> = g.delta.iter().filter_map(|d| d[0]).collect();
        assert!(c.windows(2).all(|w| w[0] >= w[1] - 0.02) && c.iter().all(|d| (0. ..=1.).contains(d)));
    }
}
