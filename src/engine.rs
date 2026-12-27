//! Keeps the model up to date from Kotak: login, first load, the two sockets, and a full re-read after every order.
use crate::{
    feed::{self, End, Socket, Tick},
    kotak::{self, Config, Fail, Kotak, Session, num, read_fills},
    model::{Candle, Link, Model, Phase},
    past::{Day, Past},
    store::Store,
    time,
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, sleep},
    time::{Duration, Instant, SystemTime},
};
use tungstenite::Message;

/// The model, and the bell that tells the screen to draw again.
pub struct Desk {
    model: Mutex<Model>,
    bell: async_channel::Sender<()>,
}
impl Desk {
    pub fn new(m: Model) -> (Arc<Self>, async_channel::Receiver<()>) {
        let (bell, news) = async_channel::bounded(1);
        (Arc::new(Self { model: Mutex::new(m), bell }), news)
    }
    pub fn read(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn change<T>(&self, f: impl FnOnce(&mut Model) -> T) -> T {
        let r = f(&mut self.read());
        // A full channel means the screen is told already.
        let _ = self.bell.try_send(());
        r
    }
}

pub enum Cmd {
    /// Orders or positions have moved.
    Sync,
    Expiry(i64),
    /// The user asks for another try.
    Retry,
    /// A socket was refused: a new login is needed.
    Refused,
    /// A day of the opened orders sheet.
    Past(Day),
}

const LOGIN: usize = 0;
const PRICES: usize = 1;
const ORDERS: usize = 2;
const INDEX: &str = "nse_cm|Nifty 50";

struct Engine {
    desk: Arc<Desk>,
    kotak: Kotak,
    store: Store,
    /// Instruments the price socket should carry.
    want: Arc<Mutex<BTreeSet<String>>>,
    cmds: Receiver<Cmd>,
    way: Sender<Cmd>,
}

/// Puts a day of the opened sheet on the screen; the live desk goes on behind it.
pub fn show(desk: &Desk, d: Day, candles: Vec<Candle>) -> Result<(), String> {
    let sheet = desk.read().sheet.clone().ok_or("no sheet is open")?;
    let past = Past::new(&sheet, d, candles)?;
    desk.change(|m| {
        m.past = Some(Arc::new(past));
        m.note.clear();
    });
    Ok(())
}

/// Goes live as soon as .env is complete; until then the desk stays as it is.
pub fn start(desk: Arc<Desk>, home: PathBuf, tell: Sender<Cmd>, cmds: Receiver<Cmd>) {
    thread::spawn(move || {
        let cfg = details(&desk, &home, &cmds, None);
        // Nothing made up may stay among the real numbers.
        desk.change(|m| *m = Model::default());
        let store = Store::new(&home);
        let e = Engine { desk, kotak: Kotak::new(cfg.clone()), store, want: Arc::default(), cmds, way: tell };
        e.run(cfg.ucc, &home);
    });
}
/// Waits for a complete .env, saved after `refused`. A click on Login opens it.
fn details(desk: &Desk, home: &Path, cmds: &Receiver<Cmd>, refused: Option<SystemTime>) -> Config {
    let mut told = String::new();
    loop {
        if refused.is_none() || kotak::saved(home) != refused {
            match Config::read(home) {
                Ok(Some(c)) => return c,
                Ok(None) => {}
                Err(e) if e != told => {
                    told.clone_from(&e);
                    desk.change(|m| m.note = format!("{e}. Click Login to fill it in."));
                }
                Err(_) => {}
            }
        }
        if let Ok(Cmd::Retry) = cmds.recv_timeout(Duration::from_secs(1)) {
            let s = match kotak::open_details(home) {
                Ok(()) => "Fill in your details in Notepad and save (Ctrl+S). The login then starts by itself.".into(),
                Err(e) => format!("The file .env cannot be opened: {e}"),
            };
            desk.change(|m| m.note = s);
        }
    }
}

impl Engine {
    fn link(&self, i: usize, l: Link) {
        self.desk.change(|m| m.links[i] = l);
    }
    fn note(&self, s: impl Into<String>) {
        let s = s.into();
        self.desk.change(|m| m.note = s);
    }

