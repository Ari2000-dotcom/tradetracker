//! Kotak Neo over HTTPS: login, books, funds, chain and candles. This app never places, changes or cancels an order.
use crate::{
    model::{Candle, Fill, Funds, Kind, Order, Phase, Position, Quote, Row},
    time,
};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

const LOGIN: &str = "https://mis.kotaksecurities.com";

#[derive(Clone)]
pub struct Config {
    access: String,
    mobile: String,
    pub ucc: String,
    mpin: String,
    secret: Vec<u8>,
}
impl Config {
    /// Ok(None) when there is no .env at all; an error names what is missing, never a value.
    pub fn read(home: &Path) -> Result<Option<Self>, String> {
        let Ok(text) = std::fs::read_to_string(home.join(".env")) else { return Ok(None) };
        Self::parse(&text).map(Some)
    }
    pub fn parse(text: &str) -> Result<Self, String> {
        let get = |name: &str| {
            text.trim_start_matches('\u{feff}')
                .lines()
                .filter_map(|l| l.trim().split_once('='))
                .find(|(k, _)| k.trim() == name)
                .map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{name} is missing in .env"))
        };
        Ok(Self {
            access: get("KOTAK_ACCESS_TOKEN")?,
            mobile: get("KOTAK_MOBILE")?,
            ucc: get("KOTAK_UCC")?,
            mpin: get("KOTAK_MPIN")?,
            secret: base32(&get("KOTAK_TOTP_SECRET")?).ok_or("KOTAK_TOTP_SECRET in .env is not a valid setup key")?,
        })
    }
}
/// When .env was last saved.
pub fn saved(home: &Path) -> Option<SystemTime> {
    std::fs::metadata(home.join(".env")).ok()?.modified().ok()
}
/// Opens .env in Notepad, made from the empty form if there is none yet.
pub fn open_details(home: &Path) -> std::io::Result<()> {
    let file = home.join(".env");
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
        Ok(mut f) => std::io::Write::write_all(&mut f, include_bytes!("../.env.example"))?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    std::process::Command::new("notepad.exe").arg(file).spawn().map(drop)
}
fn base32(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut hold, mut bits) = (Vec::new(), 0u32, 0);
    for c in s.chars().filter(|c| !matches!(c, ' ' | '-' | '=')) {
        let v = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(c.to_ascii_uppercase())? as u32;
        hold = (hold << 5 | v) & 0xffff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((hold >> bits) as u8);
        }
    }
    (out.len() >= 10).then_some(out)
}
fn totp(secret: &[u8], unix: i64) -> String {
    let mut m = Hmac::<Sha1>::new_from_slice(secret).expect("any length is fine");
    m.update(&(unix / 30).to_be_bytes());
    let h = m.finalize().into_bytes();
    let i = (h[19] & 15) as usize;
    let v = u32::from_be_bytes([h[i] & 127, h[i + 1], h[i + 2], h[i + 3]]);
    format!("{:06}", v % 1_000_000)
}

#[derive(Debug, Clone)]
pub enum Fail {
    /// The session is not valid (any more).
    Session,
    /// Kotak answered and said no.
    Said(String),
    /// No usable answer.
    Away(String),
}
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Session => write!(f, "The Kotak session has ended"),
            Self::Said(s) => write!(f, "Kotak: {s}"),
            Self::Away(s) => write!(f, "No answer from Kotak: {s}"),
        }
    }
}

/// Marked as old only because it lacks post-quantum keys, which Kotak does not ask for.
#[allow(deprecated)]
pub fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[derive(Clone)]
pub struct Session {
    pub base: String,
    pub token: String,
    pub sid: String,
    pub feed: String,
    pub news: String,
}

#[derive(Clone)]
pub struct Kotak {
    web: ureq::Agent,
    cfg: Config,
    /// When the last call left: at most 8 a second, below Kotak's 10.
    last: Arc<Mutex<Instant>>,
    /// The same for each market data page: a second candle call within the same second is refused.
    pages: Arc<Mutex<HashMap<String, Instant>>>,
}

