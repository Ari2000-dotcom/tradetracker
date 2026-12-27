//! Keeps the recorded entries and exits, and the day's delta and P&L, in the folder "data".
use crate::{
    model::{Act, Candle, Event, Fill, Kind, Sample},
    time,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub struct Store {
    dir: PathBuf,
}

fn line(e: &Event) -> String {
    let f = &e.fill;
    json!({
        "id": f.id, "time": time::iso(time::day(f.time)) + " " + &time::hms(f.time),
        "action": match e.act { Act::Entry => "entry", Act::Exit => "exit", Act::Reverse => "reverse" },
        "side": if f.buy { "buy" } else { "sell" },
        "symbol": f.symbol, "underlying": f.under, "strike": f.strike,
        "kind": match f.kind { Kind::Call => "CE", Kind::Put => "PE", Kind::Future => "FUT", Kind::Other => "" },
        "expiry": if f.expiry > 0 { time::iso(f.expiry) } else { String::new() },
        "lots": e.lots(), "lot_size": f.lot, "quantity": f.qty, "price": f.avg, "nifty": e.spot, "margin_used": e.margin,
    })
    .to_string()
}
fn read(v: &Value) -> Option<Event> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let n = |k: &str| v[k].as_f64();
    Some(Event {
        fill: Fill {
            id: v["id"].as_str()?.into(),
            symbol: s("symbol"),
            under: s("underlying"),
            strike: n("strike")?,
            kind: match v["kind"].as_str()? {
                "CE" => Kind::Call,
                "PE" => Kind::Put,
                "FUT" => Kind::Future,
                _ => Kind::Other,
            },
            expiry: time::parse_day(&s("expiry")).unwrap_or(0),
            lot: n("lot_size").filter(|l| *l > 0.)?,
            buy: v["side"] == "buy",
            qty: n("quantity")?,
            avg: n("price")?,
            time: time::parse(&s("time"))?,
        },
        act: match v["action"].as_str()? {
            "entry" => Act::Entry,
            "exit" => Act::Exit,
            _ => Act::Reverse,
        },
        spot: n("nifty"),
        margin: n("margin_used"),
        made: None,
    })
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self { dir: home.join("data") }
    }
    fn add(&self, name: &str, text: &str) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        fs::OpenOptions::new().create(true).append(true).open(self.dir.join(name))?.write_all(text.as_bytes())
    }
    /// A trade that grew is written again; the last line of an id counts.
    pub fn events(&self) -> Vec<Event> {
        let text = fs::read_to_string(self.dir.join("trades.jsonl")).unwrap_or_default();
        let mut by: HashMap<String, Event> = HashMap::new();
        for e in text.lines().filter_map(|l| read(&serde_json::from_str(l).ok()?)) {
            by.insert(e.fill.id.clone(), e);
        }
        let mut all: Vec<Event> = by.into_values().collect();
        all.sort_by_key(|e| e.fill.time);
        all
    }
    pub fn save_events(&self, list: &[Event]) -> std::io::Result<()> {
        if list.is_empty() {
            return Ok(());
        }
        self.add("trades.jsonl", &list.iter().map(|e| line(e) + "\n").collect::<String>())
    }
    fn candle_file(index: &str, day: i64) -> String {
        format!("{index}-{}.csv", time::iso(day))
    }
    /// One-minute candles up to a past day, kept from an earlier look at it.
    pub fn candles(&self, index: &str, day: i64) -> Vec<Candle> {
        let text = fs::read_to_string(self.dir.join(Self::candle_file(index, day))).unwrap_or_default();
        let one = |l: &str| {
            let p: Vec<&str> = l.split(',').collect();
            let n = |i: usize| p.get(i)?.parse::<f64>().ok();
            Some(Candle { t: time::parse(p[0])?, o: n(1)?, h: n(2)?, l: n(3)?, c: n(4)? })
        };
        text.lines().filter_map(one).collect()
    }
    pub fn save_candles(&self, index: &str, day: i64, list: &[Candle]) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let line =
            |c: &Candle| format!("{} {},{},{},{},{}\n", time::iso(time::day(c.t)), time::hms(c.t), c.o, c.h, c.l, c.c);
        fs::write(self.dir.join(Self::candle_file(index, day)), list.iter().map(line).collect::<String>())
    }
    fn day_file(day: i64) -> String {
        format!("delta-{}.csv", time::iso(day))
    }
    pub fn samples(&self, day: i64) -> Vec<Sample> {
        let text = fs::read_to_string(self.dir.join(Self::day_file(day))).unwrap_or_default();
        let one = |l: &str| {
            let mut p = l.split(',');
            let t = day * time::DAY + time::parse_clock(p.next()?)?;
            let (delta, pnl) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
            Some(Sample { t, delta, pnl, one: p.next().and_then(|v| v.parse().ok()) })
        };
        text.lines().filter_map(one).collect()
    }
    pub fn save_sample(&self, s: &Sample) -> std::io::Result<()> {
        let one = s.one.map_or(String::new(), |v| format!(",{v:.2}"));
        self.add(&Self::day_file(time::day(s.t)), &format!("{},{:.2},{:.2}{one}\n", time::hms(s.t), s.delta, s.pnl))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delta_survives_the_file() {
        let home = std::env::temp_dir().join(format!("niftydesk-delta-{}", std::process::id()));
        let (s, day) = (Store::new(&home), time::from_ymd(2026, 12, 28));
        let t = day * time::DAY + time::OPEN;
        // A line from before the delta of one lot was kept, then a new one.
        s.add(&Store::day_file(day), "09:15:00,-135.00,20.00\n").unwrap();
        s.save_sample(&Sample { t: t + 60, delta: -135., one: Some(-9.64), pnl: 25. }).unwrap();
        let all: Vec<_> = s.samples(day).iter().map(|s| (s.t - t, s.delta, s.one, s.pnl)).collect();
        fs::remove_dir_all(home).unwrap();
        assert_eq!(all, [(0, -135., None, 20.), (60, -135., Some(-9.64), 25.)]);
    }
    #[test]
    fn event_survives_the_file() {
        let day = time::from_ymd(2026, 12, 28);
        let e = Event {
            fill: Fill {
                id: "261228000000001".into(),
                symbol: "NIFTY26DEC26100CE".into(),
                under: "NIFTY".into(),
                strike: 26100.,
                kind: Kind::Call,
                expiry: day + 1,
                lot: 65.,
                buy: false,
                qty: 260.,
                avg: 82.35,
                time: day * time::DAY + time::OPEN + 7,
            },
            act: Act::Entry,
            spot: Some(26012.4),
            margin: None,
            made: None,
        };
        let r = read(&serde_json::from_str(&line(&e)).unwrap()).unwrap();
        assert_eq!(format!("{r:?}"), format!("{e:?}"));
        assert_eq!(r.lots(), -4.);
    }
}