    /// Shows a problem of one part, or takes its line away once that part works again.
    fn tell(&self, part: &str, r: Result<(), Fail>) {
        match r {
            Err(e) => self.note(format!("{part}: {e}")),
            Ok(()) if self.desk.read().note.starts_with(part) => self.note(""),
            Ok(()) => {}
        }
    }

    fn run(mut self, mut ucc: String, home: &Path) {
        self.desk.change(|m| m.events = self.store.events());
        let mut wait = 5;
        loop {
            self.link(LOGIN, Link::Trying);
            let (began, saved) = (Instant::now(), kotak::saved(home));
            let s = match self.kotak.login() {
                Ok(s) => s,
                Err(e) => {
                    self.link(LOGIN, Link::Failed);
                    if matches!(e, Fail::Away(_)) {
                        self.note(format!("{e}. Trying again in {wait} seconds."));
                        self.pause(Duration::from_secs(wait));
                        wait = (wait * 2).min(120);
                    } else {
                        // Wrong details: trying on by itself could lock the account.
                        self.note(format!("{e}. Click Login to correct the details, then save them."));
                        let cfg = details(&self.desk, home, &self.cmds, saved);
                        ucc.clone_from(&cfg.ucc);
                        self.kotak = Kotak::new(cfg);
                    }
                    continue;
                }
            };
            wait = 5;
            self.link(LOGIN, Link::On);
            self.note("");
            let stop = Arc::new(AtomicBool::new(false));
            let sockets = [self.prices(&ucc, &s, &stop), self.news(&s, &stop)];
            self.work(&s);
            stop.store(true, Ordering::Relaxed);
            for t in sockets {
                let _ = t.join();
            }
            // Never log in more than once a minute, whatever happens.
            self.link(LOGIN, Link::Trying);
            sleep(Duration::from_secs(60).saturating_sub(began.elapsed()));
        }
    }
    fn pause(&self, d: Duration) {
        let end = Instant::now() + d;
        while let Ok(c) = self.cmds.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if matches!(c, Cmd::Retry) {
                break;
            }
        }
    }