pub fn num(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().replace(',', "").parse().ok())
        .filter(|n: &f64| n.is_finite())
        .unwrap_or(0.)
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
fn reason(v: &Value) -> String {
    ["emsg", "errMsg", "message", "description"]
        .iter()
        .map(|k| text(&v[*k]))
        .chain([text(&v["fault"]["message"]), text(&v["error"][0]["message"])])
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}
/// Judges an answer. Kotak also reports errors inside a 200, and an empty book as an error.
fn judge(status: u16, body: &str) -> Result<Value, Fail> {
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) if status == 401 || status == 403 => return Err(Fail::Session),
        Err(_) => return Err(Fail::Away(format!("HTTP {status}"))),
    };
    let (code, why) = (num(&v["stCode"]) as i64, reason(&v));
    if status == 401 || code == 1003 || code == 401 {
        return Err(Fail::Session);
    }
    let bad = ["stat", "status"].iter().any(|k| {
        let s = text(&v[*k]).to_ascii_lowercase();
        matches!(s.as_str(), "not_ok" | "error" | "notok")
    });
    if why.to_ascii_lowercase().contains("no data") {
        return Ok(json!({ "data": [] }));
    }
    if status == 429 {
        return Err(Fail::Away("too many requests, trying again shortly".into()));
    }
    if status >= 500 || status == 424 {
        return Err(Fail::Away(if why.is_empty() { format!("HTTP {status}") } else { why }));
    }
    if status >= 400 || bad {
        return Err(Fail::Said(if why.is_empty() { format!("error {}", status.max(code as u16)) } else { why }));
    }
    Ok(v)
}

enum Key<'a> {
    Access,
    Session(&'a Session),
}

impl Kotak {
    pub fn new(cfg: Config) -> Self {
        let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::new(crypto())).build();
        let web = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Self { web, cfg, last: Arc::new(Mutex::new(Instant::now())), pages: Arc::default() }
    }
    fn pace(&self) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        std::thread::sleep(Duration::from_millis(125).saturating_sub(last.elapsed()));
        *last = Instant::now();
    }
    fn pace_page(&self, path: &str) {
        let page = path.split('?').next().unwrap_or(path);
        let mut pages = self.pages.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = pages.get(page) {
            std::thread::sleep(Duration::from_millis(1200).saturating_sub(t.elapsed()));
        }
        pages.insert(page.into(), Instant::now());
    }
    fn finish(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Fail> {
        let mut r = r.map_err(|e| Fail::Away(e.to_string()))?;
        let status = r.status().as_u16();
        let body = r.body_mut().read_to_string().map_err(|e| Fail::Away(e.to_string()))?;
        judge(status, &body)
    }
    fn get(&self, s: &Session, path: &str, key: Key) -> Result<Value, Fail> {
        if matches!(key, Key::Access) {
            self.pace_page(path);
        }
        self.pace();
        let r = self.web.get(format!("{}/{path}", s.base)).header("accept", "application/json");
        let r = match key {
            Key::Access => r.header("Authorization", &self.cfg.access).header("Content-Type", "application/json"),
            Key::Session(s) => r.header("Auth", &s.token).header("Sid", &s.sid).header("neo-fin-key", "neotradeapi"),
        };
        Self::finish(r.call())
    }
    fn post(&self, s: &Session, path: &str, data: &Value) -> Result<Value, Fail> {
        self.pace();
        let r = self
            .web
            .post(format!("{}/{path}", s.base))
            .header("accept", "application/json")
            .header("Auth", &s.token)
            .header("Sid", &s.sid)
            .header("neo-fin-key", "neotradeapi")
            .header("Content-Type", "application/x-www-form-urlencoded");
        Self::finish(r.send(format!("jData={}", encode(&data.to_string()))))
    }

    pub fn login(&self) -> Result<Session, Fail> {
        let step = |path: &str, body: Value, view: Option<(&str, &str)>| {
            self.pace();
            let mut r = self
                .web
                .post(format!("{LOGIN}/login/1.0/{path}"))
                .header("Authorization", &self.cfg.access)
                .header("neo-fin-key", "neotradeapi")
                .header("Content-Type", "application/json");
            if let Some((sid, token)) = view {
                r = r.header("sid", sid).header("Auth", token);
            }
            let v = match Self::finish(r.send(body.to_string())) {
                Err(Fail::Session) => {
                    return Err(Fail::Said("the login was refused. Check the details in .env".into()));
                }
                v => v?,
            };
            let d = v["data"].clone();
            if text(&d["token"]).is_empty() || text(&d["sid"]).is_empty() {
                let why = reason(&v);
                return Err(Fail::Said(if why.is_empty() { "the login gave no session".into() } else { why }));
            }
            Ok(d)
        };
        let code = totp(&self.cfg.secret, time::unix());
        let one =
            step("tradeApiLogin", json!({"mobileNumber": self.cfg.mobile, "ucc": self.cfg.ucc, "totp": code}), None)?;
        let (sid, token) = (text(&one["sid"]), text(&one["token"]));
        let two = step("tradeApiValidate", json!({"mpin": self.cfg.mpin}), Some((&sid, &token)))?;
        let base = text(&two["baseUrl"]).trim_end_matches('/').to_string();
        if !base.starts_with("https://") {
            return Err(Fail::Said("the login gave no address for the next calls".into()));
        }
        let host = base.trim_start_matches("https://").split('/').next().unwrap_or_default().to_string();
        let feed = text(&two["feedUrl"]);
        let feed = if feed.is_empty() { "wss://sfeed.kotaksecurities.com/apifeed".into() } else { feed };
        Ok(Session {
            feed: feed.replacen("https://", "wss://", 1),
            news: format!("wss://{host}/realtime"),
            token: text(&two["token"]),
            sid: text(&two["sid"]),
            base,
        })
    }

    pub fn expiries(&self, s: &Session) -> Result<Vec<i64>, Fail> {
        let v = data(self.get(s, "market-data/1.0/watchlist/expiries?underlying=NIFTY&exchange=nse_fo", Key::Access))?;
        Ok(v["expiries"].as_array().into_iter().flatten().filter_map(|d| time::parse_day(d.as_str()?)).collect())
    }
    pub fn chain(&self, s: &Session, expiry: i64) -> Result<(Vec<Row>, HashMap<String, Quote>), Fail> {
        let path = format!(
            "market-data/1.0/watchlist/option-chain?exchange=nse_fo&underlying=NIFTY&expiry={}&count=60",
            time::iso(expiry)
        );
        let c = read_chain(&data(self.get(s, &path, Key::Access))?);
        // An answer that cannot be read must not look like an empty chain.
        if c.0.is_empty() { Err(Fail::Said("the answer has no strikes in it".into())) } else { Ok(c) }
    }
    /// One-minute candles of the index. Kotak knows it by name only, not by a number.
    /// One-minute candles of an index, by its name: "nse_cm|Nifty 50".
    pub fn candles(&self, s: &Session, key: &str, from: i64, to: i64) -> Result<Vec<Candle>, Fail> {
        let path = format!(
            "market-data/1.0/historical/details?neosymbol={}&fromdate={}&todate={}&interval=1min",
            encode(key),
            time::iso(from),
            time::iso(to)
        );
        let c = read_candles(&data(self.get(s, &path, Key::Access))?);
        if c.is_empty() { Err(Fail::Said(format!("no candles for {key}"))) } else { Ok(c) }
    }
    pub fn positions(&self, s: &Session) -> Result<Vec<Position>, Fail> {
        Ok(list(&self.get(s, "quick/user/positions", Key::Session(s))?).iter().map(read_position).collect())
    }
    pub fn orders(&self, s: &Session) -> Result<Vec<Order>, Fail> {
        Ok(list(&self.get(s, "quick/user/orders", Key::Session(s))?).iter().map(read_order).collect())
    }
    pub fn trades(&self, s: &Session) -> Result<Vec<Value>, Fail> {
        Ok(list(&self.get(s, "quick/user/trades", Key::Session(s))?).to_vec())
    }
    pub fn funds(&self, s: &Session) -> Result<Funds, Fail> {
        let at = time::now();
        let v = self.post(s, "quick/user/limits", &json!({"seg": "ALL", "exch": "ALL", "prod": "ALL"}))?;
        let v = if v["data"].is_object() { &v["data"] } else { &v };
        if v["MarginUsed"].is_null() && v["Net"].is_null() {
            return Err(Fail::Away("no funds in the answer".into()));
        }
        Ok(Funds { free: num(&v["Net"]), used: num(&v["MarginUsed"]), at })
    }
}
/// Market data calls use the access token only, so a refusal there says nothing about the session.
fn data(r: Result<Value, Fail>) -> Result<Value, Fail> {
    match r {
        Err(Fail::Session) => Err(Fail::Said("the access token was refused for market data".into())),
        r => r,
    }
}
fn list(v: &Value) -> &[Value] {
    v["data"].as_array().map_or(&[], Vec::as_slice)
}