    /// Runs until the session ends.
    fn work(&self, s: &Session) {
        let every = Duration::from_secs;
        // When each part is due next. One that failed is tried again soon.
        let (mut book, mut chain, mut history, mut point) =
            (Instant::now(), Instant::now(), Instant::now(), Instant::now());
        let next = |r: &Result<(), Fail>| Instant::now() + every(if r.is_ok() { 300 } else { 15 });
        loop {
            // Candles first: the index price at an older trade is looked up in them.
            if Instant::now() >= history {
                let r = self.history(s);
                history = next(&r);
                self.tell("Nifty candles", r);
            }
            if Instant::now() >= chain {
                let r = self.chain(s);
                chain = next(&r);
                self.tell("Option chain", r);
            }
            if Instant::now() >= book {
                book = Instant::now() + every(30);
                match self.sync(s) {
                    Err(Fail::Session) => return,
                    r => self.tell("Orders and positions", r),
                }
            }
            if point.elapsed() >= every(5) {
                point = Instant::now();
                self.sample();
            }
            match self.cmds.recv_timeout(Duration::from_millis(500)) {
                Ok(Cmd::Sync) => {
                    // One order sends several messages; wait for the rest of them.
                    sleep(Duration::from_millis(250));
                    let mut others = Vec::new();
                    while let Ok(c) = self.cmds.try_recv() {
                        if !matches!(c, Cmd::Sync) {
                            others.push(c);
                        }
                    }
                    others.into_iter().for_each(|c| drop(self.way.send(c)));
                    book = Instant::now();
                }
                Ok(Cmd::Expiry(d)) => {
                    self.desk.change(|m| {
                        if m.expiry != d {
                            m.expiry = d;
                            m.rows.clear();
                        }
                    });
                    chain = Instant::now();
                }
                Ok(Cmd::Refused) => return,
                Ok(Cmd::Past(d)) => self.past(s, d),
                Ok(Cmd::Retry) => (book, chain, history) = (Instant::now(), Instant::now(), Instant::now()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn history(&self, s: &Session) -> Result<(), Fail> {
        let today = time::day(time::now());
        let new = self.kotak.candles(s, INDEX, today - 7, today)?;
        self.desk.change(|m| {
            let end = new.last().map_or(0, |c| c.t);
            // The running minute was built here from live prices.
            let live: Vec<_> = m.candles.iter().filter(|c| c.t > end).copied().collect();
            let days: BTreeSet<i64> = new.iter().map(|c| time::day(c.t)).collect();
            if m.spot <= 0. {
                m.spot = new.last().map_or(0., |c| c.c);
            }
            if m.prev_close <= 0.
                && let Some(d) = days.iter().rev().nth(1)
            {
                m.prev_close = new.iter().rfind(|c| time::day(c.t) == *d).map_or(0., |c| c.c);
            }
            m.candles = new;
            m.candles.extend(live);
        });
        let day = self.desk.read().session();
        if self.desk.read().samples.is_empty() {
            let old = self.store.samples(day);
            self.desk.change(|m| m.samples = old);
        }
        Ok(())
    }

    fn past(&self, s: &Session, d: Day) {
        let r = self.kotak.candles(s, d.index.key, d.day - 7, d.day).map_err(|e| e.to_string());
        let r = r.and_then(|c| {
            // A finished day never changes, so it is asked for only once.
            if d.day < time::day(time::now()) {
                let _ = self.store.save_candles(d.index.name, d.day, &c);
            }
            show(&self.desk, d, c)
        });
        if let Err(e) = r {
            self.note(format!("That day cannot be shown: {e}"));
        }
    }

    fn chain(&self, s: &Session) -> Result<(), Fail> {
        let days = self.kotak.expiries(s)?;
        let now = time::now();
        let live = |d: &i64| d * time::DAY + time::CLOSE > now;
        let expiry = self.desk.change(|m| {
            m.expiries = days.into_iter().filter(live).collect();
            if !m.expiries.contains(&m.expiry) {
                m.expiry = m.expiries.first().copied().unwrap_or(0);
            }
            m.expiry
        });
        if expiry == 0 {
            return Err(Fail::Said("no expiry dates".into()));
        }
        let (rows, quotes) = self.kotak.chain(s, expiry)?;
        self.desk.change(|m| {
            if m.expiry != expiry {
                return;
            }
            m.rows = rows;
            for (k, q) in quotes {
                // What the socket has sent is newer.
                m.quotes.entry(k).or_insert(q);
            }
        });
        self.wanted();
        Ok(())
    }
    /// The chain and every open position go to the price socket.
    fn wanted(&self) {
        let m = self.desk.read();
        let mut all: BTreeSet<String> = m.rows.iter().flat_map(|r| r.key.iter().flatten().cloned()).collect();
        all.extend(m.positions.iter().filter(|p| p.net() != 0.).map(|p| p.key.clone()));
        *self.want.lock().unwrap_or_else(|e| e.into_inner()) = all;
    }

    /// Reads all books again and records what is new.
    fn sync(&self, s: &Session) -> Result<(), Fail> {
        let k = &self.kotak;
        let (orders, trades, positions) = (k.orders(s)?, k.trades(s)?, k.positions(s)?);
        // Last, so the margin includes the trades above.
        let funds = k.funds(s);
        let fresh = self.desk.change(|m| {
            let fills = read_fills(&trades, &orders);
            m.positions = positions;
            m.orders = orders;
            m.orders.sort_by_key(|o| std::cmp::Reverse(o.time));
            if let Ok(f) = &funds {
                m.funds = Some(*f);
            }
            m.record(fills)
        });
        self.tell("Margin", funds.map(|_| ()));
        self.wanted();
        if let Err(e) = self.store.save_events(&fresh) {
            self.note(format!("The trades could not be saved: {e}"));
        }
        Ok(())
    }
    fn sample(&self) {
        // Delta needs live prices.
        if self.desk.read().links[PRICES] != Link::On || time::weekday(time::day(time::now())) > 4 {
            return;
        }
        if let Some(v) = self.desk.change(Model::sample)
            && let Err(e) = self.store.save_sample(&v)
        {
            self.note(format!("Delta could not be saved: {e}"));
        }
    }

    /// Runs one socket for the whole session, connecting again whenever it drops.
    fn keep(
        &self,
        which: usize,
        stop: &Arc<AtomicBool>,
        one: impl Fn(&Desk, &AtomicBool) -> End + Send + 'static,
    ) -> thread::JoinHandle<()> {
        let (desk, stop, tell) = (self.desk.clone(), stop.clone(), self.way.clone());
        thread::spawn(move || {
            let mut wait = 1;
            while !stop.load(Ordering::Relaxed) {
                desk.change(|m| m.links[which] = Link::Trying);
                let began = Instant::now();
                let end = one(&desk, &stop);
                if began.elapsed() > Duration::from_secs(60) {
                    wait = 1;
                }
                desk.change(|m| m.links[which] = if matches!(end, End::Stopped) { Link::Off } else { Link::Failed });
                match end {
                    End::Stopped => return,
                    End::Refused => {
                        let _ = tell.send(Cmd::Refused);
                        return;
                    }
                    End::Lost(why) => {
                        eprintln!("{}: {why}", if which == PRICES { "Price socket" } else { "Order socket" });
                    }
                }
                let until = Instant::now() + Duration::from_secs(wait);
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    sleep(Duration::from_millis(100));
                }
                wait = (wait * 2).min(30);
            }
        })
    }

    fn prices(&self, ucc: &str, s: &Session, stop: &Arc<AtomicBool>) -> thread::JoinHandle<()> {
        let (url, hello, want) = (s.feed.clone(), feed::hello(ucc, &s.sid, &s.token), self.want.clone());
        self.keep(PRICES, stop, move |desk, stop| match prices(desk, stop, &url, &hello, &want) {
            Ok(e) => e,
            Err(e) => End::Lost(e),
        })
    }
    fn news(&self, s: &Session, stop: &Arc<AtomicBool>) -> thread::JoinHandle<()> {
        let (url, hello, tell) = (s.news.clone(), feed::hello_orders(&s.sid, &s.token), self.way.clone());
        self.keep(ORDERS, stop, move |desk, stop| match news(desk, stop, &url, &hello, &tell) {
            Ok(e) => e,
            Err(e) => End::Lost(e),
        })
    }
}

fn prices(
    desk: &Desk,
    stop: &AtomicBool,
    url: &str,
    hello: &str,
    want: &Mutex<BTreeSet<String>>,
) -> Result<End, String> {
    let mut ws = Socket::open(url)?;
    ws.send(hello.into())?;
    let (mut div, mut ready, mut have) = (feed::Dividers::new(), false, BTreeSet::new());
    let (began, mut looked) = (Instant::now(), Instant::now());
    while !stop.load(Ordering::Relaxed) {
        match ws.read()? {
            Some(Message::Text(t)) => {
                let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
                match v["message_code"].as_i64() {
                    Some(1120) => return Ok(End::Refused),
                    Some(1117 | 1119) => {
                        if v["format"] == "native_fallback" {
                            return Err("Kotak offered another price format".into());
                        }
                        let d = feed::dividers(&v);
                        if !d.is_empty() {
                            div = d;
                        }
                        if !ready {
                            ready = true;
                            ws.send(feed::subscribe("subscribeIndices", &[INDEX.into()]))?;
                        }
                    }
                    _ => {}
                }
            }
            Some(Message::Binary(b)) => {
                let ticks = feed::decode(&b, &div);
                if !ticks.is_empty() {
                    desk.change(|m| {
                        // On only once prices really come.
                        m.links[PRICES] = Link::On;
                        for t in ticks {
                            match t {
                                Tick::Index { name, value, close } => {
                                    if name.eq_ignore_ascii_case("Nifty 50") {
                                        if close > 0. {
                                            m.prev_close = close;
                                        }
                                        m.tick(value);
                                    }
                                }
                                t => feed::apply(&mut m.quotes, t),
                            }
                        }
                    });
                }
            }
            _ => {}
        }
        if !ready && began.elapsed() > Duration::from_secs(15) {
            return Err("no answer to the login message".into());
        }
        if ready && looked.elapsed() > Duration::from_millis(200) {
            looked = Instant::now();
            let want = want.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let [add, drop] = feed::change(&have, &want);
            if !drop.is_empty() {
                ws.send(feed::subscribe("unsubscribeScrips", &drop))?;
            }
            if !add.is_empty() {
                ws.send(feed::subscribe("subscribeScrips", &add))?;
            }
            have = want;
        }
    }
    Ok(End::Stopped)
}

fn news(desk: &Desk, stop: &AtomicBool, url: &str, hello: &str, tell: &Sender<Cmd>) -> Result<End, String> {
    let mut ws = Socket::open(url)?;
    ws.send(hello.into())?;
    while !stop.load(Ordering::Relaxed) {
        let Some(Message::Text(t)) = ws.read()? else { continue };
        let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
        match v["type"].as_str() {
            Some("cn") => {
                if v["ak"] != "ok" {
                    return Ok(End::Refused);
                }
                desk.change(|m| m.links[ORDERS] = Link::On);
                // Whatever happened while the line was down.
                let _ = tell.send(Cmd::Sync);
            }
            Some("order") => {
                // Shown at once; the full re-read follows.
                let d = &v["data"];
                desk.change(|m| {
                    let id = d["nOrdNo"].as_str().unwrap_or_default();
                    if let Some(o) = m.orders.iter_mut().find(|o| o.id == id) {
                        if let Some(w) = d["ordSt"].as_str() {
                            (o.words, o.phase) = (w.into(), Phase::of(w));
                        }
                        o.filled = o.filled.max(num(&d["fldQty"]));
                        if num(&d["avgPrc"]) > 0. {
                            o.avg = num(&d["avgPrc"]);
                        }
                    }
                });
                let _ = tell.send(Cmd::Sync);
            }
            Some("position") => drop(tell.send(Cmd::Sync)),
            _ => {}
        }
    }
    Ok(End::Stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Act;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        sync::atomic::AtomicUsize,
    };
    use tungstenite::accept;

    /// The answers of Kotak's own pages, cut short.
    fn answer(path: &str, trades: usize) -> String {
        let day = time::day(time::now());
        let iso = time::iso(day);
        // The first expiry of the chain.
        let expiry = time::iso(day + 2);
        let leg = |tok: u32, k: u32| {
            format!(
                r#"{{"inst":{{"neoSymbol":"nse_fo|{tok}","strkPrc":"{k}"}},"quote":{{"ltp":"90.00"}},"oi":{{"cur":"6500"}}}}"#
            )
        };
        let hms = time::hms(time::now());
        let order = |id: usize, side: &str| {
            format!(
                r#"{{"nOrdNo":"{id}","trdSym":"NIFTY26DEC26100CE","sym":"NIFTY","optTp":"CE","stkPrc":"26100.00","trnsTp":"{side}","lotSz":"65","qty":130,"fldQty":130,"avgPrc":"90.00","prc":"90.00","ordSt":"complete","rejRsn":"--","ordDtTm":"{iso} {hms}","exSeg":"nse_fo","tok":"101","expDt":"{expiry}"}}"#
            )
        };
        let trade = |id: usize, side: &str| {
            format!(
                r#"{{"nOrdNo":"{id}","trdSym":"NIFTY26DEC26100CE","sym":"NIFTY","optTp":"CE","stkPrc":"26100.00","trnsTp":"{side}","lotSz":"65","fldQty":130,"avgPrc":"90.00","flDt":"{iso}","flTm":"{hms}","expDt":"{expiry}"}}"#
            )
        };
        let both = |f: &dyn Fn(usize, &str) -> String| [f(1, "S"), f(2, "B")][..trades].join(",");
        if path.contains("expiries") {
            format!(r#"{{"expiries":["{}","{}"]}}"#, time::iso(day + 2), time::iso(day + 9))
        } else if path.contains("option-chain") {
            format!(r#"{{"call":[{},{}],"put":[{}]}}"#, leg(101, 26100), leg(103, 26150), leg(102, 26100))
        } else if path.contains("historical") {
            let at = time::hm(time::now());
            format!(r#"{{"data":{{"candles":[["{iso}T{at}:00+0530",26000,26010,25990,26005,1,1]]}}}}"#)
        } else if path.contains("quick/user/orders") {
            format!(r#"{{"stat":"Ok","stCode":200,"data":[{}]}}"#, both(&order))
        } else if path.contains("quick/user/trades") {
            format!(r#"{{"stat":"Ok","stCode":200,"data":[{}]}}"#, both(&trade))
        } else if path.contains("quick/user/positions") {
            let bought = if trades == 2 { ("130", "11700") } else { ("0", "0") };
            format!(
                r#"{{"stat":"ok","stCode":200,"data":[{{"exSeg":"nse_fo","tok":"101","trdSym":"NIFTY26DEC26100CE","sym":"NIFTY","optTp":"CE","stkPrc":"26100.00","lotSz":"65","flSellQty":"130","sellAmt":"11700","flBuyQty":"{}","buyAmt":"{}","expDt":"{expiry}","prod":"NRML"}}]}}"#,
                bought.0, bought.1
            )
        } else if path.contains("quick/user/limits") {
            format!(
                r#"{{"stat":"Ok","stCode":200,"Net":"900000.50","MarginUsed":"{}"}}"#,
                if trades == 2 { 0 } else { 210_000 }
            )
        } else {
            panic!("asked for {path}")
        }
    }
    fn http(mut s: TcpStream, trades: usize) {
        let (mut got, mut b) = (Vec::new(), [0; 4096]);
        loop {
            let n = s.read(&mut b).unwrap_or(0);
            got.extend(&b[..n]);
            let t = String::from_utf8_lossy(&got).to_string();
            let body = t.split_once("\r\n\r\n").map(|p| p.1.len());
            let want = t
                .to_ascii_lowercase()
                .split("content-length: ")
                .nth(1)
                .map_or(0, |l| l.split("\r\n").next().unwrap().parse::<usize>().unwrap());
            if n == 0 || body.is_some_and(|b| b >= want) {
                let path = t.split(' ').nth(1).unwrap_or_default();
                assert!(path.contains("market-data") || t.to_ascii_lowercase().contains("sid: s1"), "{t}");
                let a = answer(path, trades);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length";
                let _ = write!(s, "{head}: {}\r\n\r\n{a}", a.len());
                return;
            }
        }
    }
    fn index(v: i32) -> Vec<u8> {
        let mut p = vec![0u8; 87];
        p[0] = 87;
        p[2..4].copy_from_slice(&7207u16.to_le_bytes());
        p[4] = 1;
        p[17..21].copy_from_slice(&2_590_000i32.to_le_bytes());
        p[29..33].copy_from_slice(&v.to_le_bytes());
        p[66..74].copy_from_slice(b"Nifty 50");
        p
    }
    fn wait(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !f() {
            assert!(Instant::now() < end, "waited in vain: {what}");
            sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn details_are_waited_for() {
        let dir = std::env::temp_dir().join(format!("niftydesk-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".env");
        let full =
            "KOTAK_ACCESS_TOKEN=a\nKOTAK_MOBILE=m\nKOTAK_UCC=u\nKOTAK_MPIN=1\nKOTAK_TOTP_SECRET=GEZDGNBVGY3TQOJQ";
        let (desk, _bell) = Desk::new(Model::default());
        let (_way, cmds) = std::sync::mpsc::channel();
        let (d, h) = (desk.clone(), dir.clone());
        let t = thread::spawn(move || {
            assert_eq!(details(&d, &h, &cmds, None).ucc, "u");
            // Refused: the same file does not go out again, a newly saved one does.
            details(&d, &h, &cmds, kotak::saved(&h)).ucc
        });
        std::fs::write(&file, full.replace("MPIN=1", "MPIN=")).unwrap();
        wait("the missing part to be named", || desk.read().note.contains("KOTAK_MPIN is missing"));
        std::fs::write(&file, full).unwrap();
        sleep(Duration::from_millis(2500));
        assert!(!t.is_finished());
        std::fs::write(&file, full.replace("UCC=u", "UCC=v")).unwrap();
        assert_eq!(t.join().unwrap(), "v");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs the whole engine, except the login, against a Kotak made here on this computer.
    #[test]
    fn a_session() {
        let trades = Arc::new(AtomicUsize::new(1));
        let port = || {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let p = l.local_addr().unwrap().port();
            (l, p)
        };
        let ((web, a), (feed, b), (news, c)) = (port(), port(), port());
        let n = trades.clone();
        thread::spawn(move || {
            for s in web.incoming().flatten() {
                let n = n.load(Ordering::SeqCst);
                thread::spawn(move || http(s, n));
            }
        });
        let asked = Arc::new(Mutex::new(String::new()));
        let (heard, connections) = (asked.clone(), Arc::new(AtomicUsize::new(0)));
        let count = connections.clone();
        thread::spawn(move || {
            for s in feed.incoming().flatten() {
                let mut ws = accept(s).unwrap();
                let hello = ws.read().unwrap().to_text().unwrap().to_string();
                assert!(hello.contains(r#""auth":"s1""#) && hello.contains(r#""token":"t1""#), "{hello}");
                ws.send(Message::text(r#"{"message_code":1117,"exchanges":{"nse_cm":{"divider":100}}}"#)).unwrap();
                for _ in 0..2 {
                    heard.lock().unwrap().push_str(ws.read().unwrap().to_text().unwrap());
                }
                let first = count.fetch_add(1, Ordering::SeqCst) == 0;
                ws.send(Message::binary(index(if first { 2_601_000 } else { 2_602_000 }))).unwrap();
                if !first {
                    // The first line drops at once; this one stays.
                    while ws.read().is_ok() {}
                }
            }
        });
        let (order, orders) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            let mut ws = accept(news.accept().unwrap().0).unwrap();
            assert_eq!(ws.read().unwrap().to_text().unwrap(), "{type:cn,Authorization:t1,Sid:s1,src:WEB}");
            ws.send(Message::text(r#"{"ak":"ok","type":"cn"}"#)).unwrap();
            orders.recv().unwrap();
            ws.send(Message::text(r#"{"type":"order","data":{"nOrdNo":"2","ordSt":"complete"}}"#)).unwrap();
            while ws.read().is_ok() {}
        });

        let dir = std::env::temp_dir().join(format!("niftydesk-{}", std::process::id()));
        let cfg = "KOTAK_ACCESS_TOKEN=a\nKOTAK_MOBILE=m\nKOTAK_UCC=u\nKOTAK_MPIN=1\nKOTAK_TOTP_SECRET=GEZDGNBVGY3TQOJQ";
        let (desk, _bell) = Desk::new(Model::default());
        let (way, cmds) = std::sync::mpsc::channel();
        let e = Engine {
            desk: desk.clone(),
            kotak: Kotak::new(Config::parse(cfg).unwrap()),
            store: Store::new(&dir),
            want: Arc::default(),
            cmds,
            way: way.clone(),
        };
        let s = Session {
            base: format!("http://127.0.0.1:{a}"),
            token: "t1".into(),
            sid: "s1".into(),
            feed: format!("ws://127.0.0.1:{b}"),
            news: format!("ws://127.0.0.1:{c}"),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let sockets = [e.prices("u", &s, &stop), e.news(&s, &stop)];
        let work = thread::spawn(move || {
            e.work(&s);
            e.store.events()
        });

        wait("the first trade", || desk.read().events.len() == 1);
        wait("prices again after the line dropped", || desk.read().spot == 26020.);
        {
            let m = desk.read();
            assert_eq!((m.rows.len(), m.expiries.len(), m.lots_at(26100., true)), (2, 2, Some(-2.)));
            assert_eq!((m.prev_close, m.funds.unwrap().used), (25900., 210_000.));
            assert_eq!((m.links[PRICES], m.links[ORDERS]), (Link::On, Link::On));
            assert_eq!(m.note, "");
        }
        let text = asked.lock().unwrap().clone();
        assert!(text.contains("subscribeIndices") && text.contains("nse_fo|101,nse_fo|102,nse_fo|103"), "{text}");

        // An order fills: only the order socket tells, long before the next regular look.
        trades.store(2, Ordering::SeqCst);
        order.send(()).unwrap();
        let began = Instant::now();
        wait("the exit", || desk.read().events.len() == 2);
        assert!(began.elapsed() < Duration::from_secs(4), "took {:?}", began.elapsed());
        {
            let m = desk.read();
            let e = &m.events[1];
            assert_eq!((e.act, e.lots(), e.margin), (Act::Exit, 2., Some(0.)));
            assert!(e.spot.is_some());
            assert_eq!((m.count(Phase::Filled), m.lots_at(26100., true)), (2, None));
        }
        way.send(Cmd::Refused).unwrap();
        assert_eq!(work.join().unwrap().len(), 2, "both trades are in the file");
        stop.store(true, Ordering::SeqCst);
        for t in sockets {
            t.join().unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