/// Kotak really sends inst, strkPrc and oi.cur without an outer "data"; its pages show longer names inside "data".
fn read_chain(v: &Value) -> (Vec<Row>, HashMap<String, Quote>) {
    let (mut rows, mut quotes): (Vec<Row>, _) = (Vec::new(), HashMap::new());
    let v = if v["data"].is_object() { &v["data"] } else { v };
    let either = |o: &Value, a: &str, b: &str| if o[a].is_null() { o[b].clone() } else { o[a].clone() };
    for (i, side) in ["call", "put"].iter().enumerate() {
        for o in v[*side].as_array().into_iter().flatten() {
            let (at, q) = (either(o, "inst", "instrument"), &o["quote"]);
            let (key, strike) = (text(&at["neoSymbol"]), num(&either(&at, "strkPrc", "strikePrice")));
            if key.is_empty() || strike <= 0. {
                continue;
            }
            let oi = num(&either(&either(o, "oi", "openInterest"), "cur", "current"));
            quotes.insert(key.clone(), Quote { ltp: num(&q["ltp"]), oi, ..Default::default() });
            match rows.iter_mut().find(|r| r.strike == strike) {
                Some(r) => r.key[i] = Some(key),
                None => {
                    let mut r = Row { strike, ..Default::default() };
                    r.key[i] = Some(key);
                    rows.push(r);
                }
            }
        }
    }
    rows.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    (rows, quotes)
}
pub fn read_candles(v: &Value) -> Vec<Candle> {
    let one = |r: &Value| {
        let c = Candle { t: time::parse(r[0].as_str()?)?, o: num(&r[1]), h: num(&r[2]), l: num(&r[3]), c: num(&r[4]) };
        (c.l > 0. && c.h >= c.l).then_some(c)
    };
    let mut c: Vec<Candle> = v["data"]["candles"].as_array().into_iter().flatten().filter_map(one).collect();
    c.sort_by_key(|c| c.t);
    c.dedup_by_key(|c| c.t);
    c
}
fn kind(v: &Value) -> Kind {
    match text(&v["optTp"]).as_str() {
        "CE" => Kind::Call,
        "PE" => Kind::Put,
        _ if text(&v["type"]).starts_with("FUT")
            || text(&v["exSeg"]).ends_with("_fo") && text(&v["trdSym"]).ends_with("FUT") =>
        {
            Kind::Future
        }
        _ => Kind::Other,
    }
}
fn or_one(v: &Value) -> f64 {
    Some(num(v)).filter(|n| *n > 0.).unwrap_or(1.)
}
fn read_position(v: &Value) -> Position {
    let n = |k: &str| num(&v[k]);
    let segment = text(&v["exSeg"]);
    let carried = n("cfBuyQty") - n("cfSellQty");
    let factor = or_one(&v["multiplier"]) * or_one(&v["genNum"]) / or_one(&v["genDen"]) * or_one(&v["prcNum"])
        / or_one(&v["prcDen"]);
    Position {
        key: format!("{segment}|{}", text(&v["tok"])),
        symbol: text(&v["trdSym"]),
        under: text(&v["sym"]),
        strike: n("stkPrc"),
        kind: kind(v),
        expiry: time::parse_day(&text(&v["expDt"])).unwrap_or(0),
        lot: or_one(&v["lotSz"]),
        product: text(&v["prod"]),
        carried,
        carried_avg: if carried == 0. { 0. } else { (n("cfBuyAmt") - n("cfSellAmt")) / (carried * factor) },
        open_avg: None,
        buy_qty: n("cfBuyQty") + n("flBuyQty"),
        sell_qty: n("cfSellQty") + n("flSellQty"),
        buy_amt: n("cfBuyAmt") + n("buyAmt"),
        sell_amt: n("cfSellAmt") + n("sellAmt"),
        factor,
        cost_known: carried == 0. || segment.ends_with("_fo"),
        precision: (n("precision") as usize).clamp(2, 4),
    }
}
fn read_order(v: &Value) -> Order {
    let n = |k: &str| num(&v[k]);
    let words = text(&v["ordSt"]);
    let reason = text(&v["rejRsn"]);
    Order {
        id: text(&v["nOrdNo"]),
        symbol: text(&v["trdSym"]),
        under: text(&v["sym"]),
        strike: n("stkPrc"),
        kind: kind(v),
        expiry: time::parse_day(&text(&v["expDt"])).unwrap_or(0),
        lot: or_one(&v["lotSz"]),
        buy: text(&v["trnsTp"]) == "B",
        qty: n("qty"),
        filled: n("fldQty"),
        price: n("prc"),
        avg: n("avgPrc"),
        phase: Phase::of(&words),
        words,
        reason: if reason == "--" { String::new() } else { reason },
        time: time::parse(&text(&v["ordDtTm"])).unwrap_or(0),
    }
}
/// The trade book, one fill per order: quantities added up, price averaged, time of the last part.
pub fn read_fills(trades: &[Value], orders: &[Order]) -> Vec<Fill> {
    let mut by: HashMap<String, (Fill, f64)> = HashMap::new();
    for v in trades {
        let (id, qty) = (text(&v["nOrdNo"]), num(&v["fldQty"]));
        if id.is_empty() || qty <= 0. {
            continue;
        }
        let clock = time::parse(&format!("{} {}", text(&v["flDt"]), text(&v["flTm"])));
        let at = clock.or_else(|| time::parse(&text(&v["exTm"]))).unwrap_or(0);
        let (f, amount) = by.entry(id.clone()).or_insert_with(|| {
            let f = Fill {
                id,
                symbol: text(&v["trdSym"]),
                under: text(&v["sym"]),
                strike: num(&v["stkPrc"]),
                kind: kind(v),
                expiry: time::parse_day(&text(&v["expDt"])).unwrap_or(0),
                lot: or_one(&v["lotSz"]),
                buy: text(&v["trnsTp"]) == "B",
                ..Default::default()
            };
            (f, 0.)
        });
        f.qty += qty;
        f.time = f.time.max(at);
        *amount += qty * num(&v["avgPrc"]);
    }
    by.into_values()
        .map(|(mut f, amount)| {
            f.avg = amount / f.qty;
            if let Some(o) = orders.iter().find(|o| o.id == f.id) {
                if f.expiry == 0 {
                    f.expiry = o.expiry;
                }
                if f.kind == Kind::Other {
                    (f.kind, f.strike) = (o.kind, o.strike);
                }
                if f.lot == 1. {
                    f.lot = o.lot;
                }
            }
            f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn six_digit_code() {
        // RFC 6238, the last six digits.
        let key = base32("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        assert_eq!(key, b"12345678901234567890");
        assert_eq!(totp(&key, 59), "287082");
        assert_eq!(totp(&key, 1_111_111_109), "081804");
        assert!(base32("not a key!").is_none());
    }
    #[test]
    fn config() {
        let t = "# x\nKOTAK_ACCESS_TOKEN=a\nKOTAK_MOBILE=\"+91\"\nKOTAK_UCC=U\nKOTAK_MPIN=1\nKOTAK_TOTP_SECRET=GEZDGNBVGY3TQOJQ\n";
        assert_eq!(Config::parse(t).ok().unwrap().mobile, "+91");
        let e = Config::parse(&t.replace("KOTAK_MPIN=1", "KOTAK_MPIN=")).err().unwrap();
        assert_eq!(e, "KOTAK_MPIN is missing in .env");
    }
    #[test]
    fn answers() {
        assert!(matches!(judge(401, "{}"), Err(Fail::Session)));
        assert!(matches!(
            judge(200, r#"{"stat":"Not_Ok","emsg":"Invalid session","stCode":1003}"#),
            Err(Fail::Session)
        ));
        assert!(
            matches!(judge(200, r#"{"stat":"Not_Ok","emsg":"Bad","stCode":1009}"#), Err(Fail::Said(s)) if s == "Bad")
        );
        assert!(matches!(judge(502, "<html>"), Err(Fail::Away(_))));
        assert!(list(&judge(200, r#"{"stat":"Not_Ok","errMsg":"No Data","stCode":5203}"#).unwrap()).is_empty());
        assert!(judge(200, r#"{"stat":"Ok","data":[1]}"#).is_ok());
    }
    #[test]
    fn position_of_the_docs() {
        let v = json!({"cfBuyAmt":"0.00","cfSellAmt":"0.00","cfBuyQty":"0","cfSellQty":"0","exSeg":"nse_fo",
            "buyAmt":"475200.00","sellAmt":"0.00","flBuyQty":"225","flSellQty":"0","prod":"NRML","tok":"61304",
            "trdSym":"TCS26JULFUT","optTp":"XX","stkPrc":"0.00","type":"FUTSTK","sym":"TCS","lotSz":"225","multiplier":"1",
            "precision":"2","prcNum":"1","prcDen":"1","expDt":"28 Jul, 2026","genNum":"1","genDen":"1"});
        let p = read_position(&v);
        assert_eq!((p.lots(), p.kind, p.avg()), (1., Kind::Future, Some(2112.)));
        assert_eq!((p.key.as_str(), p.expiry), ("nse_fo|61304", time::from_ymd(2026, 7, 28)));
    }
    #[test]
    fn chain_of_the_docs() {
        let leg = |k: &str, s: &str| {
            json!({"instrument":{"neoSymbol":k,"strikePrice":s},
            "quote":{"ltp":"166.7500","prevClose":"99.7000","close":null},"openInterest":{"current":10715645}})
        };
        let v =
            json!({"data":{"call":[leg("nse_fo|2","22300"),leg("nse_fo|1","22250")],"put":[leg("nse_fo|3","22250")]}});
        let (r, q) = read_chain(&v);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].key, [Some("nse_fo|1".to_string()), Some("nse_fo|3".to_string())]);
        assert_eq!(q["nse_fo|1"].ltp, 166.75);
    }
    #[test]
    fn chain_as_kotak_really_sends_it() {
        let v = json!({"common_data":{"mktLot":"65","expiryDt":"2026-12-29","unlSymbol":"NIFTY","exSeg":"nse_fo"},
            "call":[{"inst":{"neoSymbol":"nse_fo|62553","symbol":"NIFTY26DEC22300CE","optType":"CE","strkPrc":"22300",
                "exp":"2026-12-29","moneyness":"itm"},"quote":{"ltp":"3040","o":"3150.15","c":"3040","pc":"3150","vol":"0"},
                "oi":{"cur":"15600","prev":"15600","chg":"-110","chgPct":"-3.4921"}}],"put":[]});
        assert_eq!((num(&json!("1,00,000.50")), num(&json!("--"))), (100_000.5, 0.));
        let (r, q) = read_chain(&v);
        assert_eq!((r.len(), r[0].strike, r[0].key[0].as_deref()), (1, 22300., Some("nse_fo|62553")));
        assert_eq!((q["nse_fo|62553"].ltp, q["nse_fo|62553"].oi), (3040., 15600.));
    }
    #[test]
    fn too_fast() {
        let b = r#"{"code":429,"error":"Rate limit exceeded","message":"too many request received"}"#;
        assert!(matches!(judge(429, b), Err(Fail::Away(_))));
        let k = Kotak::new(
            Config::parse(
                "KOTAK_ACCESS_TOKEN=a\nKOTAK_MOBILE=m\nKOTAK_UCC=u\nKOTAK_MPIN=1\nKOTAK_TOTP_SECRET=GEZDGNBVGY3TQOJQ",
            )
            .unwrap(),
        );
        let t = Instant::now();
        k.pace_page("a?x=1");
        k.pace_page("b?x=1");
        assert!(t.elapsed() < Duration::from_millis(600), "different pages do not wait for each other");
        k.pace_page("a?x=2");
        assert!(t.elapsed() >= Duration::from_millis(1200));
    }
    #[test]
    fn fills_are_joined_per_order() {
        let t = |q: u32, p: &str, at: &str| {
            json!({"nOrdNo":"1","fldQty":q,"avgPrc":p,"flDt":"28-Dec-2026","flTm":at,
            "trdSym":"NIFTY26DEC26100CE","sym":"NIFTY","optTp":"CE","stkPrc":"26100.00","trnsTp":"S","lotSz":"65"})
        };
        let f = read_fills(&[t(65, "80", "10:00:01"), t(130, "83", "10:00:05")], &[]);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].qty, f[0].avg, f[0].buy), (195., 82., false));
        assert_eq!(time::hms(f[0].time), "10:00:05");
    }
    #[test]
    fn candles() {
        let v = json!({"data":{"candles":[["2026-08-20T09:16:00+0530",12001,12003,11998.25,12001,1,1],
            ["2026-08-20T09:15:00+0530",12009.9,12019.35,12001.25,12001.5,1,1],["bad",1,1,1,1]]}});
        let c = read_candles(&v);
        assert_eq!((c.len(), c[0].o), (2, 12009.9));
    }
    /// Asks the real Kotak: cargo test probe -- --ignored --nocapture. Prints market data only.
    #[test]
    #[ignore]
    fn probe() {
        let k = Kotak::new(Config::read(Path::new(".")).unwrap().unwrap());
        for path in std::env::var("PROBE").unwrap().split_whitespace() {
            let t = Instant::now();
            let r = k.web.get(format!("{LOGIN}/{path}")).header("accept", "application/json");
            let mut r =
                r.header("Authorization", &k.cfg.access).header("Content-Type", "application/json").call().unwrap();
            println!("\n== {path}\n{} in {:?}", r.status(), t.elapsed());
            for (n, v) in r.headers() {
                if ["rate", "retry", "content", "server"].iter().any(|w| n.as_str().contains(w)) {
                    println!("{n}: {v:?}");
                }
            }
            let b = r.body_mut().read_to_string().unwrap();
            println!("{} bytes: {}", b.len(), b.chars().take(300).collect::<String>());
            if let Ok(to) = std::env::var("SAVE") {
                std::fs::write(to, &b).unwrap();
            }
            if let Ok(find) = std::env::var("FIND") {
                for f in find.split(',') {
                    println!("{f}: {:?}", b.find(f).map(|i| b[i..].chars().take(70).collect::<String>()));
                }
            }
            let gap = std::env::var("GAP").ok().and_then(|g| g.parse().ok()).unwrap_or(3000);
            std::thread::sleep(Duration::from_millis(gap));
        }
    }
    /// Logs in and shows which fields the books have. Never prints a value: only names, and whether a number is zero.
    #[test]
    #[ignore]
    fn books_probe() {
        let k = Kotak::new(Config::read(Path::new(".")).unwrap().unwrap());
        let s = k.login().map_err(|e| e.to_string()).unwrap();
        let show = |what: &str, r: Result<Value, Fail>| match r {
            Err(e) => println!("== {what}: {e}"),
            Ok(v) => {
                let rows = list(&v);
                let one = rows.first().unwrap_or(&v);
                let names: Vec<String> = one
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(n, v)| format!("{n}{}", if num(v) != 0. { "" } else { "(0 or text)" }))
                    .collect();
                println!(
                    "== {what}: {} rows, top {:?}\n{}",
                    rows.len(),
                    v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).filter(|_| !rows.is_empty()),
                    names.join(" ")
                );
            }
        };
        for b in ["orders", "trades", "positions"] {
            show(b, k.get(&s, &format!("quick/user/{b}"), Key::Session(&s)));
        }
        show("limits", k.post(&s, "quick/user/limits", &json!({"seg": "ALL", "exch": "ALL", "prod": "ALL"})));
    }
}
